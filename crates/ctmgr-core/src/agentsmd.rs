//! One instruction file: `AGENTS.md`, with `CLAUDE.md` as a link to it (SPEC
//! section 10).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Serialize;

use crate::fsx;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Fix {
    /// Nothing to do.
    Fine,
    /// `CLAUDE.md` was renamed to `AGENTS.md` and linked back.
    Renamed,
    /// `CLAUDE.md` matched `AGENTS.md` and became the link.
    Linked,
    /// Both exist with different content; a merge brief was written.
    NeedsMerge(PathBuf),
    /// Neither file exists.
    Absent,
}

/// Inspect without changing anything.
pub fn inspect(root: &Path) -> Fix {
    let claude = root.join("CLAUDE.md");
    let agents = root.join("AGENTS.md");
    if !fsx::exists(&claude) {
        return if agents.exists() {
            Fix::Fine
        } else {
            Fix::Absent
        };
    }
    if fsx::is_link(&claude) {
        let target = fs::read_link(&claude).unwrap_or_default();
        return if target == Path::new("AGENTS.md") {
            Fix::Fine
        } else {
            Fix::NeedsMerge(claude)
        };
    }
    if !agents.exists() {
        return Fix::Renamed;
    }
    if fs::read(&claude).ok() == fs::read(&agents).ok() {
        Fix::Linked
    } else {
        Fix::NeedsMerge(root.join(".ctmgr/agents-merge.md"))
    }
}

/// Apply the rule.
pub fn apply(root: &Path) -> Result<Fix> {
    let claude = root.join("CLAUDE.md");
    let agents = root.join("AGENTS.md");
    let f = inspect(root);
    match &f {
        Fix::Renamed => {
            fs::rename(&claude, &agents)?;
            fsx::symlink(Path::new("AGENTS.md"), &claude)?;
        }
        Fix::Linked => {
            fs::remove_file(&claude)?;
            fsx::symlink(Path::new("AGENTS.md"), &claude)?;
        }
        Fix::NeedsMerge(brief) if !fsx::is_link(&claude) => {
            if let Some(p) = brief.parent() {
                fs::create_dir_all(p)?;
            }
            fs::write(brief, MERGE_BRIEF)?;
        }
        _ => {}
    }
    Ok(f)
}

/// Apply only the fixes that need no judgement (rename a lone `CLAUDE.md`, link
/// identical files, add a missing link). Every project-writing command runs this.
pub fn auto(root: &Path) -> Result<Fix> {
    let f = inspect(root);
    if matches!(f, Fix::Renamed | Fix::Linked) {
        apply(root)?;
        crate::ui::info(match f {
            Fix::Renamed => "renamed CLAUDE.md to AGENTS.md and linked CLAUDE.md to it",
            _ => "CLAUDE.md is now a link to AGENTS.md",
        });
    }
    ensure_link(root)?;
    Ok(f)
}

/// When `AGENTS.md` exists and `CLAUDE.md` does not, add the link.
pub fn ensure_link(root: &Path) -> Result<()> {
    if root.join("AGENTS.md").is_file() && !fsx::exists(&root.join("CLAUDE.md")) {
        fsx::symlink(Path::new("AGENTS.md"), &root.join("CLAUDE.md"))?;
    }
    Ok(())
}

const MERGE_BRIEF: &str = "# Merge CLAUDE.md into AGENTS.md\n\n\
This project has both `AGENTS.md` and `CLAUDE.md`, with different content. The team \
uses more than one agent tool, so the instructions must live in one file, `AGENTS.md`, \
with `CLAUDE.md` as a symlink to it.\n\n\
For the agent doing this:\n\n\
1. Read both files. Merge every instruction from `CLAUDE.md` into `AGENTS.md` that is \
not already there. Where the two disagree, ask the person rather than choosing.\n\
2. Keep anything that is specific to one tool, labelled as such.\n\
3. Replace `CLAUDE.md` with a symlink: `ln -sf AGENTS.md CLAUDE.md`.\n\
4. Run `ctmgr fix` to confirm, then delete this file.\n";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lone_claude_md_is_renamed_and_linked() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("CLAUDE.md"), "rules").unwrap();
        assert_eq!(apply(d.path()).unwrap(), Fix::Renamed);
        assert_eq!(
            fs::read_to_string(d.path().join("AGENTS.md")).unwrap(),
            "rules"
        );
        assert_eq!(
            fs::read_link(d.path().join("CLAUDE.md")).unwrap(),
            Path::new("AGENTS.md")
        );
        assert_eq!(apply(d.path()).unwrap(), Fix::Fine);
    }

    #[test]
    fn differing_files_get_a_brief() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("CLAUDE.md"), "a").unwrap();
        fs::write(d.path().join("AGENTS.md"), "b").unwrap();
        assert!(matches!(apply(d.path()).unwrap(), Fix::NeedsMerge(_)));
        assert!(d.path().join(".ctmgr/agents-merge.md").exists());
    }
}
