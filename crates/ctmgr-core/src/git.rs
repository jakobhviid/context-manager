//! The only backend: the `git` binary. Every call runs non-interactively, so a
//! missing credential fails instead of waiting at a prompt.

use std::path::Path;
use std::process::{Command, Output, Stdio};

use anyhow::{bail, Context, Result};

fn base(dir: Option<&Path>) -> Command {
    let mut c = Command::new("git");
    if let Some(d) = dir {
        c.arg("-C").arg(d);
    }
    c.env("GIT_TERMINAL_PROMPT", "0");
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        c.env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=10",
        );
    }
    c.stdin(Stdio::null());
    c
}

fn check(out: Output, what: &str) -> Result<String> {
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("git {what} failed: {}", err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// Run git in `dir` and return trimmed stdout, failing with git's stderr.
pub fn run(dir: &Path, args: &[&str]) -> Result<String> {
    let out = base(Some(dir))
        .args(args)
        .output()
        .context("running git (is it installed?)")?;
    check(out, &args.join(" "))
}

/// Run git in `dir` and return raw stdout bytes.
pub fn run_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = base(Some(dir)).args(args).output().context("running git")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

/// Run git in `dir`; Ok(true) on success, Ok(false) on a non-zero exit.
pub fn ok(dir: &Path, args: &[&str]) -> Result<bool> {
    let out = base(Some(dir)).args(args).output().context("running git")?;
    Ok(out.status.success())
}

pub fn clone(url: &str, dest: &Path) -> Result<()> {
    let out = base(None)
        .arg("clone")
        .arg("--quiet")
        .arg(url)
        .arg(dest)
        .output()
        .context("running git clone")?;
    check(out, &format!("clone {url}"))?;
    Ok(())
}

/// `git ls-remote` with a timeout-friendly environment; true if the remote answers.
pub fn remote_exists(url: &str) -> bool {
    base(None)
        .args(["ls-remote", "--heads", url])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The configured `user.email` in `dir` (or globally).
pub fn user_email(dir: &Path) -> Option<String> {
    run(dir, &["config", "user.email"])
        .ok()
        .filter(|s| !s.is_empty())
}

/// Whether `dir` has no uncommitted changes (untracked files count as changes).
pub fn is_clean(dir: &Path) -> Result<bool> {
    Ok(run(dir, &["status", "--porcelain"])?.is_empty())
}

/// Whether `dir` is inside a git work tree.
pub fn is_repo(dir: &Path) -> bool {
    ok(dir, &["rev-parse", "--is-inside-work-tree"]).unwrap_or(false)
}
