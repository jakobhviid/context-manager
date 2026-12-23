//! Where things live on the machine (SPEC section 4). XDG variables are honoured;
//! a relative or empty one is ignored, as the XDG spec requires.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

/// `$HOME`, which every other location hangs off.
pub fn home() -> Result<PathBuf> {
    match std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        Some(h) => Ok(PathBuf::from(h)),
        None => bail!("HOME is not set"),
    }
}

fn xdg(var: &str, fallback: &str) -> Result<PathBuf> {
    if let Some(v) = std::env::var_os(var) {
        let p = PathBuf::from(v);
        if p.is_absolute() {
            return Ok(p);
        }
    }
    Ok(home()?.join(fallback))
}

pub fn config_dir() -> Result<PathBuf> {
    Ok(xdg("XDG_CONFIG_HOME", ".config")?.join("ctmgr"))
}

/// The base `$XDG_CONFIG_HOME` (agent tools such as OpenCode live under it).
pub fn config_home() -> Result<PathBuf> {
    xdg("XDG_CONFIG_HOME", ".config")
}

pub fn data_dir() -> Result<PathBuf> {
    Ok(xdg("XDG_DATA_HOME", ".local/share")?.join("ctmgr"))
}

pub fn state_dir() -> Result<PathBuf> {
    Ok(xdg("XDG_STATE_HOME", ".local/state")?.join("ctmgr"))
}

pub fn config_file() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

pub fn installed_file() -> Result<PathBuf> {
    Ok(state_dir()?.join("installed.toml"))
}

pub fn registries_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("registries"))
}

pub fn store_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("store"))
}

pub fn discarded_dir() -> Result<PathBuf> {
    Ok(state_dir()?.join("discarded"))
}

/// Replace a leading home directory with `~` for display and for state files,
/// so state stays readable and portable between accounts.
pub fn tilde(p: &Path) -> String {
    if let Ok(h) = home() {
        if let Ok(rest) = p.strip_prefix(&h) {
            if rest.as_os_str().is_empty() {
                return "~".into();
            }
            return format!("~/{}", rest.display());
        }
    }
    p.display().to_string()
}

/// Expand a leading `~` or `~/`.
pub fn expand(s: &str) -> PathBuf {
    if s == "~" {
        return home().unwrap_or_default();
    }
    if let Some(rest) = s.strip_prefix("~/") {
        return home().unwrap_or_default().join(rest);
    }
    PathBuf::from(s)
}

/// A relative path from `from_dir` to `to`, both absolute. Used for the relative
/// links inside a project, which must survive a clone.
pub fn relative(from_dir: &Path, to: &Path) -> PathBuf {
    let from: Vec<_> = from_dir.components().collect();
    let target: Vec<_> = to.components().collect();
    let common = from.iter().zip(&target).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..from.len() {
        out.push("..");
    }
    for c in &target[common..] {
        out.push(c.as_os_str());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_walks_up_then_down() {
        let r = relative(
            Path::new("/p/.claude/skills"),
            Path::new("/p/.agents/skills/x"),
        );
        assert_eq!(r, PathBuf::from("../../.agents/skills/x"));
    }
}
