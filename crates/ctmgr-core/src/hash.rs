//! The content hash of an item folder (SPEC section 6).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use sha2::{Digest, Sha256};

/// Every file and symlink under `dir`, as `/`-separated relative paths, sorted.
/// `.git` is skipped. Symlinks are listed, never followed.
pub fn list_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort();
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        if e.file_name() == ".git" {
            continue;
        }
        let ft = e.file_type()?;
        if ft.is_dir() {
            walk(root, &p, out)?;
        } else {
            out.push(p.strip_prefix(root)?.to_path_buf());
        }
    }
    Ok(())
}

fn rel_string(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// `sha256:<hex>` over the folder's files.
pub fn hash_dir(dir: &Path) -> Result<String> {
    let mut h = Sha256::new();
    for rel in list_files(dir)? {
        let p = dir.join(&rel);
        let meta = fs::symlink_metadata(&p)?;
        let (kind, bytes) = if meta.file_type().is_symlink() {
            (
                "l",
                fs::read_link(&p)?
                    .to_string_lossy()
                    .into_owned()
                    .into_bytes(),
            )
        } else {
            ("f", fs::read(&p)?)
        };
        h.update(rel_string(&rel).as_bytes());
        h.update([0]);
        h.update(kind.as_bytes());
        h.update([0]);
        h.update(bytes.len().to_string().as_bytes());
        h.update([0]);
        h.update(&bytes);
    }
    Ok(format!("sha256:{}", hex(&h.finalize())))
}

/// `sha256:<hex>` of one file's bytes.
pub fn hash_file(p: &Path) -> Result<String> {
    Ok(format!("sha256:{}", hex(&Sha256::digest(fs::read(p)?))))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_changes_with_content_and_ignores_git() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("SKILL.md"), "a").unwrap();
        let a = hash_dir(d.path()).unwrap();
        fs::create_dir(d.path().join(".git")).unwrap();
        fs::write(d.path().join(".git/x"), "y").unwrap();
        assert_eq!(a, hash_dir(d.path()).unwrap());
        fs::write(d.path().join("SKILL.md"), "b").unwrap();
        assert_ne!(a, hash_dir(d.path()).unwrap());
    }
}
