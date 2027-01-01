//! What happens to local edits (ARCHITECTURE "Drift: local edits are
//! improvements"): fork, merge, detach, and adopting items ctmgr did not install.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::install::{self, Scope};
use crate::item::Kind;
use crate::names::{self, Reference, Selector};
use crate::registry::Registries;
use crate::state::{self, Installed, Project};
use crate::upload::{self, Request};
use crate::{fsx, hash, paths};

fn installed_one(scope: &Scope, short: &str, kind: Option<Kind>) -> Result<Installed> {
    let st = install::load_state(scope)?;
    let hits: Vec<_> = st
        .find_any(short)
        .into_iter()
        .filter(|i| kind.is_none_or(|k| k == i.kind))
        .cloned()
        .collect();
    match hits.len() {
        0 => bail!("`{short}` is not installed at {} scope", scope.label()),
        1 => Ok(hits[0].clone()),
        _ => bail!("`{short}` is both a skill and a persona; pass --kind"),
    }
}

fn save(scope: &Scope, st: &state::StateFile) -> Result<()> {
    match scope {
        Scope::Machine => state::save_machine(st),
        Scope::Project(root) => {
            let mut p = Project::open(root)?;
            p.lock.items = st.items.clone();
            p.save()
        }
    }
}

/// Publish an installed item, with its local edits, as a new item derived from
/// the original, and switch this scope to the fork.
pub fn fork(
    regs: &mut Registries,
    scope: &Scope,
    short: &str,
    new_name: &str,
    to: Option<&str>,
    namespace: Option<String>,
    cwd: &Path,
) -> Result<upload::Report> {
    names::validate("name", new_name)?;
    let it = installed_one(scope, short, None)?;
    let origin = regs
        .by_id(&it.registry)?
        .map(|r| r.id().to_string())
        .unwrap_or(it.registry.clone());
    let src_dir = install::files_of(scope, &it);
    let staged = std::env::temp_dir()
        .join(format!(
            "ctmgr-fork-{}-{}",
            std::process::id(),
            fsx::stamp()
        ))
        .join(new_name);
    fsx::copy_dir(&src_dir, &staged)?;
    if it.kind != Kind::Space {
        crate::item::set_metadata_name(it.kind, &staged, new_name)?;
    }
    let req = Request {
        source: staged.display().to_string(),
        to: to.map(String::from),
        namespace,
        kind: Some(it.kind),
        message: Some(format!("forked from {}@{}", it.name, it.version)),
        derived_from: Some(format!("{origin}:{}@{}", it.name, it.version)),
        ..Request::default()
    };
    let report = upload::upload(regs, &req, cwd)?;
    // Switch: the edits now live in the fork, so the original can go.
    let _ = install::keep_copy(&src_dir, it.short());
    let mut st = install::load_state(scope)?;
    let mut clean = it.clone();
    clean.hash = hash::hash_dir(&src_dir)?;
    st.upsert(clean.clone());
    save(scope, &st)?;
    // The fork takes the original's place; what required the original gets it
    // back on the next `update`.
    install::remove(scope, &clean, true)?;
    let reference = Reference::parse(&format!("{}:{}", report.registry, report.name))?;
    install::install(
        regs,
        &reference,
        scope,
        &install::Options {
            reason: it.reason.clone(),
            ..Default::default()
        },
    )?;
    let _ = fs::remove_dir_all(staged.parent().unwrap_or(&staged));
    Ok(report)
}

/// Stop tracking an item; its files become the scope's own.
pub fn detach(scope: &Scope, short: &str) -> Result<Installed> {
    let it = installed_one(scope, short, None)?;
    let canonical = match scope {
        Scope::Machine => paths::expand(&it.path),
        Scope::Project(root) => root.join(&it.path),
    };
    if fsx::is_link(&canonical) {
        let target = fs::canonicalize(&canonical)?;
        fsx::remove(&canonical)?;
        fsx::copy_dir(&target, &canonical)?;
    }
    let mut st = install::load_state(scope)?;
    crate::deps::release(scope, &mut st, &it);
    st.remove(it.kind, it.short());
    save(scope, &st)?;
    if let Scope::Project(root) = scope {
        let mut p = Project::open(root)?;
        p.file
            .install
            .retain(|k, _| !k.ends_with(&format!(":{}", it.name)));
        p.save()?;
    }
    Ok(it)
}

/// Upload an item that ctmgr did not install, then track it.
pub fn adopt(
    regs: &mut Registries,
    scope: &Scope,
    source: &str,
    to: Option<&str>,
    namespace: Option<String>,
    kind: Option<Kind>,
    cwd: &Path,
) -> Result<upload::Report> {
    let agent_setting = regs.cfg.agents.clone();
    let ignore = regs.cfg.ignore.clone();
    let path = cwd.join(source);
    let (k, name, dir) = if path.is_dir() && Kind::of_dir(&path).is_some() {
        let d = fs::canonicalize(&path)?;
        let k = kind.or_else(|| Kind::of_dir(&d)).context("no manifest")?;
        (
            k,
            d.file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default(),
            d,
        )
    } else {
        install::foreign(scope, &agent_setting, &ignore)?
            .into_iter()
            .find(|(fk, n, _)| n == source && kind.is_none_or(|k| k == *fk))
            .with_context(|| {
                format!("no local `{source}` that ctmgr does not already track; pass a path")
            })?
    };
    let req = Request {
        source: dir.display().to_string(),
        to: to.map(String::from),
        namespace,
        kind: Some(k),
        message: Some("adopted".into()),
        ..Request::default()
    };
    // Where each copy really is, taken before anything is removed: one agent
    // folder may link to another, and a removed link no longer resolves.
    let real = fs::canonicalize(&dir).ok();
    let copies: Vec<(PathBuf, Option<PathBuf>)> = local_copies(scope, k, &name, &agent_setting)?
        .into_iter()
        .map(|d| {
            let c = fs::canonicalize(&d).ok();
            (d, c)
        })
        .collect();
    let report = upload::upload(regs, &req, cwd)?;
    // The published copy replaces the local one; keep a copy of the original.
    let kept = install::keep_copy(&dir, &name)?;
    crate::ui::info(&format!("kept the original in {}", paths::tilde(&kept)));
    for (d, c) in copies {
        if d == dir || (c.is_some() && c == real) {
            fsx::remove(&d)?;
        }
    }
    fsx::remove(&dir)?;
    let reference = Reference::parse(&format!("{}:{}", report.registry, report.name))?;
    install::install(regs, &reference, scope, &install::Options::default())?;
    Ok(report)
}

fn local_copies(scope: &Scope, kind: Kind, name: &str, setting: &str) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let base = match scope {
        Scope::Machine => paths::home()?.join(".agents"),
        Scope::Project(root) => root.join(".agents"),
    };
    out.push(base.join(kind.dir()).join(name));
    if kind == Kind::Skill {
        for a in crate::agents::selected(setting) {
            out.push(match scope {
                Scope::Machine => crate::agents::at(a.user_skills)?.join(name),
                Scope::Project(root) => root.join(a.project_skills).join(name),
            });
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
pub struct Merged {
    pub name: String,
    pub base: String,
    pub onto: String,
    pub clean: Vec<String>,
    pub conflicts: Vec<String>,
}

/// Three-way merge an edited item onto the registry's latest version: base is the
/// installed version, ours the local files, theirs the latest.
pub fn merge(regs: &mut Registries, scope: &Scope, short: &str) -> Result<Merged> {
    let it = installed_one(scope, short, None)?;
    let reg = regs
        .by_id(&it.registry)?
        .with_context(|| format!("`{}`: its registry is not configured here", it.name))?;
    let (ns, name) = names::split_full(&it.name)?;
    let item = reg.find(&ns, &name)?.context("no longer in its registry")?;
    let base_v = names::parse_version(&it.version)?;
    let sel = Selector::parse(&it.selector)?;
    let latest = sel
        .pick(&reg.versions(&it.name))
        .cloned()
        .context("no published version matches its selector")?;
    if latest <= base_v {
        bail!("`{short}` is based on {base_v}, which is the latest; nothing to merge (upload instead)");
    }
    let tmp = std::env::temp_dir().join(format!(
        "ctmgr-merge-{}-{}",
        std::process::id(),
        fsx::stamp()
    ));
    let (b, t, ours) = (tmp.join("base"), tmp.join("theirs"), tmp.join("ours"));
    reg.extract(&item, &base_v, &b)?;
    reg.extract(&item, &latest, &t)?;
    let installed_files = install::files_of(scope, &it);
    fsx::copy_dir(&installed_files, &ours)?;
    let theirs_hash = hash::hash_dir(&t)?;
    // Give base and ours the version line theirs has, written the way upload
    // writes it, so the merge sees only real changes. A manifest that does not
    // parse is merged as it is.
    let v = latest.to_string();
    let _ = crate::item::set_metadata(it.kind, &b, &[("version", &v)]);
    let _ = crate::item::set_metadata(it.kind, &ours, &[("version", &v)]);

    // The edit is already published as `latest` (uploaded from a copy, say):
    // switch to it, as `upload` would have.
    if hash::hash_dir(&ours)? == theirs_hash {
        let mut st = install::load_state(scope)?;
        let mut rec = it.clone();
        rec.hash = hash::hash_dir(&installed_files)?;
        st.upsert(rec);
        save(scope, &st)?;
        let setting = regs.cfg.agents.clone();
        let reg = regs
            .by_id(&it.registry)?
            .context("its registry is not configured here")?;
        install::place(
            reg,
            &item,
            &latest,
            scope,
            &install::Options {
                rename: (it.short() != name).then(|| it.short().to_string()),
                reason: it.reason.clone(),
                ..install::Options::default()
            },
            &sel,
            it.pinned,
            &setting,
        )?;
        let _ = fs::remove_dir_all(&tmp);
        return Ok(Merged {
            name: it.name,
            base: base_v.to_string(),
            onto: latest.to_string(),
            clean: Vec::new(),
            conflicts: Vec::new(),
        });
    }

    let mut files: Vec<PathBuf> = Vec::new();
    for d in [&b, &t, &ours] {
        for f in hash::list_files(d)? {
            if !files.contains(&f) {
                files.push(f);
            }
        }
    }
    let out_dir = tmp.join("out");
    fsx::copy_dir(&ours, &out_dir)?;
    let (mut clean, mut conflicts) = (Vec::new(), Vec::new());
    for f in files {
        let (bf, tf, of) = (b.join(&f), t.join(&f), ours.join(&f));
        let (be, te, oe) = (bf.exists(), tf.exists(), of.exists());
        let dst = out_dir.join(&f);
        let read = |p: &Path| fs::read(p).ok();
        let label = f.display().to_string();
        match (be, te, oe) {
            (_, true, false) if !be => {
                fs::create_dir_all(dst.parent().context("no parent")?)?;
                fs::copy(&tf, &dst)?;
                clean.push(label);
            }
            (true, false, true) if read(&bf) == read(&of) => {
                fsx::remove(&dst)?;
                clean.push(label);
            }
            (true, true, true) => {
                if read(&bf) == read(&tf) {
                    continue;
                }
                if read(&bf) == read(&of) {
                    fs::copy(&tf, &dst)?;
                    clean.push(label);
                    continue;
                }
                let out = std::process::Command::new("git")
                    .args([
                        "merge-file",
                        "-p",
                        "-L",
                        "local",
                        "-L",
                        "base",
                        "-L",
                        "registry",
                    ])
                    .arg(&of)
                    .arg(&bf)
                    .arg(&tf)
                    .output()
                    .context("running git merge-file")?;
                fs::write(&dst, &out.stdout)?;
                if out.status.code() == Some(0) {
                    clean.push(label);
                } else {
                    conflicts.push(label);
                }
            }
            _ => {}
        }
    }
    // The merged files become an edit on top of `latest`.
    let mut st = install::load_state(scope)?;
    let canonical = match scope {
        Scope::Machine => paths::expand(&it.path),
        Scope::Project(root) => root.join(&it.path),
    };
    let target_dir = match scope {
        Scope::Machine => paths::store_dir()?
            .join(&it.registry)
            .join(&ns)
            .join(&name)
            .join(latest.to_string()),
        Scope::Project(_) => canonical.clone(),
    };
    if !conflicts.iter().any(|c| c == it.kind.manifest()) {
        crate::item::set_metadata(it.kind, &out_dir, &[("version", &v)])?;
    }
    // Swap the finished merge in, so a failure leaves nothing half-written.
    let staged = fsx::temp_near(&target_dir)?;
    fsx::copy_dir(&out_dir, &staged)?;
    fsx::remove(&target_dir)?;
    fs::rename(&staged, &target_dir)?;
    if let Scope::Machine = scope {
        if fsx::is_link(&canonical) {
            fsx::place_link(&target_dir, &canonical, true)?;
        }
    }
    let mut rec = it.clone();
    rec.version = latest.to_string();
    rec.commit = reg.commit_of(&it.name, &latest)?;
    rec.hash = theirs_hash;
    st.upsert(rec);
    save(scope, &st)?;
    let _ = fs::remove_dir_all(&tmp);
    Ok(Merged {
        name: it.name,
        base: base_v.to_string(),
        onto: latest.to_string(),
        clean,
        conflicts,
    })
}
