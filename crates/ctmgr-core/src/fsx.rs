//! Small file helpers: copying trees with their symlinks, linking, removing.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Context, Result};

/// Copy a directory tree, keeping symlinks as symlinks.
pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let e = e?;
        if e.file_name() == ".git" {
            continue;
        }
        let src = e.path();
        let dst = to.join(e.file_name());
        let ft = e.file_type()?;
        if ft.is_symlink() {
            symlink(&fs::read_link(&src)?, &dst)?;
        } else if ft.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

pub fn symlink(target: &Path, at: &Path) -> Result<()> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at)
        .with_context(|| format!("linking {} -> {}", at.display(), target.display()))?;
    #[cfg(not(unix))]
    bail!(
        "symlinks need a Unix system ({} -> {})",
        at.display(),
        target.display()
    );
    Ok(())
}

/// Whether anything (including a dangling link) exists at `p`.
pub fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

pub fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Remove whatever is at `p`: a link, a file or a tree.
pub fn remove(p: &Path) -> Result<()> {
    let Ok(m) = fs::symlink_metadata(p) else {
        return Ok(());
    };
    if m.file_type().is_dir() {
        fs::remove_dir_all(p)?;
    } else {
        fs::remove_file(p)?;
    }
    Ok(())
}

/// Create or replace a symlink at `at`. Refuses to replace anything that is not a
/// link unless `owned` says ctmgr put it there.
pub fn place_link(target: &Path, at: &Path, owned: bool) -> Result<()> {
    if exists(at) {
        if is_link(at) || owned {
            remove(at)?;
        } else {
            bail!(
                "{} exists and was not installed by ctmgr; move it away or adopt it",
                at.display()
            );
        }
    }
    if let Some(p) = at.parent() {
        fs::create_dir_all(p)?;
    }
    symlink(target, at)
}

/// Seconds since the epoch, for file names.
pub fn stamp() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A temporary directory next to `near` (same filesystem, so a rename is atomic).
pub fn temp_near(near: &Path) -> Result<PathBuf> {
    let parent = near.parent().context("path has no parent")?;
    fs::create_dir_all(parent)?;
    let name = format!(
        ".{}.tmp-{}-{}",
        near.file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::process::id(),
        stamp()
    );
    let p = parent.join(name);
    remove(&p)?;
    Ok(p)
}
