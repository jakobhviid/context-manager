//! Context spaces: creating a project from a space template, adopting an existing
//! repository, and upgrades with migration briefs (ARCHITECTURE "Spaces").

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::names::Version;
use anyhow::{bail, Context, Result};
use globset::{Glob, GlobSetBuilder};
use serde::Serialize;

use crate::install::{self, Scope};
use crate::item::{self, Kind, SpaceManifest, Variable};
use crate::names::{self, Reference};
use crate::registry::{ItemRef, Registries, Registry};
use crate::state::{Managed, Project, SpaceRecord};
use crate::{agentsmd, fsx, git, hash};

/// A resolved template chain, base first.
pub struct Chain {
    pub registry: usize,
    pub item: ItemRef,
    pub version: Version,
    /// (item, version, manifest, extracted dir), base first, this template last.
    pub layers: Vec<(ItemRef, Version, SpaceManifest, PathBuf)>,
    tmp: PathBuf,
}

impl Drop for Chain {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.tmp);
    }
}

impl Chain {
    pub fn variables(&self) -> Vec<Variable> {
        let mut out: Vec<Variable> = Vec::new();
        for (_, _, m, _) in &self.layers {
            for v in &m.variables {
                if !out.iter().any(|o| o.name == v.name) {
                    out.push(v.clone());
                }
            }
        }
        out
    }

    pub fn requires(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, _, m, _) in &self.layers {
            for r in &m.requires {
                if !out.contains(r) {
                    out.push(r.clone());
                }
            }
        }
        out
    }

    pub fn managed(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, _, m, _) in &self.layers {
            out.extend(m.managed.iter().cloned());
        }
        out
    }
}

/// Resolve a template reference at a version (or its selector) and extract every
/// layer of its `extends` chain.
pub fn resolve(regs: &mut Registries, r: &Reference, exact: Option<&Version>) -> Result<Chain> {
    let (ri, item) = regs.resolve(r)?;
    if item.kind != Kind::Space {
        bail!("`{}` is a {}, not a space template", item.full(), item.kind);
    }
    let reg = regs.get(ri)?;
    let versions = reg.versions(&item.full());
    let version = match exact {
        Some(v) => v.clone(),
        None => r
            .selector
            .pick(&versions)
            .cloned()
            .with_context(|| format!("`{}` has no published version matching", item.full()))?,
    };
    let tmp = std::env::temp_dir().join(format!(
        "ctmgr-space-{}-{}",
        std::process::id(),
        fsx::stamp()
    ));
    let mut layers = Vec::new();
    collect(reg, &item, &version, &tmp, &mut layers, 0)?;
    layers.reverse();
    Ok(Chain {
        registry: ri,
        item,
        version,
        layers,
        tmp,
    })
}

fn collect(
    reg: &Registry,
    item: &ItemRef,
    v: &Version,
    tmp: &Path,
    out: &mut Vec<(ItemRef, Version, SpaceManifest, PathBuf)>,
    depth: usize,
) -> Result<()> {
    if depth > 8 {
        bail!("`extends` goes more than eight templates deep; is there a cycle?");
    }
    let dir = tmp.join(format!("{depth}-{}", item.name));
    reg.extract(item, v, &dir)?;
    let m = item::read_space(&dir)?;
    let base = m.extends.clone();
    out.push((item.clone(), v.clone(), m, dir));
    if let Some(ext) = base {
        let r = Reference::parse(&ext)?;
        let ns = r
            .namespace
            .clone()
            .context("`extends` must name namespace/name")?;
        let bi = reg.find(&ns, &r.name)?.with_context(|| {
            format!(
                "`extends = \"{ext}\"`: no such template in registry `{}`",
                reg.name
            )
        })?;
        let bv = r
            .selector
            .pick(&reg.versions(&bi.full()))
            .cloned()
            .with_context(|| format!("`extends = \"{ext}\"`: no published version matches"))?;
        collect(reg, &bi, &bv, tmp, out, depth + 1)?;
    }
    Ok(())
}

pub type Vars = BTreeMap<String, Vec<String>>;

/// Values for every variable: given ones, else defaults. Missing ones are errors.
pub fn complete_vars(chain: &Chain, given: &Vars) -> Result<Vars> {
    let mut out = Vars::new();
    for v in chain.variables() {
        let val = match given.get(&v.name) {
            Some(x) => x.clone(),
            None => match &v.default {
                Some(d) => split_list(&v, d),
                None => bail!(
                    "variable `{}` has no value; pass --var {}=...",
                    v.name,
                    v.name
                ),
            },
        };
        out.insert(v.name.clone(), val);
    }
    Ok(out)
}

pub fn split_list(v: &Variable, s: &str) -> Vec<String> {
    if v.list {
        s.split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect()
    } else {
        vec![s.to_string()]
    }
}

fn substitute(text: &str, vars: &Vars) -> String {
    let mut out = text.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), &v.join(", "));
    }
    out
}

/// Expand one relative path into the paths it becomes.
fn expand_path(rel: &Path, vars: &Vars) -> Vec<PathBuf> {
    let mut acc = vec![PathBuf::new()];
    for comp in rel.components() {
        let s = comp.as_os_str().to_string_lossy().into_owned();
        let whole = s
            .strip_prefix("{{")
            .and_then(|x| x.strip_suffix("}}"))
            .and_then(|k| vars.get(k));
        match whole {
            Some(vals) if vals.len() != 1 => {
                let mut next = Vec::new();
                for a in &acc {
                    for v in vals {
                        next.push(a.join(v));
                    }
                }
                acc = next;
            }
            _ => {
                let seg = substitute(&s, vars);
                for a in &mut acc {
                    a.push(&seg);
                }
            }
        }
    }
    acc
}

/// Render the chain's `files/` into `dest`. Returns the relative paths written.
pub fn render(chain: &Chain, vars: &Vars, dest: &Path) -> Result<Vec<PathBuf>> {
    let mut written: Vec<PathBuf> = Vec::new();
    for (_, _, _, dir) in &chain.layers {
        let files = dir.join("files");
        if !files.is_dir() {
            continue;
        }
        for rel in hash::list_files(&files)? {
            let src = files.join(&rel);
            for out_rel in expand_path(&rel, vars) {
                let out = dest.join(&out_rel);
                if let Some(p) = out.parent() {
                    fs::create_dir_all(p)?;
                }
                let meta = fs::symlink_metadata(&src)?;
                fsx::remove(&out)?;
                if meta.file_type().is_symlink() {
                    fsx::symlink(&fs::read_link(&src)?, &out)?;
                } else {
                    let bytes = fs::read(&src)?;
                    match String::from_utf8(bytes) {
                        Ok(text) => fs::write(&out, substitute(&text, vars))?,
                        Err(e) => fs::write(&out, e.into_bytes())?,
                    }
                }
                if !written.contains(&out_rel) {
                    written.push(out_rel);
                }
            }
        }
    }
    written.sort();
    Ok(written)
}

fn managed_set(patterns: &[String]) -> Result<globset::GlobSet> {
    let mut b = GlobSetBuilder::new();
    for p in patterns {
        b.add(Glob::new(p).with_context(|| format!("bad `managed` pattern `{p}`"))?);
    }
    Ok(b.build()?)
}

#[derive(Debug, Clone, Serialize)]
pub struct Created {
    pub dir: String,
    pub template: String,
    pub version: String,
    pub files: usize,
    pub installed: Vec<install::Outcome>,
    pub agents_md: agentsmd::Fix,
}

/// Create a new space in `dest` from `chain`.
pub fn create(regs: &mut Registries, chain: &Chain, vars: &Vars, dest: &Path) -> Result<Created> {
    if dest.exists() && fs::read_dir(dest)?.next().is_some() {
        bail!(
            "{} is not empty; use `ctmgr space adopt` for an existing repository",
            dest.display()
        );
    }
    fs::create_dir_all(dest)?;
    let dest = fs::canonicalize(dest)?;
    let files = render(chain, vars, &dest)?;
    if !git::is_repo(&dest) {
        git::run(&dest, &["init", "--quiet"])?;
    }
    let reg = regs.get(chain.registry)?;
    let (reg_id, reg_url, reg_name) = (reg.id().to_string(), reg.url.clone(), reg.name.clone());
    let mut project = Project::open_or_create(&dest)?;
    project.file.space = Some(SpaceRecord {
        template: format!("{reg_id}:{}", chain.item.full()),
        version: chain.version.to_string(),
        pending: String::new(),
        variables: vars_to_toml(vars),
    });
    project.file.registries.insert(reg_id, reg_url);
    project.lock.managed = hash_managed(&dest, &files, &chain.managed())?;
    project.save()?;
    let installed = install_requires(regs, chain, &reg_name, &dest)?;
    let agents_md = agentsmd::apply(&dest)?;
    agentsmd::ensure_link(&dest)?;
    Ok(Created {
        dir: dest.display().to_string(),
        template: format!("{reg_name}:{}", chain.item.full()),
        version: chain.version.to_string(),
        files: files.len(),
        installed,
        agents_md,
    })
}

fn install_requires(
    regs: &mut Registries,
    chain: &Chain,
    reg_name: &str,
    dest: &Path,
) -> Result<Vec<install::Outcome>> {
    let mut out = Vec::new();
    for r in chain.requires() {
        let mut reference = Reference::parse(&r)?;
        if reference.registry.is_none() {
            reference.registry = Some(reg_name.to_string());
        }
        let opts = install::Options {
            reason: Some("space".into()),
            ..install::Options::default()
        };
        out.push(install::install(
            regs,
            &reference,
            &Scope::Project(dest.to_path_buf()),
            &opts,
        )?);
    }
    Ok(out)
}

fn vars_to_toml(vars: &Vars) -> BTreeMap<String, toml::Value> {
    vars.iter()
        .map(|(k, v)| {
            let val = if v.len() == 1 {
                toml::Value::String(v[0].clone())
            } else {
                toml::Value::Array(v.iter().cloned().map(toml::Value::String).collect())
            };
            (k.clone(), val)
        })
        .collect()
}

pub fn vars_from_toml(t: &BTreeMap<String, toml::Value>) -> Vars {
    t.iter()
        .map(|(k, v)| {
            let vals = match v {
                toml::Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect(),
                toml::Value::String(s) => vec![s.clone()],
                other => vec![other.to_string()],
            };
            (k.clone(), vals)
        })
        .collect()
}

fn hash_managed(root: &Path, files: &[PathBuf], patterns: &[String]) -> Result<Vec<Managed>> {
    let set = managed_set(patterns)?;
    let mut out = Vec::new();
    for f in files {
        if set.is_match(f) {
            let p = root.join(f);
            if p.is_file() {
                out.push(Managed {
                    path: f.display().to_string(),
                    hash: hash::hash_file(&p)?,
                });
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
pub struct Adopted {
    pub template: String,
    pub version: String,
    pub missing: Vec<String>,
    pub differing_managed: Vec<String>,
    pub requires_missing: Vec<String>,
    pub agents_md: agentsmd::Fix,
    /// Template files written because the repository lacked them (`--add-missing`).
    pub added: Vec<String>,
    /// Required items, installed at project scope.
    pub installed: Vec<install::Outcome>,
}

/// Record that the repository at `root` follows `chain`, and report the distance.
/// With `add_missing`, write the template's files the repository lacks; existing
/// files are never touched.
pub fn adopt(
    regs: &mut Registries,
    chain: &Chain,
    given: &Vars,
    root: &Path,
    add_missing: bool,
) -> Result<Adopted> {
    let agents_md = agentsmd::apply(root)?;
    let mut vars = given.clone();
    for v in chain.variables() {
        vars.entry(v.name.clone()).or_insert_with(|| {
            v.default
                .as_ref()
                .map(|d| split_list(&v, d))
                .unwrap_or_else(|| vec![format!("{{{{{}}}}}", v.name)])
        });
    }
    let tmp = std::env::temp_dir().join(format!(
        "ctmgr-adopt-{}-{}",
        std::process::id(),
        fsx::stamp()
    ));
    let files = render(chain, &vars, &tmp)?;
    let set = managed_set(&chain.managed())?;
    let mut missing = Vec::new();
    let mut added = Vec::new();
    let mut differing = Vec::new();
    for f in &files {
        let s = f.display().to_string();
        if s.contains("{{") || s.ends_with(".gitkeep") {
            continue;
        }
        let here = root.join(f);
        if !fsx::exists(&here) {
            if add_missing {
                if let Some(dir) = here.parent() {
                    fs::create_dir_all(dir)?;
                }
                let from = tmp.join(f);
                if from.is_symlink() {
                    fsx::symlink(&fs::read_link(&from)?, &here)?;
                } else {
                    fs::copy(&from, &here)?;
                }
                added.push(s);
            } else {
                missing.push(s);
            }
        } else if set.is_match(f)
            && here.is_file()
            && fs::read(&here).ok() != fs::read(tmp.join(f)).ok()
        {
            differing.push(s);
        }
    }
    let _ = fs::remove_dir_all(&tmp);
    let reg = regs.get(chain.registry)?;
    let (reg_id, reg_url, reg_name) = (reg.id().to_string(), reg.url.clone(), reg.name.clone());
    let mut project = Project::open_or_create(root)?;
    project.file.space = Some(SpaceRecord {
        template: format!("{reg_id}:{}", chain.item.full()),
        version: chain.version.to_string(),
        pending: String::new(),
        variables: vars_to_toml(given),
    });
    project.file.registries.insert(reg_id, reg_url);
    let present: Vec<PathBuf> = files
        .iter()
        .filter(|f| root.join(f).is_file())
        .cloned()
        .collect();
    project.lock.managed = hash_managed(root, &present, &chain.managed())?
        .into_iter()
        .filter(|m| !differing.contains(&m.path))
        .collect();
    project.save()?;
    let mut installed = Vec::new();
    let mut requires_missing = Vec::new();
    for r in chain.requires() {
        let mut reference = Reference::parse(&r)?;
        if reference.registry.is_none() {
            reference.registry = Some(reg_name.clone());
        }
        let opts = install::Options {
            reason: Some("space".into()),
            ..install::Options::default()
        };
        match install::install(regs, &reference, &Scope::Project(root.to_path_buf()), &opts) {
            Ok(o) => installed.push(o),
            Err(e) => requires_missing.push(format!("{r}: {e:#}")),
        }
    }
    Ok(Adopted {
        template: format!("{reg_name}:{}", chain.item.full()),
        version: chain.version.to_string(),
        missing,
        differing_managed: differing,
        requires_missing,
        agents_md,
        added,
        installed,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Upgrade {
    pub from: String,
    pub to: String,
    pub replaced: Vec<String>,
    pub kept_edited: Vec<String>,
    pub items: Vec<String>,
    pub brief: String,
}

/// The `[space]` record of a project and its template reference.
pub fn record(root: &Path) -> Result<(Project, SpaceRecord, Reference, String)> {
    let p = Project::open(root)?;
    let rec = p
        .file
        .space
        .clone()
        .context("this project was not made or adopted from a space template")?;
    let (reg_id, full) = rec
        .template
        .split_once(':')
        .context("bad `space.template` in ctmgr.toml")?;
    let r = Reference::parse(full)?;
    Ok((p, rec.clone(), r, reg_id.to_string()))
}

/// Start an upgrade: mechanical parts now, the rest as a brief for an agent.
pub fn upgrade(regs: &mut Registries, root: &Path, to: Option<&str>) -> Result<Upgrade> {
    let (mut project, rec, mut r, reg_id) = record(root)?;
    if !rec.pending.is_empty() {
        bail!("an upgrade to {} is already in progress; finish it with `ctmgr space upgrade --done` or `--abort`", rec.pending);
    }
    if git::is_repo(root) && !git::is_clean(root)? {
        bail!(
            "the project has uncommitted changes; commit them first, so git can undo the upgrade"
        );
    }
    let reg_name = regs
        .by_id(&reg_id)?
        .with_context(|| format!("the template's registry ({reg_id}) is not configured here"))?
        .name
        .clone();
    r.registry = Some(reg_name.clone());
    let from = names::parse_version(&rec.version)?;
    let target = match to {
        Some(v) => Some(names::parse_version(v)?),
        None => None,
    };
    let chain = resolve(regs, &r, target.as_ref())?;
    if chain.version <= from {
        bail!("already at {from}; nothing newer to upgrade to");
    }
    let vars = vars_from_toml(&rec.variables);
    let brief_dir = root
        .join(".ctmgr/upgrade")
        .join(format!("{from}-to-{}", chain.version));
    let tpl_dir = brief_dir.join("template");
    let files = render(
        &chain,
        &complete_vars(&chain, &vars).unwrap_or(vars.clone()),
        &tpl_dir,
    )?;

    // Managed files: replace the unedited ones.
    let set = managed_set(&chain.managed())?;
    let mut replaced = Vec::new();
    let mut kept = Vec::new();
    for f in &files {
        if !set.is_match(f) {
            continue;
        }
        let s = f.display().to_string();
        let here = root.join(f);
        let recorded = project
            .lock
            .managed
            .iter()
            .find(|m| m.path == s)
            .map(|m| m.hash.clone());
        let unedited =
            !here.exists() || recorded.as_deref() == hash::hash_file(&here).ok().as_deref();
        if unedited {
            if let Some(p) = here.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(tpl_dir.join(f), &here)?;
            replaced.push(s);
        } else {
            kept.push(s);
        }
    }

    // Notes for every version in between, from the new template's migrations.
    let reg = regs.get(chain.registry)?;
    let mut notes = String::new();
    let between: Vec<Version> = reg
        .versions(&chain.item.full())
        .into_iter()
        .filter(|v| v > &from && v <= &chain.version)
        .collect();
    let last_dir = &chain.layers.last().context("empty template chain")?.3;
    for v in &between {
        let p = last_dir.join("migrations").join(format!("{v}.md"));
        if let Ok(t) = fs::read_to_string(&p) {
            // Drop the note's own `# <version>` heading; the brief adds one.
            let t = t.trim();
            let body = match t.split_once('\n') {
                Some((first, rest)) if first.trim_start_matches('#').trim() == v.to_string() => {
                    rest.trim()
                }
                _ => t,
            };
            notes.push_str(&format!("\n## {v}\n\n{body}\n"));
        }
    }
    let diff = reg
        .diff(&chain.item, &from, &chain.version)
        .unwrap_or_default();
    fs::write(brief_dir.join("template.diff"), &diff)?;
    let brief = brief_text(
        &chain.item.full(),
        &from,
        &chain.version,
        &notes,
        &kept,
        &replaced,
    );
    fs::write(brief_dir.join("BRIEF.md"), &brief)?;

    project.file.space = Some(SpaceRecord {
        pending: chain.version.to_string(),
        ..rec
    });
    project.save()?;
    let items = install_requires(regs, &chain, &reg_name, root)?
        .into_iter()
        .map(|o| format!("{}@{} ({})", o.name, o.version, o.action))
        .collect();
    Ok(Upgrade {
        from: from.to_string(),
        to: chain.version.to_string(),
        replaced,
        kept_edited: kept,
        items,
        brief: brief_dir
            .join("BRIEF.md")
            .strip_prefix(root)
            .unwrap_or(&brief_dir)
            .display()
            .to_string(),
    })
}

fn brief_text(
    name: &str,
    from: &Version,
    to: &Version,
    notes: &str,
    kept: &[String],
    replaced: &[String],
) -> String {
    let mut s = format!(
        "# Upgrade this space from {name} {from} to {to}\n\n\
         This brief is for the agent carrying out the upgrade. ctmgr has already done the \
         mechanical part; the rest needs judgement, because this project's own files have \
         drifted from the template on purpose.\n\n\
         ## Rules\n\n\
         - Never change anything under `sources/`.\n\
         - Ask the person before deleting or moving any file that holds their content.\n\
         - Keep the project's own content; apply the template's changes around it.\n\
         - When a change depends on something the files do not tell you, ask the person.\n\
         - `AGENTS.md` is the one instruction file; `CLAUDE.md` stays a symlink to it.\n\
         - When done, run `ctmgr space upgrade --done` (it removes `.ctmgr/upgrade/`) and let the person review the git diff.\n\n\
         ## What changed, by version\n{}\n\
         ## Material\n\n\
         - `template.diff`: the template's own diff between the two versions.\n\
         - `template/`: the new template rendered with this project's variables, for reference.\n\n",
        if notes.trim().is_empty() { "\nThe template has no migration notes for these versions; read `template.diff`.\n".to_string() } else { notes.to_string() }
    );
    if !replaced.is_empty() {
        s.push_str("## Already replaced (managed files)\n\n");
        for r in replaced {
            s.push_str(&format!("- `{r}`\n"));
        }
        s.push('\n');
    }
    if !kept.is_empty() {
        s.push_str("## Managed files with local edits (not replaced)\n\nMerge the template's version from `template/` into each, keeping the local edits:\n\n");
        for k in kept {
            s.push_str(&format!("- `{k}`\n"));
        }
        s.push('\n');
    }
    s
}

/// Finish an upgrade: record the version, re-hash managed files, remove the brief.
pub fn finish(root: &Path, abort: bool) -> Result<String> {
    let (mut project, rec, _, _) = record(root)?;
    if rec.pending.is_empty() {
        bail!("no upgrade is in progress");
    }
    let dir = root.join(".ctmgr/upgrade");
    let pending = rec.pending.clone();
    if abort {
        project.file.space = Some(SpaceRecord {
            pending: String::new(),
            ..rec
        });
    } else {
        for m in &mut project.lock.managed {
            if let Ok(h) = hash::hash_file(&root.join(&m.path)) {
                m.hash = h;
            }
        }
        project.file.space = Some(SpaceRecord {
            version: pending.clone(),
            pending: String::new(),
            ..rec
        });
    }
    project.save()?;
    fsx::remove(&dir)?;
    let ctmgr_dir = root.join(".ctmgr");
    if ctmgr_dir.is_dir() && fs::read_dir(&ctmgr_dir)?.next().is_none() {
        fs::remove_dir(&ctmgr_dir)?;
    }
    Ok(pending)
}

#[derive(Debug, Clone, Serialize)]
pub struct SpaceStatus {
    pub template: String,
    pub version: String,
    pub latest: Option<String>,
    pub pending: Option<String>,
    pub edited_managed: Vec<String>,
}

pub fn status(regs: &mut Registries, root: &Path) -> Result<SpaceStatus> {
    let (project, rec, r, reg_id) = record(root)?;
    let (latest, name) = match regs.by_id(&reg_id)? {
        Some(reg) => (
            reg.latest(&names::full(r.namespace.as_deref().unwrap_or(""), &r.name))
                .map(|v| v.to_string()),
            format!(
                "{}:{}",
                reg.name,
                rec.template.split_once(':').map(|x| x.1).unwrap_or("")
            ),
        ),
        None => (None, rec.template.clone()),
    };
    let edited_managed = project
        .lock
        .managed
        .iter()
        .filter(|m| hash::hash_file(&root.join(&m.path)).ok().as_deref() != Some(m.hash.as_str()))
        .map(|m| m.path.clone())
        .collect();
    Ok(SpaceStatus {
        template: name,
        version: rec.version.clone(),
        latest,
        pending: (!rec.pending.is_empty()).then(|| rec.pending.clone()),
        edited_managed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_variables_expand_path_segments() {
        let mut vars = Vars::new();
        vars.insert("people".into(), vec!["alice".into(), "bob".into()]);
        vars.insert("project".into(), vec!["Grid".into()]);
        let out = expand_path(Path::new("temp/{{people}}/README.md"), &vars);
        assert_eq!(
            out,
            vec![
                PathBuf::from("temp/alice/README.md"),
                PathBuf::from("temp/bob/README.md")
            ]
        );
        assert_eq!(
            substitute("# {{project}} ({{people}})", &vars),
            "# Grid (alice, bob)"
        );
    }
}
