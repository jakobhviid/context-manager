//! `ctmgr check`: validate a registry checkout (ARCHITECTURE, SPEC sections 2 and 3).

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::git;
use crate::item::{self, Kind};
use crate::names::{self, Reference};
use crate::registry::Registry;
use crate::search;

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub level: &'static str,
    pub item: String,
    pub message: String,
}

fn err(item: &str, m: String) -> Finding {
    Finding {
        level: "error",
        item: item.to_string(),
        message: m,
    }
}
fn warn(item: &str, m: String) -> Finding {
    Finding {
        level: "warning",
        item: item.to_string(),
        message: m,
    }
}

/// Tags reachable from the checked-out commit, or `None` when that cannot be
/// asked (not a git checkout, no commit yet).
fn reachable_tags(dir: &Path) -> Option<BTreeSet<String>> {
    let out = git::run(dir, &["tag", "--merged", "HEAD"]).ok()?;
    Some(out.lines().map(|t| t.trim().to_string()).collect())
}

/// The newest published version whose tag is in the checkout's history. A tag
/// pushed after this commit (the next upload) belongs to a later commit and is
/// not this commit's to match.
fn latest_in_history(
    reg: &Registry,
    full: &str,
    reachable: Option<&BTreeSet<String>>,
) -> Option<names::Version> {
    match reachable {
        None => reg.latest(full),
        Some(set) => reg
            .versions(full)
            .into_iter()
            .filter(|v| set.contains(&reg.tag_of(full, v)))
            .max(),
    }
}

/// Check the registry checkout at `dir`.
pub fn check(dir: &Path) -> Result<Vec<Finding>> {
    let mut out = Vec::new();
    let reg = match Registry::load("checkout".into(), String::new(), None, dir.to_path_buf()) {
        Ok(r) => r,
        Err(e) => {
            out.push(err("registry.toml", format!("{e:#}")));
            return Ok(out);
        }
    };
    let m = &reg.manifest;
    if m.id.trim().is_empty() {
        out.push(err("registry.toml", "`id` is empty".into()));
    }
    if !m.categories.contains_key("general") {
        out.push(err(
            "registry.toml",
            "the `general` category must be declared".into(),
        ));
    }
    for ns in m.namespaces.keys() {
        if let Err(e) = names::validate("namespace", ns) {
            out.push(err("registry.toml", format!("{e:#}")));
        }
    }
    let items = reg.items()?;
    let reachable = reachable_tags(dir);
    let mut metas = Vec::new();
    for it in &items {
        let full = it.full();
        let label = format!("{} {full}", it.kind);
        if !m.namespaces.contains_key(&it.namespace) {
            out.push(err(
                &label,
                format!(
                    "namespace `{}` is not declared in registry.toml",
                    it.namespace
                ),
            ));
        }
        let meta = match item::validate(it.kind, &it.dir) {
            Ok(meta) => meta,
            Err(e) => {
                out.push(err(&label, format!("{e:#}")));
                continue;
            }
        };
        if !m.categories.contains_key(meta.category()) {
            out.push(err(
                &label,
                format!("category `{}` is not declared", meta.category()),
            ));
        }
        if items
            .iter()
            .any(|o| o.namespace == it.namespace && o.name == it.name && o.kind != it.kind)
        {
            out.push(err(
                &label,
                "the same name exists as another kind in this namespace".into(),
            ));
        }
        match latest_in_history(&reg, &full, reachable.as_ref()) {
            None => out.push(warn(
                &label,
                "has no published version (no tag); it cannot be installed".into(),
            )),
            Some(l) => {
                if meta.version.as_deref().map(crate::names::canonical) != Some(l.to_string()) {
                    out.push(err(
                        &label,
                        format!(
                            "manifest says version {} but the latest tag is {l}",
                            meta.version.as_deref().unwrap_or("none")
                        ),
                    ));
                }
            }
        }
        if it.kind != Kind::Space {
            let body = item::read_body(it.kind, &it.dir).unwrap_or_default();
            for r in &meta.requires {
                let req = match crate::deps::parse(r) {
                    Ok(req) => req,
                    Err(e) => {
                        out.push(err(&label, format!("requires {e:#}")));
                        continue;
                    }
                };
                if req.full() == full {
                    out.push(err(&label, "requires itself".into()));
                    continue;
                }
                match items
                    .iter()
                    .find(|o| o.namespace == req.namespace && o.name == req.name)
                {
                    None => out.push(err(
                        &label,
                        format!("requires `{r}`, which is not in this registry (requirements stay within one registry)"),
                    )),
                    Some(o) if o.kind == Kind::Space => out.push(err(
                        &label,
                        format!("requires `{r}`, a space template; only skills and personas can be required"),
                    )),
                    Some(_) => {
                        if let Some(v) = &req.selector.0 {
                            if !reg.versions(&req.full()).contains(v) {
                                out.push(err(&label, format!("requires `{r}`, but version {v} is not published")));
                            }
                        }
                        if !body.contains(&req.name) {
                            out.push(warn(
                                &label,
                                format!("requires `{r}` but its text never names `{}`; say when to use it", req.name),
                            ));
                        }
                    }
                }
            }
        }
        if it.kind == Kind::Space {
            if let Ok(sm) = item::read_space(&it.dir) {
                for r in sm.requires.iter().chain(sm.extends.iter()) {
                    match Reference::parse(r) {
                        Ok(rf) => {
                            let ns = rf.namespace.clone().unwrap_or_default();
                            if !items.iter().any(|o| o.namespace == ns && o.name == rf.name) {
                                out.push(err(&label, format!("`{r}` is not in this registry (requires and extends stay within one registry)")));
                            }
                        }
                        Err(e) => out.push(err(&label, format!("`{r}`: {e:#}"))),
                    }
                }
                for g in &sm.managed {
                    if globset::Glob::new(g).is_err() {
                        out.push(err(&label, format!("bad `managed` pattern `{g}`")));
                    }
                }
                if !it.dir.join("files").is_dir() {
                    out.push(warn(&label, "has no files/ folder".into()));
                }
            }
        }
        if meta.description.len() < 40 {
            out.push(warn(
                &label,
                "the description is very short; agents choose by it".into(),
            ));
        }
        metas.push((it.kind, full, meta));
    }
    for (i, (ka, na, ma)) in metas.iter().enumerate() {
        for (kb, nb, mb) in metas.iter().skip(i + 1) {
            if ka == kb && search::similarity(&ma.description, &mb.description) > 0.6 {
                out.push(warn(
                    na,
                    format!("its description is close to `{nb}`'s; add use_when and not_for lines so agents can tell them apart"),
                ));
            }
        }
    }
    Ok(out)
}
