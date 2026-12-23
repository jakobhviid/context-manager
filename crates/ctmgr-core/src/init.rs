//! `ctmgr init`: turn a git repository into a registry, with a few sample entries
//! (ARCHITECTURE "A new registry starts with samples").

use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};
use include_dir::{include_dir, Dir};
use serde::Serialize;

use crate::item::{self, Kind};
use crate::registry::{self, app_version};
use crate::{git, names};

/// The sample registry, embedded at build time. It is also the test fixture.
pub static SAMPLES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../sample-registry");

#[derive(Debug, Clone, Serialize)]
pub struct Initialised {
    pub dir: String,
    pub id: String,
    pub namespace: String,
    pub items: Vec<String>,
    pub pushed: bool,
}

fn write_dir(d: &Dir, root: &Path) -> Result<()> {
    for f in d.files() {
        let p = root.join(f.path());
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&p, f.contents())?;
    }
    for sub in d.dirs() {
        write_dir(sub, root)?;
    }
    Ok(())
}

/// Initialise the repository at `dir`. `namespace` becomes the person's own
/// namespace, owned by their git email.
pub fn init(
    dir: &Path,
    name: Option<&str>,
    namespace: Option<&str>,
    samples: bool,
    push: bool,
) -> Result<Initialised> {
    if !git::is_repo(dir) {
        git::run(dir, &["init", "--quiet"])?;
    }
    if dir.join("registry.toml").exists() {
        bail!(
            "{} is already a registry (registry.toml exists)",
            dir.display()
        );
    }
    let email = git::user_email(dir)
        .context("set `git config user.email` first; it identifies namespace owners")?;
    let ns = match namespace {
        Some(n) => n.to_string(),
        None => email
            .split('@')
            .next()
            .unwrap_or("me")
            .to_lowercase()
            .replace(['.', '_', '+'], "-"),
    };
    names::validate("namespace", &ns)?;
    let reg_name = name.map(String::from).unwrap_or_else(|| {
        dir.file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_else(|| "registry".into())
    });
    let id = registry::new_id();

    if samples {
        write_dir(&SAMPLES, dir)?;
        fs::remove_file(dir.join("registry.toml")).ok();
    } else {
        for k in Kind::ALL {
            fs::create_dir_all(dir.join(k.dir()))?;
            fs::write(dir.join(k.dir()).join(".gitkeep"), "")?;
        }
    }
    let ver = app_version();
    let min = if ver == semver::Version::new(0, 0, 0) {
        "0.1.0".to_string()
    } else {
        format!("{}.{}.0", ver.major, ver.minor)
    };
    let mut manifest = format!(
        "format = 1\nid = \"{id}\"\nname = \"{reg_name}\"\nmin_ctmgr = \"{min}\"\n\n\
         [categories]\ngeneral = \"Shared for general use\"\nspace = \"Required by space templates\"\n\n\
         [namespaces.{ns}]\nowners = [\"{email}\"]\n"
    );
    if samples && ns != "team" {
        manifest.push_str("\n[namespaces.team]\nowners = [\"*\"]\n");
    }
    fs::write(dir.join("registry.toml"), manifest)?;

    git::run(dir, &["add", "-A"])?;
    git::run(
        dir,
        &["commit", "--quiet", "-m", "Context Manager registry"],
    )?;

    let mut items = Vec::new();
    if samples {
        let reg = registry::Registry::load(
            reg_name.clone(),
            String::new(),
            Some(ns.clone()),
            dir.to_path_buf(),
        )?;
        for it in reg.items()? {
            let meta = item::read_meta(it.kind, &it.dir)?;
            let v = names::parse_version(meta.version.as_deref().unwrap_or("1.0.0"))?;
            let tag = names::tag(&it.full(), &v);
            git::run(dir, &["tag", "-a", "-m", "sample", &tag])?;
            items.push(tag);
        }
    }
    let mut pushed = false;
    if push {
        git::run(dir, &["push", "--quiet", "-u", "origin", "HEAD"])?;
        git::run(dir, &["push", "--quiet", "origin", "--tags"])?;
        pushed = true;
    }
    Ok(Initialised {
        dir: dir.display().to_string(),
        id,
        namespace: ns,
        items,
        pushed,
    })
}

/// Add a namespace to a registry, owned by the caller.
pub fn namespace_create(reg: &mut registry::Registry, ns: &str) -> Result<()> {
    names::validate("namespace", ns)?;
    registry::sync(&reg.dir)?;
    let email = git::user_email(&reg.dir).context("set `git config user.email` first")?;
    let p = reg.dir.join("registry.toml");
    let mut doc: toml_edit::DocumentMut = fs::read_to_string(&p)?.parse()?;
    if doc.get("namespaces").and_then(|n| n.get(ns)).is_some() {
        bail!("namespace `{ns}` already exists in `{}`", reg.name);
    }
    if !doc.contains_key("namespaces") {
        let mut t = toml_edit::Table::new();
        t.set_implicit(true);
        doc["namespaces"] = toml_edit::Item::Table(t);
    }
    let mut t = toml_edit::Table::new();
    let mut owners = toml_edit::Array::new();
    owners.push(email);
    t["owners"] = toml_edit::value(owners);
    doc["namespaces"][ns] = toml_edit::Item::Table(t);
    commit_manifest(reg, &doc, &format!("namespace {ns}"))
}

/// Add an owner to a namespace you own.
pub fn namespace_add_owner(reg: &mut registry::Registry, ns: &str, owner: &str) -> Result<()> {
    registry::sync(&reg.dir)?;
    let email = git::user_email(&reg.dir);
    if !reg.is_owner(ns, email.as_deref()) {
        bail!("you are not an owner of namespace `{ns}` in `{}`", reg.name);
    }
    let p = reg.dir.join("registry.toml");
    let mut doc: toml_edit::DocumentMut = fs::read_to_string(&p)?.parse()?;
    let arr = doc["namespaces"][ns]["owners"]
        .as_array_mut()
        .context("namespace has no owners list")?;
    if !arr.iter().any(|v| v.as_str() == Some(owner)) {
        arr.push(owner);
    }
    commit_manifest(reg, &doc, &format!("namespace {ns}: add owner {owner}"))
}

fn commit_manifest(
    reg: &mut registry::Registry,
    doc: &toml_edit::DocumentMut,
    msg: &str,
) -> Result<()> {
    fs::write(reg.dir.join("registry.toml"), doc.to_string())?;
    git::run(&reg.dir, &["add", "registry.toml"])?;
    git::run(&reg.dir, &["commit", "--quiet", "-m", msg])?;
    git::run(&reg.dir, &["push", "--quiet", "origin", "HEAD"])?;
    registry::sync(&reg.dir)?;
    Ok(())
}
