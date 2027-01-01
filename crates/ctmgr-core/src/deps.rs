//! Requirements between items (ARCHITECTURE "Dependencies"). An item's
//! `requires` are installed beside it, in the same scope, from the same
//! registry. There is no solver: one version per name per scope, and a clash
//! is refused, naming both items that asked.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use anyhow::{bail, Context, Result};

use crate::install::{self, Scope};
use crate::item::{self, Kind};
use crate::names::{self, Reference, Selector, Version};
use crate::registry::{ItemRef, Registry};
use crate::state::{Installed, StateFile};

/// The reason recorded for an item that is there only because something
/// requires it.
pub const REQUIRED: &str = "required";

/// One entry of `requires`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Req {
    pub namespace: String,
    pub name: String,
    pub selector: Selector,
}

impl Req {
    pub fn full(&self) -> String {
        names::full(&self.namespace, &self.name)
    }
}

impl std::fmt::Display for Req {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.selector.0 {
            Some(v) => write!(f, "{}@{v}", self.full()),
            None => f.write_str(&self.full()),
        }
    }
}

/// Parse one entry: `namespace/name` or `namespace/name@3`, within the item's
/// own registry.
pub fn parse(raw: &str) -> Result<Req> {
    let r = Reference::parse(raw)?;
    if let Some(reg) = &r.registry {
        bail!("`{raw}`: requirements stay within the item's own registry; drop `{reg}:`");
    }
    let Some(namespace) = r.namespace else {
        bail!(
            "`{raw}`: name the namespace too, as in `<namespace>/{}`",
            r.name
        );
    };
    Ok(Req {
        namespace,
        name: r.name,
        selector: if r.has_selector {
            r.selector
        } else {
            Selector::default()
        },
    })
}

/// Parse every entry, ignoring the ones that do not parse (`check` and
/// `upload` report those).
fn parse_lenient(list: &[String]) -> Vec<Req> {
    list.iter().filter_map(|r| parse(r).ok()).collect()
}

/// The requirements an installed item's files declare now, or `None` when its
/// files are missing.
fn declared(scope: &Scope, it: &Installed) -> Option<Vec<Req>> {
    let dir = install::files_of(scope, it);
    if !dir.is_dir() {
        return None;
    }
    let meta = item::read_meta(it.kind, &dir).ok()?;
    Some(parse_lenient(&meta.requires))
}

type Key = (String, String);

/// What the installed items of a scope ask of each other: for each
/// (registry id, full name), the dependents and the selector each asks for.
/// An item whose files are missing keeps the claims recorded for it.
fn demands(scope: &Scope, st: &StateFile) -> BTreeMap<Key, Vec<(String, Selector)>> {
    let mut out: BTreeMap<Key, Vec<(String, Selector)>> = BTreeMap::new();
    for it in &st.items {
        match declared(scope, it) {
            Some(reqs) => {
                for r in reqs {
                    if r.full() == it.name {
                        continue;
                    }
                    out.entry((it.registry.clone(), r.full()))
                        .or_default()
                        .push((it.name.clone(), r.selector));
                }
            }
            None => {
                for other in &st.items {
                    if other.registry == it.registry && other.required_by.contains(&it.name) {
                        let sel = if other.pinned {
                            Selector::parse(&other.version).unwrap_or_default()
                        } else {
                            Selector::default()
                        };
                        out.entry((other.registry.clone(), other.name.clone()))
                            .or_default()
                            .push((it.name.clone(), sel));
                    }
                }
            }
        }
    }
    out
}

/// The installed items that require `it`, by full name.
pub fn dependents(scope: &Scope, it: &Installed) -> Result<Vec<String>> {
    let st = install::load_state(scope)?;
    let mut by: Vec<String> = demands(scope, &st)
        .remove(&(it.registry.clone(), it.name.clone()))
        .unwrap_or_default()
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| *n != it.name)
        .collect();
    by.sort();
    by.dedup();
    Ok(by)
}

/// The exact version installed items ask `full` to stay at, with who asks.
pub fn pinned_by(scope: &Scope, registry: &str, full: &str) -> Result<Option<(String, Version)>> {
    let st = install::load_state(scope)?;
    Ok(demands(scope, &st)
        .remove(&(registry.to_string(), full.to_string()))
        .unwrap_or_default()
        .into_iter()
        .find_map(|(by, sel)| sel.0.map(|v| (by, v))))
}

/// An item to place because something requires it.
#[derive(Debug, Clone)]
pub struct Step {
    pub item: ItemRef,
    pub version: Version,
    pub selector: Selector,
    pub by: String,
    /// The reason to record: the one it already has, or `required`.
    pub reason: Option<String>,
}

/// What installing `root` (whose version declares `requires`) also needs in
/// `scope`, following requirements of requirements. Refuses on a clash, before
/// anything is changed.
pub fn plan(reg: &Registry, scope: &Scope, root: &str, requires: &[String]) -> Result<Vec<Step>> {
    let st = install::load_state(scope)?;
    let asked = demands(scope, &st);
    let mut steps: Vec<Step> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::from([root.to_string()]);
    let mut queue: VecDeque<(String, String)> = requires
        .iter()
        .map(|r| (root.to_string(), r.clone()))
        .collect();
    while let Some((by, raw)) = queue.pop_front() {
        let req = parse(&raw).with_context(|| format!("`{by}` requires `{raw}`"))?;
        let full = req.full();
        if full == root {
            continue;
        }
        let item = reg.find(&req.namespace, &req.name)?.with_context(|| {
            format!(
                "`{by}` requires `{full}`, which is not in registry `{}`",
                reg.name
            )
        })?;
        if !item.kind.installable() {
            bail!("`{by}` requires `{full}`, a space template; only skills and personas can be required");
        }
        let versions = reg.versions(&full);
        let Some(v) = req.selector.pick(&versions).cloned() else {
            bail!("`{by}` requires `{req}`, but no published version of `{full}` matches");
        };
        if let Some(s) = steps.iter_mut().find(|s| s.item.full() == full) {
            match (s.selector.is_exact(), req.selector.is_exact()) {
                (_, false) => {}
                (false, true) => {
                    s.version = v;
                    s.selector = req.selector.clone();
                }
                (true, true) if s.version == v => {}
                (true, true) => bail!(
                    "`{by}` requires `{req}`, but `{}` requires `{full}@{}`",
                    s.by,
                    s.version
                ),
            }
            continue;
        }
        let existing = st
            .items
            .iter()
            .find(|i| i.registry == reg.id() && i.name == full);
        match existing {
            Some(e) => {
                if !req.selector.is_exact() || e.version == v.to_string() {
                    continue;
                }
                // A pin on an installed item at another version: whoever holds
                // it at its version wins, unless it is only the item being
                // installed now.
                let holders = asked
                    .get(&(e.registry.clone(), e.name.clone()))
                    .into_iter()
                    .flatten()
                    .filter(|(d, sel)| d != root && sel.0.as_ref().is_some_and(|x| *x != v));
                if let Some((d, sel)) = holders.into_iter().next() {
                    bail!("`{by}` requires `{req}`, but `{d}` requires `{full}@{sel}`");
                }
                if e.pinned && e.reason.as_deref() != Some(REQUIRED) {
                    bail!(
                        "`{by}` requires `{req}`, but `{full}` is pinned at {} here; \
                         unpin it (`ctmgr unpin {}`) or pin it at {v}",
                        e.version,
                        e.short()
                    );
                }
                if install::is_edited(scope, e) {
                    bail!(
                        "`{by}` requires `{req}`, but `{full}` {} has local edits; \
                         upload or detach them first",
                        e.version
                    );
                }
                steps.push(Step {
                    item: item.clone(),
                    version: v.clone(),
                    selector: req.selector.clone(),
                    by: by.clone(),
                    reason: e.reason.clone(),
                });
            }
            None => {
                if let Some(o) = st.find(item.kind, &item.name) {
                    bail!(
                        "`{by}` requires `{full}`, but `{}` is installed here under the name `{}`",
                        o.name,
                        item.name
                    );
                }
                steps.push(Step {
                    item: item.clone(),
                    version: v.clone(),
                    selector: req.selector.clone(),
                    by: by.clone(),
                    reason: Some(REQUIRED.into()),
                });
            }
        }
        if seen.insert(full.clone()) {
            for r in reg.meta_at(&item, &v)?.requires {
                queue.push_back((full.clone(), r));
            }
        }
    }
    Ok(steps)
}

/// Place the planned steps.
pub fn apply(
    reg: &Registry,
    scope: &Scope,
    steps: &[Step],
    copy: bool,
    agent_setting: &str,
) -> Result<Vec<install::Outcome>> {
    let mut out = Vec::new();
    for s in steps {
        let opts = install::Options {
            copy,
            reason: s.reason.clone(),
            ..install::Options::default()
        };
        let mut o = install::place(
            reg,
            &s.item,
            &s.version,
            scope,
            &opts,
            &s.selector,
            s.selector.is_exact(),
            agent_setting,
        )?;
        o.note = Some(format!("required by {}", s.by));
        out.push(o);
    }
    Ok(out)
}

/// Install what the installed items of `scope` declare but lack (after an
/// update, or a local edit that added a requirement). A requirement that
/// cannot be met is reported, not fatal.
pub fn fill(
    regs: &mut crate::registry::Registries,
    scope: &Scope,
) -> Result<(Vec<install::Outcome>, Vec<String>)> {
    let copy = regs.cfg.link == "copy";
    let setting = regs.cfg.agents.clone();
    let mut placed = Vec::new();
    let mut problems = Vec::new();
    let st = install::load_state(scope)?;
    for it in &st.items {
        let Some(reqs) = declared(scope, it) else {
            continue;
        };
        if reqs.is_empty() {
            continue;
        }
        let Some(reg) = regs.by_id(&it.registry)? else {
            continue;
        };
        let raw: Vec<String> = reqs.iter().map(|r| r.to_string()).collect();
        match plan(reg, scope, &it.name, &raw) {
            Ok(steps) => placed.extend(apply(reg, scope, &steps, copy, &setting)?),
            Err(e) => problems.push(format!("{}: {e:#}", it.name)),
        }
    }
    Ok((placed, problems))
}

/// What `settle` changed.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Settled {
    /// Removed: installed only because something required them, and nothing does now.
    pub removed: Vec<Installed>,
    /// Kept as the scope's own: nothing requires them now, but they have local edits.
    pub kept: Vec<Installed>,
}

/// Bring `required_by`, requirement pins and orphans in line with what the
/// installed items declare now. An item installed only because something
/// required it is removed once nothing does, unless it has local edits.
pub fn settle(scope: &Scope) -> Result<Settled> {
    let mut done = Settled::default();
    loop {
        let mut st = install::load_state(scope)?;
        let asked = demands(scope, &st);
        let mut changed = false;
        for it in &mut st.items {
            let d = asked
                .get(&(it.registry.clone(), it.name.clone()))
                .cloned()
                .unwrap_or_default();
            let mut by: Vec<String> = d
                .iter()
                .map(|(n, _)| n.clone())
                .filter(|n| *n != it.name)
                .collect();
            by.sort();
            by.dedup();
            if by != it.required_by {
                it.required_by = by;
                changed = true;
            }
            match d.iter().find_map(|(_, s)| s.0.clone()) {
                Some(v) => {
                    if !it.pinned || it.selector != v.to_string() {
                        it.pinned = true;
                        it.selector = v.to_string();
                        changed = true;
                    }
                }
                None if it.reason.as_deref() == Some(REQUIRED) && it.pinned => {
                    it.pinned = false;
                    it.selector.clear();
                    changed = true;
                }
                None => {}
            }
        }
        // Keep what something asked for, directly or through a chain of
        // requirements; a cycle of requirements alone keeps nothing.
        let key = |i: &Installed| (i.registry.clone(), i.name.clone());
        let mut keep: BTreeSet<Key> = st
            .items
            .iter()
            .filter(|i| i.reason.as_deref() != Some(REQUIRED))
            .map(key)
            .collect();
        loop {
            let before = keep.len();
            for i in &st.items {
                if i.required_by
                    .iter()
                    .any(|d| keep.contains(&(i.registry.clone(), d.clone())))
                {
                    keep.insert(key(i));
                }
            }
            if keep.len() == before {
                break;
            }
        }
        let orphans: Vec<Installed> = st
            .items
            .iter()
            .filter(|i| !keep.contains(&key(i)))
            .cloned()
            .collect();
        if changed {
            install::save(scope, &st)?;
        }
        if orphans.is_empty() {
            return Ok(done);
        }
        for o in orphans {
            if install::is_edited(scope, &o) {
                let mut st = install::load_state(scope)?;
                if let Some(rec) = st
                    .items
                    .iter_mut()
                    .find(|i| i.kind == o.kind && i.short() == o.short())
                {
                    rec.reason = match scope {
                        Scope::Machine => None,
                        Scope::Project(_) => Some("requested".into()),
                    };
                }
                install::save(scope, &st)?;
                done.kept.push(o);
            } else {
                install::remove(scope, &o, false)?;
                done.removed.push(o);
            }
        }
    }
}

/// Before `it` stops being tracked (detach), make what only it required the
/// scope's own choice, so it is not removed as unrequired.
pub fn release(scope: &Scope, st: &mut StateFile, it: &Installed) {
    for o in &mut st.items {
        if o.registry == it.registry
            && o.required_by == [it.name.clone()]
            && o.reason.as_deref() == Some(REQUIRED)
        {
            o.reason = match scope {
                Scope::Machine => None,
                Scope::Project(_) => Some("requested".into()),
            };
        }
        o.required_by.retain(|d| *d != it.name);
    }
}

/// Check, at upload, that what `full` requires is published in `reg`. Returns
/// the entries that are not, as written.
pub fn unpublished(reg: &Registry, full: &str, requires: &[String]) -> Result<Vec<String>> {
    let mut missing = Vec::new();
    for raw in requires {
        let req = parse(raw).with_context(|| format!("`requires` of `{full}`"))?;
        if req.full() == full {
            bail!("`{full}` requires itself");
        }
        match reg.find(&req.namespace, &req.name)? {
            None => missing.push(raw.clone()),
            Some(it) if it.kind == Kind::Space => {
                bail!("`{full}` requires `{}`, a space template; only skills and personas can be required", req.full())
            }
            Some(_) => {
                let versions = reg.versions(&req.full());
                if versions.is_empty() || req.selector.pick(&versions).is_none() {
                    missing.push(raw.clone());
                }
            }
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_name_a_namespace_and_stay_in_the_registry() {
        let r = parse("acme/dso@2").unwrap();
        assert_eq!(r.full(), "acme/dso");
        assert_eq!(r.to_string(), "acme/dso@2");
        assert!(parse("acme/dso").unwrap().selector.is_latest());
        assert!(parse("dso").is_err());
        assert!(parse("team:acme/dso").is_err());
    }
}
