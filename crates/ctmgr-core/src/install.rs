//! Installing, updating and removing skills and personas (ARCHITECTURE "Scopes").
//! On the machine: a versioned store plus links. In a project: real files, with
//! relative links inside the repository only.

use std::fs;
use std::path::{Path, PathBuf};

use crate::names::Version;
use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::agents::{self, Agent};
use crate::hash;
use crate::item::{self, Kind};
use crate::names::{Reference, Selector};
use crate::registry::{ItemRef, Registries, Registry};
use crate::state::{self, Installed, Project, StateFile};
use crate::{fsx, paths, render};

#[derive(Debug, Clone)]
pub enum Scope {
    Machine,
    Project(PathBuf),
}

impl Scope {
    pub fn label(&self) -> &'static str {
        match self {
            Scope::Machine => "machine",
            Scope::Project(_) => "project",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Install under another short name.
    pub rename: Option<String>,
    /// Throw away local edits (a copy is kept first).
    pub discard: bool,
    /// Machine scope: copy instead of link.
    pub copy: bool,
    /// Skip rendering persona subagents.
    pub no_subagents: bool,
    /// Why it is in a project's lock.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub name: String,
    pub registry: String,
    pub kind: Kind,
    pub scope: &'static str,
    pub version: String,
    pub previous: Option<String>,
    pub action: &'static str,
    pub path: String,
    pub links: Vec<String>,
    pub rendered: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Items installed or moved because this one requires them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requirements: Vec<Outcome>,
    /// Items removed because nothing requires them any more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

/// Load the state file for a scope.
pub fn load_state(scope: &Scope) -> Result<StateFile> {
    match scope {
        Scope::Machine => state::machine(),
        Scope::Project(root) if !root.join("ctmgr.toml").exists() => Ok(StateFile::default()),
        Scope::Project(root) => Ok(Project::open(root)?.lock),
    }
}

fn abs(scope: &Scope, p: &str) -> PathBuf {
    match scope {
        Scope::Machine => paths::expand(p),
        Scope::Project(root) => root.join(p),
    }
}

fn rel(scope: &Scope, p: &Path) -> String {
    match scope {
        Scope::Machine => paths::tilde(p),
        Scope::Project(root) => p.strip_prefix(root).unwrap_or(p).display().to_string(),
    }
}

/// The folder an installed item's files are in (the store version on the machine).
pub fn files_of(scope: &Scope, it: &Installed) -> PathBuf {
    let p = abs(scope, &it.path);
    match scope {
        Scope::Machine => fs::canonicalize(&p).unwrap_or(p),
        Scope::Project(_) => p,
    }
}

/// Whether an installed item's files differ from what was installed.
pub fn is_edited(scope: &Scope, it: &Installed) -> bool {
    let dir = files_of(scope, it);
    match hash::hash_dir(&dir) {
        Ok(h) => h != it.hash,
        Err(_) => false,
    }
}

pub fn is_missing(scope: &Scope, it: &Installed) -> bool {
    !files_of(scope, it).is_dir()
}

fn canonical_dir(scope: &Scope, kind: Kind, short: &str) -> Result<PathBuf> {
    let base = match scope {
        Scope::Machine => paths::home()?.join(".agents"),
        Scope::Project(root) => root.join(".agents"),
    };
    Ok(base.join(kind.dir()).join(short))
}

/// The subagent files a persona renders to, with their text, from the persona's
/// files as they are now.
fn subagent_files(
    scope: &Scope,
    agents: &[&'static Agent],
    short: &str,
    files_dir: &Path,
    source: &str,
) -> Result<Vec<(PathBuf, String)>> {
    let mut meta = item::read_meta(Kind::Persona, files_dir)?;
    meta.name = short.to_string();
    let body = item::read_body(Kind::Persona, files_dir)?;
    let mut out = Vec::new();
    for a in agents {
        let Some((pdir, udir, fmt)) = a.subagents else {
            continue;
        };
        let dir = match scope {
            Scope::Machine => agents::at(udir)?,
            Scope::Project(root) => root.join(pdir),
        };
        out.push((
            dir.join(fmt.file_name(short)),
            render::subagent(fmt, &meta, &body, source),
        ));
    }
    Ok(out)
}

/// The rendered subagent files of an installed persona that no longer match
/// its files (edited since they were rendered), as (path, current text).
fn subagents_due(
    scope: &Scope,
    it: &Installed,
    reg_name: &str,
    setting: &str,
) -> Result<Vec<(PathBuf, String)>> {
    if it.kind != Kind::Persona || it.rendered.is_empty() {
        return Ok(Vec::new());
    }
    let dir = files_of(scope, it);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let short = Path::new(&it.path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let source = format!("{reg_name}:{}@{}", it.name, it.version);
    let agents = agents_for(scope, setting);
    let listed: Vec<PathBuf> = it.rendered.iter().map(|r| abs(scope, r)).collect();
    Ok(subagent_files(scope, &agents, &short, &dir, &source)?
        .into_iter()
        .filter(|(at, text)| {
            listed.contains(at) && fs::read_to_string(at).ok().as_ref() != Some(text)
        })
        .collect())
}

/// Rendered subagent files that lag behind their persona's files.
pub fn stale_subagents(
    scope: &Scope,
    it: &Installed,
    reg_name: &str,
    setting: &str,
) -> Vec<String> {
    subagents_due(scope, it, reg_name, setting)
        .map(|v| v.into_iter().map(|(at, _)| rel(scope, &at)).collect())
        .unwrap_or_default()
}

/// Render a persona's subagent files again from its files; returns the files written.
pub fn rerender_subagents(
    scope: &Scope,
    it: &Installed,
    reg_name: &str,
    setting: &str,
) -> Result<Vec<String>> {
    let mut done = Vec::new();
    for (at, text) in subagents_due(scope, it, reg_name, setting)? {
        fs::write(&at, text)?;
        done.push(rel(scope, &at));
    }
    Ok(done)
}

/// Render every installed persona's stale subagent files in `scope` again.
pub fn refresh_subagents(scope: &Scope, cfg: &crate::config::Config) -> Result<Vec<String>> {
    let mut done = Vec::new();
    for it in &load_state(scope)?.items {
        let reg_name = cfg
            .registries
            .iter()
            .find(|r| r.id.as_deref() == Some(it.registry.as_str()))
            .map(|r| r.name.clone())
            .unwrap_or_else(|| it.registry.clone());
        done.extend(rerender_subagents(scope, it, &reg_name, &cfg.agents)?);
    }
    Ok(done)
}

fn agents_for(scope: &Scope, setting: &str) -> Vec<&'static Agent> {
    match scope {
        Scope::Machine => agents::selected(setting),
        Scope::Project(root) => agents::for_project(setting, root),
    }
}

/// Keep a copy of edited files before they are replaced.
pub fn keep_copy(dir: &Path, short: &str) -> Result<PathBuf> {
    let dest = paths::discarded_dir()?.join(format!("{short}-{}", fsx::stamp()));
    fsx::copy_dir(dir, &dest)?;
    Ok(dest)
}

/// Install `reference` into `scope`.
pub fn install(
    regs: &mut Registries,
    reference: &Reference,
    scope: &Scope,
    opts: &Options,
) -> Result<Outcome> {
    let (ri, item) = regs.resolve(reference)?;
    if !item.kind.installable() {
        bail!(
            "`{}` is a space template; create a space from it with `ctmgr space new {} <dir>`",
            item.full(),
            item.full()
        );
    }
    let setting = regs.cfg.agents.clone();
    let link_mode = regs.cfg.link.clone();
    let reg = regs.get(ri)?;
    let versions = reg.versions(&item.full());
    let Some(v) = reference.selector.pick(&versions).cloned() else {
        if versions.is_empty() {
            bail!("`{}` has no published version yet", item.full());
        }
        bail!(
            "no version of `{}` matches @{} (published: {})",
            item.full(),
            reference.selector,
            versions
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    };
    let mut o = opts.clone();
    o.copy = o.copy || link_mode == "copy";
    let selector = if reference.has_selector {
        reference.selector.clone()
    } else {
        Selector::default()
    };
    let pinned = selector.is_exact();
    let st = load_state(scope)?;
    if let Some(prev) = st
        .items
        .iter()
        .find(|i| i.registry == reg.id() && i.name == item.full())
    {
        if prev.version != v.to_string() {
            if let Some((by, at)) = crate::deps::pinned_by(scope, reg.id(), &item.full())? {
                if at != v {
                    bail!(
                        "`{by}` requires `{}@{at}`; update or uninstall `{by}` first",
                        item.full()
                    );
                }
            }
        }
    }
    let requires = reg.meta_at(&item, &v)?.requires;
    let steps = crate::deps::plan(reg, scope, &item.full(), &requires)?;
    let mut out = place(reg, &item, &v, scope, &o, &selector, pinned, &setting)?;
    out.requirements = crate::deps::apply(reg, scope, &steps, o.copy, &setting)?;
    out.removed = settle_names(scope)?;
    Ok(out)
}

/// Settle requirements and name what was removed; edited items kept are said.
pub fn settle_names(scope: &Scope) -> Result<Vec<String>> {
    let done = crate::deps::settle(scope)?;
    for k in &done.kept {
        crate::ui::info(&format!(
            "{} is no longer required but has local edits; it stays as your own",
            k.name
        ));
    }
    Ok(done.removed.into_iter().map(|i| i.name).collect())
}

/// Put version `v` of `item` in place and record it.
#[allow(clippy::too_many_arguments)]
pub fn place(
    reg: &Registry,
    item: &ItemRef,
    v: &Version,
    scope: &Scope,
    opts: &Options,
    selector: &Selector,
    pinned: bool,
    agent_setting: &str,
) -> Result<Outcome> {
    let short = opts.rename.clone().unwrap_or_else(|| item.name.clone());
    crate::names::validate("name", &short)?;
    let mut st = load_state(scope)?;
    let previous = st.find(item.kind, &short).cloned();
    // The folder whose edits were already kept, so they are kept once.
    let mut kept_dir: Option<PathBuf> = None;

    if let Some(prev) = &previous {
        if prev.name != item.full() || prev.registry != reg.id() {
            bail!(
                "`{short}` is already installed from {}; install this one under another name with --as",
                prev.name
            );
        }
        if prev.version == v.to_string() && !is_edited(scope, prev) && !is_missing(scope, prev) {
            let mut kept = prev.clone();
            kept.selector = selector.to_string();
            kept.pinned = pinned;
            // Asking for an item that was there only as a requirement makes it
            // the scope's own choice.
            if prev.reason.as_deref() == Some(crate::deps::REQUIRED)
                && opts.reason.as_deref() != Some(crate::deps::REQUIRED)
            {
                kept.reason = reason_for(scope, opts);
                if let Scope::Project(root) = scope {
                    if kept.reason.as_deref() == Some("requested") {
                        let mut p = Project::open(root)?;
                        p.file.install.insert(
                            format!("{}:{}", reg.id(), item.full()),
                            selector.to_string(),
                        );
                        p.save()?;
                    }
                }
            }
            st.upsert(kept.clone());
            save_state(scope, &st, Some(reg))?;
            return Ok(outcome(reg, item, scope, &kept, None, "current", None));
        }
        if is_edited(scope, prev) {
            if !opts.discard {
                bail!(
                    "`{short}` has local edits; publish them (`ctmgr upload {short}`), fork them, \
                     or pass --discard to replace them (a copy is kept)"
                );
            }
            let kept = keep_copy(&files_of(scope, prev), &short)?;
            crate::ui::info(&format!("kept the edited copy in {}", paths::tilde(&kept)));
            kept_dir = fs::canonicalize(files_of(scope, prev)).ok();
        }
        remove_links(scope, prev)?;
    }

    let canonical = canonical_dir(scope, item.kind, &short)?;
    if previous.is_none() && fsx::exists(&canonical) {
        if !opts.discard {
            bail!(
                "{} exists and was not installed by ctmgr; publish it first (`ctmgr adopt {}`), \
                 replace it with --discard (a copy is kept), or install under another name with --as",
                canonical.display(),
                short
            );
        }
        let kept = keep_copy(&canonical, &short)?;
        crate::ui::info(&format!("kept the local copy in {}", paths::tilde(&kept)));
        fsx::remove(&canonical)?;
    }

    let files_dir = match scope {
        Scope::Machine => {
            // One folder per published version (and per alias, whose manifest
            // carries the alias as its name).
            let folder = if short == item.name {
                v.to_string()
            } else {
                format!("{v}-as-{short}")
            };
            let store = paths::store_dir()?
                .join(reg.id())
                .join(&item.namespace)
                .join(&item.name)
                .join(folder);
            let tmp = fsx::temp_near(&store)?;
            reg.extract(item, v, &tmp)?;
            if short != item.name {
                item::set_metadata_name(item.kind, &tmp, &short)?;
            }
            // A stored folder that no longer matches the published version was
            // edited through a link; keep it as a copy and store the real one.
            if store.is_dir() && hash::hash_dir(&store)? != hash::hash_dir(&tmp)? {
                if kept_dir.is_none() || kept_dir != fs::canonicalize(&store).ok() {
                    let kept = keep_copy(&store, &short)?;
                    crate::ui::info(&format!(
                        "the stored {short} {v} had local edits; kept them in {}",
                        paths::tilde(&kept)
                    ));
                }
                fsx::remove(&store)?;
            }
            if store.is_dir() {
                fs::remove_dir_all(&tmp)?;
            } else {
                fs::rename(&tmp, &store)?;
            }
            if opts.copy {
                fsx::remove(&canonical)?;
                fsx::copy_dir(&store, &canonical)?;
                canonical.clone()
            } else {
                fsx::place_link(&store, &canonical, previous.is_some())?;
                store
            }
        }
        Scope::Project(_) => {
            let tmp = fsx::temp_near(&canonical)?;
            reg.extract(item, v, &tmp)?;
            if short != item.name {
                item::set_metadata_name(item.kind, &tmp, &short)?;
            }
            fsx::remove(&canonical)?;
            fs::rename(&tmp, &canonical)?;
            canonical.clone()
        }
    };

    let mut links = Vec::new();
    let mut rendered = Vec::new();
    let agents = agents_for(scope, agent_setting);
    match item.kind {
        Kind::Skill => {
            for a in &agents {
                let dir = match scope {
                    Scope::Machine => agents::at(a.user_skills)?,
                    Scope::Project(root) => root.join(a.project_skills),
                };
                let at = dir.join(&short);
                // A tool folder that is a link to the canonical folder (or the
                // other way round) already shows the item.
                let same_folder = match (fs::canonicalize(&dir), canonical.parent()) {
                    (Ok(d), Some(p)) => fs::canonicalize(p).is_ok_and(|p| p == d),
                    _ => false,
                };
                if at == canonical || same_folder || links.contains(&rel(scope, &at)) {
                    continue;
                }
                match scope {
                    Scope::Machine if opts.copy => {
                        fsx::remove(&at)?;
                        fsx::copy_dir(&canonical, &at)?;
                    }
                    Scope::Machine => fsx::place_link(&canonical, &at, false)?,
                    Scope::Project(_) => {
                        let target = paths::relative(&dir, &canonical);
                        fsx::place_link(&target, &at, false)?;
                    }
                }
                links.push(rel(scope, &at));
            }
        }
        Kind::Persona if !opts.no_subagents => {
            let source = format!("{}:{}@{v}", reg.name, item.full());
            for (at, text) in subagent_files(scope, &agents, &short, &files_dir, &source)? {
                if let Some(dir) = at.parent() {
                    fs::create_dir_all(dir)?;
                }
                fs::write(&at, text)?;
                rendered.push(rel(scope, &at));
            }
        }
        _ => {}
    }

    let meta = item::read_meta(item.kind, &files_dir)?;
    let rec = Installed {
        kind: item.kind,
        registry: reg.id().to_string(),
        name: item.full(),
        version: v.to_string(),
        commit: reg.commit_of(&item.full(), v)?,
        hash: hash::hash_dir(&files_dir)?,
        selector: selector.to_string(),
        pinned,
        path: rel(scope, &canonical),
        links,
        rendered,
        category: meta.category().to_string(),
        reason: reason_for(scope, opts),
        required_by: previous
            .as_ref()
            .map(|p| p.required_by.clone())
            .unwrap_or_default(),
    };
    st.upsert(rec.clone());
    save_state(scope, &st, Some(reg))?;
    if let Scope::Project(root) = scope {
        let mut p = Project::open(root)?;
        if rec.reason.as_deref() == Some("requested") {
            p.file.install.insert(
                format!("{}:{}", reg.id(), item.full()),
                selector.to_string(),
            );
            p.save()?;
        }
    }
    let action = match &previous {
        None => "installed",
        Some(p) if p.version == rec.version => "restored",
        Some(_) => "updated",
    };
    Ok(outcome(
        reg,
        item,
        scope,
        &rec,
        previous.map(|p| p.version),
        action,
        None,
    ))
}

/// The reason to record: in a project, why it is there (`requested` unless
/// said); on the machine, only `required`, for what something else needs.
fn reason_for(scope: &Scope, opts: &Options) -> Option<String> {
    match scope {
        Scope::Machine => opts.reason.clone().filter(|r| r == crate::deps::REQUIRED),
        Scope::Project(_) => Some(opts.reason.clone().unwrap_or_else(|| "requested".into())),
    }
}

fn outcome(
    reg: &Registry,
    item: &ItemRef,
    scope: &Scope,
    rec: &Installed,
    previous: Option<String>,
    action: &'static str,
    note: Option<String>,
) -> Outcome {
    Outcome {
        name: item.full(),
        registry: reg.name.clone(),
        kind: item.kind,
        scope: scope.label(),
        version: rec.version.clone(),
        previous,
        action,
        path: rec.path.clone(),
        links: rec.links.clone(),
        rendered: rec.rendered.clone(),
        note,
        requirements: Vec::new(),
        removed: Vec::new(),
    }
}

/// Save the state of a scope.
pub fn save(scope: &Scope, st: &StateFile) -> Result<()> {
    save_state(scope, st, None)
}

fn save_state(scope: &Scope, st: &StateFile, reg: Option<&Registry>) -> Result<()> {
    match scope {
        Scope::Machine => state::save_machine(st),
        Scope::Project(root) => {
            crate::agentsmd::auto(root)?;
            let mut p = Project::open_or_create(root)?;
            p.lock.items = st.items.clone();
            if let Some(r) = reg {
                p.file.registries.insert(r.id().to_string(), r.url.clone());
            }
            p.save()
        }
    }
}

fn remove_links(scope: &Scope, it: &Installed) -> Result<()> {
    for l in it.links.iter().chain(&it.rendered) {
        fsx::remove(&abs(scope, l))?;
    }
    Ok(())
}

/// Remove an installed item from `scope`.
pub fn uninstall(
    scope: &Scope,
    short: &str,
    kind: Option<Kind>,
    discard: bool,
) -> Result<Installed> {
    let st = load_state(scope)?;
    let matches: Vec<Installed> = st
        .find_any(short)
        .into_iter()
        .filter(|i| kind.is_none_or(|k| i.kind == k))
        .cloned()
        .collect();
    let it = match matches.len() {
        0 => bail!("`{short}` is not installed at {} scope", scope.label()),
        1 => matches[0].clone(),
        _ => bail!("`{short}` is both a skill and a persona here; pass --kind"),
    };
    let by = crate::deps::dependents(scope, &it)?;
    if !by.is_empty() {
        bail!(
            "`{}` is required by {}; uninstall {} first (what only they required goes with them)",
            it.name,
            by.iter()
                .map(|b| format!("`{b}`"))
                .collect::<Vec<_>>()
                .join(", "),
            if by.len() == 1 { "it" } else { "them" }
        );
    }
    remove(scope, &it, discard)?;
    Ok(it)
}

/// Remove an installed item without asking whether anything requires it.
pub fn remove(scope: &Scope, it: &Installed, discard: bool) -> Result<()> {
    let short = it.short();
    let mut st = load_state(scope)?;
    if is_edited(scope, it) {
        if !discard {
            bail!(
                "`{short}` has local edits; publish them (`ctmgr upload {short}`) or pass --discard \
                 to remove it anyway (a copy is kept)"
            );
        }
        let kept = keep_copy(&files_of(scope, it), short)?;
        crate::ui::info(&format!("kept the edited copy in {}", paths::tilde(&kept)));
    }
    remove_links(scope, it)?;
    fsx::remove(&abs(scope, &it.path))?;
    st.remove(it.kind, short);
    save_state(scope, &st, None)?;
    if let Scope::Project(root) = scope {
        let mut p = Project::open(root)?;
        p.file
            .install
            .retain(|k, _| !k.ends_with(&format!(":{}", it.name)));
        p.save()?;
    }
    Ok(())
}

/// Set or clear the frozen flag.
pub fn pin(scope: &Scope, short: &str, on: bool) -> Result<Installed> {
    let mut st = load_state(scope)?;
    let it = st
        .find_any(short)
        .first()
        .cloned()
        .cloned()
        .with_context(|| format!("`{short}` is not installed at {} scope", scope.label()))?;
    if !on {
        if let Some((by, at)) = crate::deps::pinned_by(scope, &it.registry, &it.name)? {
            bail!(
                "`{by}` requires `{}@{at}`, so it stays pinned; update or uninstall `{by}` first",
                it.name
            );
        }
    }
    let mut it = it;
    it.pinned = on;
    if !on {
        it.selector.clear();
    }
    st.upsert(it.clone());
    save_state(scope, &st, None)?;
    Ok(it)
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateItem {
    pub name: String,
    pub kind: Kind,
    pub from: String,
    pub to: Option<String>,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Bring installed items up to date within their selectors. `only` limits it to
/// some short names; `dry` reports without changing anything.
pub fn update(
    regs: &mut Registries,
    scope: &Scope,
    only: &[String],
    dry: bool,
) -> Result<Vec<UpdateItem>> {
    let st = load_state(scope)?;
    let setting = regs.cfg.agents.clone();
    let copy = regs.cfg.link == "copy";
    let mut out = Vec::new();
    for listed in &st.items {
        if !only.is_empty()
            && !only
                .iter()
                .any(|o| o == listed.short() || *o == listed.name)
        {
            continue;
        }
        // An earlier item's requirements may have moved or pinned this one.
        let fresh = load_state(scope)?;
        let Some(it) = fresh
            .items
            .iter()
            .find(|i| i.kind == listed.kind && i.short() == listed.short())
        else {
            continue;
        };
        let mk = |status, to: Option<String>, note: Option<String>| UpdateItem {
            name: it.name.clone(),
            kind: it.kind,
            from: it.version.clone(),
            to,
            status,
            note,
        };
        let Some(reg) = regs.by_id(&it.registry)? else {
            out.push(mk(
                "skipped",
                None,
                Some("its registry is not configured here".into()),
            ));
            continue;
        };
        if let Some(dest) = reg.manifest.moved.get(&it.name).cloned() {
            let (dest_id, dest_name) = dest.split_once(':').unwrap_or(("", dest.as_str()));
            let dest_reg = regs.by_id(dest_id)?.map(|r| r.name.clone());
            let Some(dest_reg) = dest_reg else {
                out.push(mk(
                    "moved",
                    None,
                    Some(format!(
                        "moved to registry {dest_id}, which is not configured here"
                    )),
                ));
                continue;
            };
            if is_edited(scope, it) {
                out.push(mk("moved", None, Some(format!("moved to {dest_reg}:{dest_name}; has local edits, so upload or detach them first"))));
                continue;
            }
            if dry {
                out.push(mk(
                    "moved",
                    None,
                    Some(format!("would switch to {dest_reg}:{dest_name}")),
                ));
                continue;
            }
            let sel = if it.selector.is_empty() {
                String::new()
            } else {
                format!("@{}", it.selector)
            };
            let reference = Reference::parse(&format!("{dest_reg}:{dest_name}{sel}"))?;
            let by = crate::deps::dependents(scope, it)?;
            if !by.is_empty() {
                out.push(mk(
                    "moved",
                    None,
                    Some(format!(
                        "moved to {dest_reg}:{dest_name}; {} still require it here, so it stays until they move too",
                        by.join(", ")
                    )),
                ));
                continue;
            }
            remove(scope, it, false)?;
            let opts = Options {
                copy,
                reason: it.reason.clone(),
                ..Options::default()
            };
            let o = install(regs, &reference, scope, &opts)?;
            out.push(mk(
                "switched",
                Some(o.version),
                Some(format!("now from {dest_reg}:{dest_name}")),
            ));
            continue;
        }
        let sel = Selector::parse(&it.selector)?;
        let Some(latest) = sel.pick(&reg.versions(&it.name)).cloned() else {
            out.push(mk(
                "skipped",
                None,
                Some("no published version matches its selector".into()),
            ));
            continue;
        };
        let current = crate::names::parse_version(&it.version)?;
        let edited = is_edited(scope, it);
        let missing = is_missing(scope, it);
        if it.pinned && !missing {
            if let Some(newest) = reg.latest(&it.name).filter(|n| n > &current) {
                out.push(mk(
                    "pinned",
                    Some(newest.to_string()),
                    Some(format!(
                        "pinned at {current}; `ctmgr unpin {}` to follow",
                        it.short()
                    )),
                ));
                continue;
            }
        }
        if latest <= current && !missing {
            out.push(mk("current", None, None));
            continue;
        }
        if it.pinned && !missing {
            out.push(mk(
                "pinned",
                Some(latest.to_string()),
                Some(format!(
                    "frozen at {current}; `ctmgr unpin {}` to follow",
                    it.short()
                )),
            ));
            continue;
        }
        if edited {
            out.push(mk(
                "edited",
                Some(latest.to_string()),
                Some("has local edits; upload, fork, merge or --discard first".into()),
            ));
            continue;
        }
        let target = if missing && latest <= current {
            current.clone()
        } else {
            latest.clone()
        };
        if dry {
            out.push(mk(
                if missing { "missing" } else { "available" },
                Some(target.to_string()),
                None,
            ));
            continue;
        }
        let (ns, name) = crate::names::split_full(&it.name)?;
        let item = reg
            .find(&ns, &name)?
            .with_context(|| format!("`{}` is no longer in its registry", it.name))?;
        let opts = Options {
            rename: (it.short() != name).then(|| it.short().to_string()),
            copy,
            reason: it.reason.clone(),
            ..Options::default()
        };
        let requires = reg.meta_at(&item, &target)?.requires;
        let steps = match crate::deps::plan(reg, scope, &it.name, &requires) {
            Ok(s) => s,
            Err(e) => {
                out.push(mk(
                    "blocked",
                    Some(target.to_string()),
                    Some(format!("{e:#}")),
                ));
                continue;
            }
        };
        place(reg, &item, &target, scope, &opts, &sel, it.pinned, &setting)?;
        out.push(mk(
            if missing { "restored" } else { "updated" },
            Some(target.to_string()),
            None,
        ));
        for o in crate::deps::apply(reg, scope, &steps, copy, &setting)? {
            out.push(UpdateItem {
                name: o.name,
                kind: o.kind,
                from: o.previous.unwrap_or_default(),
                to: Some(o.version),
                status: "installed",
                note: o.note,
            });
        }
    }
    if dry {
        return Ok(out);
    }
    // What the items declare now (new versions, local edits) but lacks.
    let (placed, problems) = crate::deps::fill(regs, scope)?;
    for o in placed {
        out.push(UpdateItem {
            name: o.name,
            kind: o.kind,
            from: o.previous.unwrap_or_default(),
            to: Some(o.version),
            status: "installed",
            note: o.note,
        });
    }
    for p in problems {
        crate::ui::warn(&p);
    }
    let done = crate::deps::settle(scope)?;
    for r in done.removed {
        out.push(UpdateItem {
            name: r.name,
            kind: r.kind,
            from: r.version,
            to: None,
            status: "removed",
            note: Some("nothing requires it any more".into()),
        });
    }
    for k in done.kept {
        out.push(UpdateItem {
            name: k.name,
            kind: k.kind,
            from: k.version,
            to: None,
            status: "kept",
            note: Some(
                "nothing requires it any more, but it has local edits; it stays as your own".into(),
            ),
        });
    }
    Ok(out)
}

/// Restore a project from its lock: install exactly what it records.
pub fn restore(regs: &mut Registries, root: &Path) -> Result<Vec<Outcome>> {
    let p = Project::open(root)?;
    let scope = Scope::Project(root.to_path_buf());
    let setting = regs.cfg.agents.clone();
    let mut out = Vec::new();
    for it in &p.lock.items {
        if !is_missing(&scope, it) && !is_edited(&scope, it) {
            continue;
        }
        let Some(reg) = regs.by_id(&it.registry)? else {
            crate::ui::warn(&format!(
                "{}: its registry ({}) is not configured here; skipped",
                it.name, it.registry
            ));
            continue;
        };
        if is_edited(&scope, it) {
            crate::ui::warn(&format!("{} has local edits; left as it is", it.name));
            continue;
        }
        let (ns, name) = crate::names::split_full(&it.name)?;
        let item = reg
            .find(&ns, &name)?
            .with_context(|| format!("`{}` is no longer in its registry", it.name))?;
        let v = crate::names::parse_version(&it.version)?;
        let opts = Options {
            rename: (it.short() != name).then(|| it.short().to_string()),
            reason: it.reason.clone(),
            ..Options::default()
        };
        out.push(place(
            reg,
            &item,
            &v,
            &scope,
            &opts,
            &Selector::parse(&it.selector)?,
            it.pinned,
            &setting,
        )?);
    }
    Ok(out)
}

/// Remove store versions that no installed item uses.
pub fn cleanup(dry_run: bool) -> Result<Vec<String>> {
    let st = state::machine()?;
    let used: Vec<PathBuf> = st
        .items
        .iter()
        .filter_map(|i| fs::canonicalize(paths::expand(&i.path)).ok())
        .collect();
    let store = paths::store_dir()?;
    let mut removed = Vec::new();
    let Ok(regs) = fs::read_dir(&store) else {
        return Ok(removed);
    };
    for r in regs.flatten() {
        for ns in fs::read_dir(r.path())?.flatten() {
            for name in fs::read_dir(ns.path())?.flatten() {
                for ver in fs::read_dir(name.path())?.flatten() {
                    let p = fs::canonicalize(ver.path())?;
                    if !used.contains(&p) && !st.items.iter().any(|i| paths::expand(&i.path) == p) {
                        if !dry_run {
                            fs::remove_dir_all(&p)?;
                        }
                        removed.push(paths::tilde(&p));
                    }
                }
            }
        }
    }
    Ok(removed)
}

/// Folders of skills and personas that ctmgr did not install, in the places agents
/// read from. Returns (kind, short name, path).
pub fn foreign(
    scope: &Scope,
    agent_setting: &str,
    ignore: &crate::config::Ignore,
) -> Result<Vec<(Kind, String, PathBuf)>> {
    let st = load_state(scope)?;
    let mut dirs: Vec<(Kind, PathBuf)> = Vec::new();
    match scope {
        Scope::Machine => {
            let home = paths::home()?;
            dirs.push((Kind::Skill, home.join(".agents/skills")));
            dirs.push((Kind::Persona, home.join(".agents/personas")));
            for a in agents::selected(agent_setting) {
                dirs.push((Kind::Skill, agents::at(a.user_skills)?));
            }
        }
        Scope::Project(root) => {
            dirs.push((Kind::Skill, root.join(".agents/skills")));
            dirs.push((Kind::Persona, root.join(".agents/personas")));
            for a in agents::for_project(agent_setting, root) {
                dirs.push((Kind::Skill, root.join(a.project_skills)));
            }
        }
    }
    let mut out: Vec<(Kind, String, PathBuf)> = Vec::new();
    for (kind, d) in dirs {
        let Ok(entries) = fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !p.join(kind.manifest()).is_file() {
                continue;
            }
            if st.find(kind, &name).is_some() {
                continue;
            }
            let ignored = match kind {
                Kind::Skill => ignore.skills.contains(&name),
                _ => ignore.personas.contains(&name),
            };
            if ignored || out.iter().any(|(k, n, _)| *k == kind && *n == name) {
                continue;
            }
            out.push((kind, name, p));
        }
    }
    Ok(out)
}
