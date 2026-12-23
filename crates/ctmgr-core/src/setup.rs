//! Finding registries to set up (SPEC section 9), the way grove and temper scan
//! for folders.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Serialize;

use crate::{git, paths};

const DEV_DIRS: &[&str] = &[
    "developer",
    "dev",
    "src",
    "code",
    "projects",
    "project",
    "work",
    "repos",
    "repo",
    "git",
    "sources",
    "workspace",
];
const GUESS_NAMES: &[&str] = &["context-registry", "skills", "agent-skills"];

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub url: String,
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
}

fn is_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if !p.is_dir() || name.starts_with('.') {
            continue;
        }
        if is_repo(&p) {
            out.push(p);
        } else if depth > 1 {
            walk(&p, depth - 1, out);
        }
    }
}

/// Repositories under the usual dev folders in `home`.
pub fn repos(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(home) else {
        return out;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if DEV_DIRS.contains(&name.as_str()) && e.path().is_dir() {
            walk(&e.path(), 3, &mut out);
        }
    }
    out
}

fn origin(repo: &Path) -> Option<String> {
    git::run(repo, &["remote", "get-url", "origin"])
        .ok()
        .filter(|u| !u.is_empty())
}

/// `git@host:owner/x.git` or `https://host/owner/x` into (prefix to join a repo
/// name onto, suffix).
fn owner_prefix(url: &str) -> Option<(String, String)> {
    let trimmed = url.trim_end_matches('/');
    let (base, _) = trimmed.rsplit_once('/')?;
    let suffix = if trimmed.ends_with(".git") {
        ".git"
    } else {
        ""
    };
    if base.contains("://") || base.contains(':') {
        Some((format!("{base}/"), suffix.to_string()))
    } else {
        None
    }
}

/// Detect registry candidates, strongest first. `probe` enables the network
/// guesses.
pub fn detect(probe: bool) -> Result<Vec<Candidate>> {
    let mut out: Vec<Candidate> = Vec::new();
    if let Ok(u) = std::env::var("CTMGR_REGISTRY") {
        if !u.trim().is_empty() {
            out.push(Candidate {
                url: u.trim().to_string(),
                source: "CTMGR_REGISTRY",
                checkout: None,
            });
            return Ok(out);
        }
    }
    let home = paths::home()?;
    let repos = repos(&home);
    let mut owners: BTreeMap<(String, String), usize> = BTreeMap::new();
    for r in &repos {
        let Some(url) = origin(r) else { continue };
        if r.join("registry.toml").is_file()
            && fs::read_to_string(r.join("registry.toml"))
                .is_ok_and(|t| t.lines().any(|l| l.trim_start().starts_with("id")))
            && !out.iter().any(|c| c.url == url)
        {
            out.push(Candidate {
                url: url.clone(),
                source: "checkout",
                checkout: Some(paths::tilde(r)),
            });
        }
        if let Some(k) = owner_prefix(&url) {
            *owners.entry(k).or_default() += 1;
        }
    }
    if probe {
        let mut ranked: Vec<_> = owners.into_iter().collect();
        ranked.sort_by_key(|r| std::cmp::Reverse(r.1));
        for ((prefix, suffix), _) in ranked.into_iter().take(3) {
            for name in GUESS_NAMES {
                let url = format!("{prefix}{name}{suffix}");
                if out.iter().any(|c| c.url == url) {
                    continue;
                }
                if git::remote_exists(&url) && has_manifest(&url) {
                    out.push(Candidate {
                        url,
                        source: "guess",
                        checkout: None,
                    });
                }
            }
        }
    }
    Ok(out)
}

fn has_manifest(url: &str) -> bool {
    let tmp = std::env::temp_dir().join(format!(
        "ctmgr-probe-{}-{}",
        std::process::id(),
        crate::fsx::stamp()
    ));
    let ok = std::process::Command::new("git")
        .args([
            "clone",
            "--quiet",
            "--depth",
            "1",
            "--filter=blob:none",
            "--no-checkout",
            url,
        ])
        .arg(&tmp)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=10",
        )
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
        && git::ok(&tmp, &["cat-file", "-e", "HEAD:registry.toml"]).unwrap_or(false);
    let _ = fs::remove_dir_all(&tmp);
    ok
}

/// A local name for a registry URL: its repository name.
pub fn name_for(url: &str) -> String {
    let base = url.trim_end_matches('/').trim_end_matches(".git");
    let n = base.rsplit(['/', ':']).next().unwrap_or("registry");
    let n: String = n
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let n = n.trim_matches('-').to_string();
    if n.is_empty() {
        "registry".into()
    } else {
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_prefixes_come_from_urls() {
        assert_eq!(
            name_for("git@github.com:acme/context-registry.git"),
            "context-registry"
        );
        assert_eq!(
            owner_prefix("git@github.com:acme/x.git"),
            Some(("git@github.com:acme/".into(), ".git".into()))
        );
        assert_eq!(
            owner_prefix("https://git.example.com/acme/x"),
            Some(("https://git.example.com/acme/".into(), "".into()))
        );
    }
}
