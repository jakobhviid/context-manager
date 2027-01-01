//! `ctmgr status`: installed items against their base and the registry, local
//! items not from a registry, and the project's instruction file and space.

use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::install::{self, Scope};
use crate::item::Kind;
use crate::names::{self, Selector};
use crate::registry::Registries;
use crate::state::Project;
use crate::{agentsmd, space};

#[derive(Debug, Clone, Serialize)]
pub struct ItemStatus {
    pub scope: &'static str,
    pub kind: Kind,
    pub name: String,
    pub registry: String,
    pub version: String,
    pub latest: Option<String>,
    /// current, outdated, edited, edited-outdated, missing, pinned, unknown-registry
    pub state: &'static str,
    pub category: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub pinned: bool,
    /// The installed items that require this one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub required_by: Vec<String>,
    /// Personas: rendered subagent files older than the persona's files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stale_subagents: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Foreign {
    pub scope: &'static str,
    pub kind: Kind,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub items: Vec<ItemStatus>,
    pub foreign: Vec<Foreign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agents_md: Option<agentsmd::Fix>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space: Option<space::SpaceStatus>,
}

impl Status {
    /// Whether anything needs attention (drives the exit code).
    pub fn has_problems(&self) -> bool {
        self.items
            .iter()
            .any(|i| (i.state != "current" && i.state != "pinned") || !i.stale_subagents.is_empty())
            || matches!(
                self.agents_md,
                Some(agentsmd::Fix::Renamed | agentsmd::Fix::Linked | agentsmd::Fix::NeedsMerge(_))
            )
            || self.space.as_ref().is_some_and(|s| {
                s.pending.is_some()
                    || !s.edited_managed.is_empty()
                    || s.latest.as_ref().is_some_and(|l| *l != s.version)
            })
    }
}

pub fn status(regs: &mut Registries, cwd: &Path, machine: bool, project: bool) -> Result<Status> {
    let mut scopes = Vec::new();
    let root = Project::find(cwd);
    if project {
        if let Some(r) = &root {
            scopes.push(Scope::Project(r.clone()));
        }
    }
    if machine {
        scopes.push(Scope::Machine);
    }
    let setting = regs.cfg.agents.clone();
    let ignore = regs.cfg.ignore.clone();
    let mut items = Vec::new();
    let mut foreign = Vec::new();
    for scope in &scopes {
        let st = install::load_state(scope)?;
        for it in &st.items {
            let edited = install::is_edited(scope, it);
            let missing = install::is_missing(scope, it);
            let (latest, reg_name) = match regs.by_id(&it.registry)? {
                Some(reg) => {
                    let sel = Selector::parse(&it.selector).unwrap_or_default();
                    let latest = if it.pinned {
                        reg.latest(&it.name)
                    } else {
                        sel.pick(&reg.versions(&it.name)).cloned()
                    };
                    (latest.map(|v| v.to_string()), reg.name.clone())
                }
                None => (None, it.registry.clone()),
            };
            let newer = latest.as_deref().is_some_and(|l| {
                names::parse_version(l).ok() > names::parse_version(&it.version).ok()
            });
            let state = if regs.by_id(&it.registry)?.is_none() {
                "unknown-registry"
            } else if missing {
                "missing"
            } else if edited && newer {
                "edited-outdated"
            } else if edited {
                "edited"
            } else if newer && it.pinned {
                "pinned"
            } else if newer {
                "outdated"
            } else {
                "current"
            };
            items.push(ItemStatus {
                scope: scope.label(),
                kind: it.kind,
                name: it.name.clone(),
                registry: reg_name.clone(),
                version: it.version.clone(),
                latest,
                state,
                category: it.category.clone(),
                reason: it.reason.clone(),
                required_by: it.required_by.clone(),
                pinned: it.pinned,
                stale_subagents: install::stale_subagents(scope, it, &reg_name, &setting),
            });
        }
        for (kind, name, path) in install::foreign(scope, &setting, &ignore)? {
            foreign.push(Foreign {
                scope: scope.label(),
                kind,
                name,
                path: crate::paths::tilde(&path),
            });
        }
    }
    let (agents_md, space_st) = match (&root, project) {
        (Some(r), true) => {
            let f = agentsmd::inspect(r);
            let sp = Project::open(r)
                .ok()
                .and_then(|p| p.file.space)
                .map(|_| space::status(regs, r))
                .transpose()?;
            (Some(f), sp)
        }
        _ => (None, None),
    };
    Ok(Status {
        items,
        foreign,
        project: root.filter(|_| project).map(|r| r.display().to_string()),
        agents_md,
        space: space_st,
    })
}
