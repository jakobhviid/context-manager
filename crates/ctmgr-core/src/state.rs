//! Installed state: `installed.toml` on the machine and `ctmgr.lock` in a project
//! share one `[[item]]` shape; `ctmgr.toml` says what a project wants (SPEC
//! sections 4 and 5).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::item::Kind;
use crate::paths;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Installed {
    pub kind: Kind,
    pub registry: String,
    pub name: String,
    pub version: String,
    pub commit: String,
    pub hash: String,
    #[serde(default)]
    pub selector: String,
    #[serde(default)]
    pub pinned: bool,
    pub path: String,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub rendered: Vec<String>,
    #[serde(default = "general")]
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The installed items whose `requires` name this one, by full name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_by: Vec<String>,
}

fn general() -> String {
    "general".into()
}

impl Installed {
    /// The short name agents see.
    pub fn short(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Managed {
    pub path: String,
    pub hash: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StateFile {
    #[serde(default = "one")]
    pub format: u32,
    #[serde(default, rename = "item")]
    pub items: Vec<Installed>,
    #[serde(default, rename = "managed", skip_serializing_if = "Vec::is_empty")]
    pub managed: Vec<Managed>,
}

fn one() -> u32 {
    1
}

impl StateFile {
    pub fn load(path: &Path) -> Result<StateFile> {
        match fs::read_to_string(path) {
            Ok(t) => {
                let mut st: StateFile =
                    toml::from_str(&t).with_context(|| format!("parsing {}", path.display()))?;
                // Versions written before counters (`1.0.0`) read as `1`.
                for it in &mut st.items {
                    it.version = crate::names::canonical(&it.version);
                    if !it.selector.is_empty() {
                        it.selector = crate::names::canonical(&it.selector);
                    }
                }
                Ok(st)
            }
            Err(_) => Ok(StateFile {
                format: 1,
                ..StateFile::default()
            }),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        let mut s = self.clone();
        s.format = 1;
        s.items
            .sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
        fs::write(path, toml::to_string_pretty(&s)?)?;
        Ok(())
    }

    pub fn find(&self, kind: Kind, short: &str) -> Option<&Installed> {
        self.items
            .iter()
            .find(|i| i.kind == kind && i.short() == short)
    }

    pub fn find_any(&self, short: &str) -> Vec<&Installed> {
        self.items
            .iter()
            .filter(|i| i.short() == short || i.name == short)
            .collect()
    }

    pub fn upsert(&mut self, it: Installed) {
        self.items
            .retain(|i| !(i.kind == it.kind && i.short() == it.short()));
        self.items.push(it);
    }

    pub fn remove(&mut self, kind: Kind, short: &str) {
        self.items
            .retain(|i| !(i.kind == kind && i.short() == short));
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpaceRecord {
    pub template: String,
    pub version: String,
    #[serde(default)]
    pub pending: String,
    #[serde(default)]
    pub variables: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UploadRule {
    #[serde(default)]
    pub registry: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectFile {
    #[serde(default = "one")]
    pub format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<SpaceRecord>,
    #[serde(default)]
    pub registries: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload: Option<UploadRule>,
    #[serde(default)]
    pub install: BTreeMap<String, String>,
}

/// A project: the nearest ancestor holding `ctmgr.toml`.
pub struct Project {
    pub root: PathBuf,
    pub file: ProjectFile,
    pub lock: StateFile,
}

impl Project {
    pub fn find(start: &Path) -> Option<PathBuf> {
        let mut d = start.to_path_buf();
        loop {
            if d.join("ctmgr.toml").is_file() {
                return Some(d);
            }
            if !d.pop() {
                return None;
            }
        }
    }

    pub fn open(root: &Path) -> Result<Project> {
        let p = root.join("ctmgr.toml");
        let text = fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
        let mut file: ProjectFile =
            toml::from_str(&text).with_context(|| format!("parsing {}", p.display()))?;
        if let Some(sp) = &mut file.space {
            sp.version = crate::names::canonical(&sp.version);
            if !sp.pending.is_empty() {
                sp.pending = crate::names::canonical(&sp.pending);
            }
        }
        for sel in file.install.values_mut() {
            if !sel.is_empty() {
                *sel = crate::names::canonical(sel);
            }
        }
        let lock = StateFile::load(&root.join("ctmgr.lock"))?;
        Ok(Project {
            root: root.to_path_buf(),
            file,
            lock,
        })
    }

    /// Open the project at `root`, creating an empty `ctmgr.toml` if there is none.
    pub fn open_or_create(root: &Path) -> Result<Project> {
        if !root.join("ctmgr.toml").exists() {
            let p = Project {
                root: root.to_path_buf(),
                file: ProjectFile {
                    format: 1,
                    ..Default::default()
                },
                lock: StateFile::default(),
            };
            p.save()?;
        }
        Self::open(root)
    }

    pub fn save(&self) -> Result<()> {
        let mut f = self.file.clone();
        f.format = 1;
        fs::write(self.root.join("ctmgr.toml"), toml::to_string_pretty(&f)?)?;
        self.lock.save(&self.root.join("ctmgr.lock"))
    }

    pub fn upload_rule(&self) -> Option<&str> {
        self.file
            .upload
            .as_ref()
            .and_then(|u| u.registry.as_deref())
    }
}

/// The machine-scope state file.
pub fn machine() -> Result<StateFile> {
    StateFile::load(&paths::installed_file()?)
}

pub fn save_machine(s: &StateFile) -> Result<()> {
    s.save(&paths::installed_file()?)
}
