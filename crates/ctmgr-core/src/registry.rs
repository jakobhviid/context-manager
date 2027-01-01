//! A registry: a git repository with `registry.toml` (SPEC section 2), kept as a
//! managed clone under the data directory and refreshed on `fetch_interval`.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::names::Version;
use anyhow::{bail, Context, Result};
use semver::Version as AppVersion;
use serde::{Deserialize, Serialize};

use crate::config::{Config, RegistryConfig};
use crate::item::Kind;
use crate::names::{self, Reference};
use crate::{git, paths, ui};

/// The running app's version.
pub fn app_version() -> AppVersion {
    AppVersion::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| AppVersion::new(0, 0, 0))
}

/// Parse a ctmgr version (`min_ctmgr`, `recommended_ctmgr`), accepting a leading `v`.
pub fn parse_app_version(s: &str) -> Result<AppVersion> {
    AppVersion::parse(s.trim().trim_start_matches('v'))
        .with_context(|| format!("`{s}` is not a ctmgr version (want MAJOR.MINOR.PATCH)"))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Namespace {
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub min_ctmgr: Option<String>,
    #[serde(default)]
    pub recommended_ctmgr: Option<String>,
    #[serde(default)]
    pub categories: BTreeMap<String, String>,
    #[serde(default)]
    pub namespaces: BTreeMap<String, Namespace>,
    #[serde(default)]
    pub moved: BTreeMap<String, String>,
}

/// The app is older than a registry needs. The CLI turns this into an upgrade offer.
#[derive(Debug)]
pub struct TooOld {
    pub registry: String,
    pub need: String,
    pub have: String,
}

impl fmt::Display for TooOld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ctmgr {} is too old for registry `{}` (needs {})",
            self.have, self.registry, self.need
        )
    }
}

impl std::error::Error for TooOld {}

/// One item found in a registry's tree.
#[derive(Debug, Clone, Serialize)]
pub struct ItemRef {
    pub kind: Kind,
    pub namespace: String,
    pub name: String,
    #[serde(skip)]
    pub dir: PathBuf,
}

impl ItemRef {
    pub fn full(&self) -> String {
        names::full(&self.namespace, &self.name)
    }

    /// The path of the item inside the registry, `<kind dir>/<ns>/<name>`.
    pub fn tree_path(&self) -> String {
        format!("{}/{}/{}", self.kind.dir(), self.namespace, self.name)
    }
}

pub struct Registry {
    pub name: String,
    pub url: String,
    pub namespace: Option<String>,
    pub dir: PathBuf,
    pub manifest: Manifest,
    tags: BTreeMap<String, Vec<Version>>,
    /// The tag text of each version, which for versions published before
    /// counters is `name@1.1.0` rather than `name@1`.
    tag_names: BTreeMap<(String, Version), String>,
}

impl Registry {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    /// Open a configured registry: clone it if needed and fetch when stale.
    pub fn open(
        rc: &RegistryConfig,
        fetch_interval: Duration,
        refresh: Refresh,
    ) -> Result<Registry> {
        let dir = paths::registries_dir()?.join(&rc.name);
        if !dir.join(".git").exists() {
            fs::create_dir_all(dir.parent().context("registry dir has no parent")?)?;
            ui::info(&format!("cloning registry `{}` from {}", rc.name, rc.url));
            git::clone(&rc.url, &dir)?;
            stamp(&dir)?;
        } else {
            // The configured URL wins: a registry moved to another host, or was
            // removed and added again under the same name.
            let current = git::run(&dir, &["remote", "get-url", "origin"]).unwrap_or_default();
            let moved = current.trim() != rc.url;
            if moved {
                git::run(&dir, &["remote", "set-url", "origin", &rc.url])?;
            }
            let stale = match refresh {
                _ if moved => true,
                Refresh::Force => true,
                Refresh::Offline => false,
                Refresh::Auto => is_stale(&dir, fetch_interval),
            };
            if stale {
                if let Err(e) = sync(&dir) {
                    ui::warn(&format!(
                        "could not refresh registry `{}` ({e:#}); using the copy from {}",
                        rc.name,
                        age(&dir)
                    ));
                }
            }
        }
        Self::load(rc.name.clone(), rc.url.clone(), rc.namespace.clone(), dir)
    }

    /// Load a registry from a checkout without touching the network.
    pub fn load(
        name: String,
        url: String,
        namespace: Option<String>,
        dir: PathBuf,
    ) -> Result<Registry> {
        let mpath = dir.join("registry.toml");
        let text = fs::read_to_string(&mpath).with_context(|| {
            format!(
                "registry `{name}` has no registry.toml; it is not a registry yet \
                 (run `ctmgr init` in a checkout of it)"
            )
        })?;
        let manifest: Manifest =
            toml::from_str(&text).with_context(|| format!("parsing {}", mpath.display()))?;
        if let Some(min) = &manifest.min_ctmgr {
            let need = parse_app_version(min)?;
            let have = app_version();
            if have < need && have != AppVersion::new(0, 0, 0) {
                return Err(TooOld {
                    registry: name,
                    need: need.to_string(),
                    have: have.to_string(),
                }
                .into());
            }
        }
        let mut tags: BTreeMap<String, Vec<Version>> = BTreeMap::new();
        let mut tag_names = BTreeMap::new();
        if git::is_repo(&dir) {
            for t in git::run(&dir, &["tag", "--list"])?.lines() {
                if let Some((full, v)) = names::parse_tag(t.trim()) {
                    tags.entry(full.clone()).or_default().push(v.clone());
                    tag_names.insert((full, v), t.trim().to_string());
                }
            }
        }
        for v in tags.values_mut() {
            v.sort();
        }
        Ok(Registry {
            name,
            url,
            namespace,
            dir,
            manifest,
            tags,
            tag_names,
        })
    }

    /// Every item in the tree, sorted by kind, namespace, name.
    pub fn items(&self) -> Result<Vec<ItemRef>> {
        let mut out = Vec::new();
        for kind in Kind::ALL {
            let kdir = self.dir.join(kind.dir());
            let Ok(nss) = fs::read_dir(&kdir) else {
                continue;
            };
            for ns in nss.flatten() {
                if !ns.path().is_dir() {
                    continue;
                }
                let Ok(items) = fs::read_dir(ns.path()) else {
                    continue;
                };
                for it in items.flatten() {
                    let p = it.path();
                    if p.join(kind.manifest()).is_file() {
                        out.push(ItemRef {
                            kind,
                            namespace: ns.file_name().to_string_lossy().into_owned(),
                            name: it.file_name().to_string_lossy().into_owned(),
                            dir: p,
                        });
                    }
                }
            }
        }
        out.sort_by(|a, b| (a.kind, &a.namespace, &a.name).cmp(&(b.kind, &b.namespace, &b.name)));
        Ok(out)
    }

    pub fn find(&self, namespace: &str, name: &str) -> Result<Option<ItemRef>> {
        Ok(self
            .items()?
            .into_iter()
            .find(|i| i.namespace == namespace && i.name == name))
    }

    /// Published versions of a full name, ascending.
    pub fn versions(&self, full: &str) -> Vec<Version> {
        self.tags.get(full).cloned().unwrap_or_default()
    }

    pub fn latest(&self, full: &str) -> Option<Version> {
        self.versions(full).into_iter().max()
    }

    /// The git tag of a published version.
    pub fn tag_of(&self, full: &str, v: &Version) -> String {
        self.tag_names
            .get(&(full.to_string(), v.clone()))
            .cloned()
            .unwrap_or_else(|| names::tag(full, v))
    }

    pub fn commit_of(&self, full: &str, v: &Version) -> Result<String> {
        git::run(&self.dir, &["rev-list", "-n", "1", &self.tag_of(full, v)])
    }

    /// The message and date of a version's tag.
    pub fn tag_info(&self, full: &str, v: &Version) -> (String, String) {
        let t = format!("refs/tags/{}", self.tag_of(full, v));
        let msg = git::run(
            &self.dir,
            &["for-each-ref", "--format=%(contents:subject)", &t],
        )
        .unwrap_or_default();
        let date = git::run(
            &self.dir,
            &["for-each-ref", "--format=%(creatordate:short)", &t],
        )
        .unwrap_or_default();
        (msg, date)
    }

    /// Write the files of `item` at version `v` into `dest` (created, must not exist).
    pub fn extract(&self, item: &ItemRef, v: &Version, dest: &Path) -> Result<()> {
        let tag = self.tag_of(&item.full(), v);
        extract_tree(&self.dir, &tag, &item.tree_path(), dest)
    }

    /// The manifest of `item` as published at version `v`.
    pub fn meta_at(&self, item: &ItemRef, v: &Version) -> Result<crate::item::Meta> {
        let tag = self.tag_of(&item.full(), v);
        let spec = format!("{tag}:{}/{}", item.tree_path(), item.kind.manifest());
        let text = git::run(&self.dir, &["show", &spec])?;
        crate::item::parse_meta(item.kind, &text)
            .with_context(|| format!("reading {}@{v}", item.full()))
    }

    /// The git diff of an item between two versions.
    pub fn diff(&self, item: &ItemRef, from: &Version, to: &Version) -> Result<String> {
        let a = self.tag_of(&item.full(), from);
        let b = self.tag_of(&item.full(), to);
        git::run(&self.dir, &["diff", &a, &b, "--", &item.tree_path()])
    }

    pub fn is_owner(&self, namespace: &str, email: Option<&str>) -> bool {
        match self.manifest.namespaces.get(namespace) {
            Some(ns) => ns
                .owners
                .iter()
                .any(|o| o == "*" || Some(o.as_str()) == email),
            None => false,
        }
    }

    /// Re-read the tree and tags after a write.
    pub fn reload(self) -> Result<Registry> {
        Self::load(self.name, self.url, self.namespace, self.dir)
    }
}

/// How to treat the fetch interval for one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    Auto,
    Force,
    Offline,
}

fn stamp_path(dir: &Path) -> PathBuf {
    dir.join(".git").join("ctmgr-fetched")
}

fn stamp(dir: &Path) -> Result<()> {
    fs::write(stamp_path(dir), "")?;
    Ok(())
}

fn is_stale(dir: &Path, interval: Duration) -> bool {
    match fs::metadata(stamp_path(dir)).and_then(|m| m.modified()) {
        Ok(t) => SystemTime::now().duration_since(t).unwrap_or_default() >= interval,
        Err(_) => true,
    }
}

fn age(dir: &Path) -> String {
    match fs::metadata(stamp_path(dir)).and_then(|m| m.modified()) {
        Ok(t) => {
            let s = SystemTime::now()
                .duration_since(t)
                .unwrap_or_default()
                .as_secs();
            match s {
                0..=119 => "just now".into(),
                120..=7199 => format!("{} minutes ago", s / 60),
                7200..=172_799 => format!("{} hours ago", s / 3600),
                _ => format!("{} days ago", s / 86400),
            }
        }
        Err(_) => "an unknown time ago".into(),
    }
}

/// The remote branch the managed clone follows, e.g. `origin/main`.
pub fn upstream(dir: &Path) -> Result<Option<String>> {
    if let Ok(h) = git::run(dir, &["rev-parse", "--abbrev-ref", "origin/HEAD"]) {
        return Ok(Some(h));
    }
    for b in ["origin/main", "origin/master"] {
        if git::ok(dir, &["rev-parse", "--verify", "--quiet", b])? {
            return Ok(Some(b.to_string()));
        }
    }
    Ok(None)
}

/// Fetch and move the managed clone to the remote's state. The clone is never
/// edited by hand, so resetting it is safe.
pub fn sync(dir: &Path) -> Result<()> {
    git::run(
        dir,
        &[
            "fetch",
            "--quiet",
            "--prune",
            "--prune-tags",
            "--tags",
            "--force",
            "origin",
        ],
    )?;
    let _ = git::run(dir, &["remote", "set-head", "origin", "--auto"]);
    if let Some(up) = upstream(dir)? {
        git::run(dir, &["reset", "--quiet", "--hard", &up])?;
        git::run(dir, &["clean", "-fdq"])?;
    }
    stamp(dir)
}

/// Extract `path` from `rev` in the repository at `repo` into `dest`, stripping the
/// path prefix.
pub fn extract_tree(repo: &Path, rev: &str, path: &str, dest: &Path) -> Result<()> {
    let bytes = git::run_bytes(repo, &["archive", "--format=tar", rev, path])?;
    fs::create_dir_all(dest)?;
    let mut ar = tar::Archive::new(&bytes[..]);
    for entry in ar.entries()? {
        let mut e = entry?;
        let p = e.path()?.into_owned();
        let Ok(rel) = p.strip_prefix(path) else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        e.unpack(&target)?;
    }
    Ok(())
}

/// Everything ctmgr knows about the configured registries, opened lazily.
pub struct Registries {
    pub cfg: Config,
    pub refresh: Refresh,
    open: Vec<Registry>,
    loaded: bool,
}

impl Registries {
    pub fn new(cfg: Config, refresh: Refresh) -> Registries {
        Registries {
            cfg,
            refresh,
            open: Vec::new(),
            loaded: false,
        }
    }

    /// Open every configured registry.
    pub fn all(&mut self) -> Result<&mut Vec<Registry>> {
        if !self.loaded {
            if self.cfg.registries.is_empty() {
                let urls: Vec<String> = std::env::current_dir()
                    .ok()
                    .and_then(|d| crate::state::Project::find(&d))
                    .and_then(|r| crate::state::Project::open(&r).ok())
                    .map(|p| p.file.registries.values().cloned().collect())
                    .unwrap_or_default();
                if let Some(url) = urls.first() {
                    bail!(
                        "no registry configured; this project uses {url}: run `ctmgr install` to \
                         add it and install what the project lists, or `ctmgr setup --url {url} -y`"
                    );
                }
                bail!("no registry configured; run `ctmgr setup` (or `ctmgr registry add <name> <url>`)");
            }
            let interval = crate::config::parse_duration(&self.cfg.fetch_interval)?;
            for rc in &self.cfg.registries {
                let r = Registry::open(rc, interval, self.refresh)?;
                if rc.id.as_deref() != Some(r.id()) {
                    let _ = crate::config::update_registry(&rc.name, "id", r.id());
                }
                self.open.push(r);
            }
            self.loaded = true;
            self.recommend();
        }
        Ok(&mut self.open)
    }

    fn recommend(&self) {
        let have = app_version();
        let rec = self
            .open
            .iter()
            .filter_map(|r| r.manifest.recommended_ctmgr.as_deref())
            .filter_map(|v| parse_app_version(v).ok())
            .max();
        if let Some(rec) = rec {
            if have < rec && have != AppVersion::new(0, 0, 0) && daily_note_due() {
                ui::info(&format!(
                    "ctmgr {rec} is recommended for your registries (this is {have})"
                ));
            }
        }
    }

    pub fn by_name(&mut self, name: &str) -> Result<&mut Registry> {
        let all = self.all()?;
        let known: Vec<String> = all.iter().map(|r| r.name.clone()).collect();
        all.iter_mut().find(|r| r.name == name).with_context(|| {
            format!(
                "no registry named `{name}` (configured: {})",
                known.join(", ")
            )
        })
    }

    pub fn by_id(&mut self, id: &str) -> Result<Option<&mut Registry>> {
        Ok(self.all()?.iter_mut().find(|r| r.id() == id))
    }

    /// Resolve a reference to exactly one (registry index, item).
    pub fn resolve(&mut self, r: &Reference) -> Result<(usize, ItemRef)> {
        let mut hits = Vec::new();
        for (i, reg) in self.all()?.iter().enumerate() {
            if r.registry.as_deref().is_some_and(|n| n != reg.name) {
                continue;
            }
            for it in reg.items()? {
                if it.name == r.name && r.namespace.as_deref().is_none_or(|ns| ns == it.namespace) {
                    hits.push((i, it));
                }
            }
        }
        match hits.len() {
            1 => Ok(hits.remove(0)),
            0 => {
                if let Some(reg) = &r.registry {
                    self.by_name(reg)?;
                }
                bail!(
                    "no item matches `{}` (try `ctmgr search {}`)",
                    display_ref(r),
                    r.name
                )
            }
            _ => {
                let all = self.all()?;
                let names: Vec<String> = hits
                    .iter()
                    .map(|(i, it)| format!("  {}:{} ({})", all[*i].name, it.full(), it.kind))
                    .collect();
                bail!(
                    "`{}` is ambiguous; name one of:\n{}",
                    display_ref(r),
                    names.join("\n")
                )
            }
        }
    }

    pub fn get(&mut self, i: usize) -> Result<&mut Registry> {
        self.all()?
            .get_mut(i)
            .context("registry index out of range")
    }

    /// The registry new items go to, honouring `--to`, a project rule, then the default.
    pub fn target(&mut self, to: Option<&str>, project_rule: Option<&str>) -> Result<usize> {
        let default = self.cfg.default_registry.clone();
        let all = self.all()?;
        if let Some(n) = to {
            return all
                .iter()
                .position(|r| r.name == n || r.id() == n)
                .with_context(|| format!("no registry named `{n}`"));
        }
        if let Some(id) = project_rule {
            if let Some(i) = all.iter().position(|r| r.id() == id) {
                return Ok(i);
            }
            bail!("this project's standing rule names registry {id}, which is not configured here");
        }
        if let Some(d) = default {
            if let Some(i) = all.iter().position(|r| r.name == d) {
                return Ok(i);
            }
        }
        if all.len() == 1 {
            return Ok(0);
        }
        bail!(
            "several registries are configured and none is the default; pass --to <registry> \
             or set one with `ctmgr registry default <name>`"
        )
    }
}

fn daily_note_due() -> bool {
    let Ok(dir) = paths::state_dir() else {
        return false;
    };
    let p = dir.join("recommended-note");
    let due = match fs::metadata(&p).and_then(|m| m.modified()) {
        Ok(t) => {
            SystemTime::now().duration_since(t).unwrap_or_default() >= Duration::from_secs(86400)
        }
        Err(_) => true,
    };
    if due && std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(&p, "");
        return true;
    }
    false
}

pub fn display_ref(r: &Reference) -> String {
    let mut s = String::new();
    if let Some(reg) = &r.registry {
        s.push_str(reg);
        s.push(':');
    }
    if let Some(ns) = &r.namespace {
        s.push_str(ns);
        s.push('/');
    }
    s.push_str(&r.name);
    if r.has_selector {
        s.push('@');
        s.push_str(&r.selector.to_string());
    }
    s
}

/// A fresh registry id: `r-` and 12 hex characters derived from time and process.
pub fn new_id() -> String {
    use sha2::{Digest, Sha256};
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let seed = format!(
        "{}-{}-{:?}",
        now.as_nanos(),
        std::process::id(),
        std::thread::current().id()
    );
    format!(
        "r-{}",
        &crate::hash::hex(&Sha256::digest(seed.as_bytes()))[..12]
    )
}
