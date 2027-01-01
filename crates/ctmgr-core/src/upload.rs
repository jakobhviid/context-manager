//! Publishing items to a registry (SPEC section 8), and moving or copying them
//! between registries.

use std::path::{Path, PathBuf};

use crate::names::Version;
use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::install::{self, Scope};
use crate::item::{self, Kind};
use crate::names::{self, Selector};
use crate::registry::{self, ItemRef, Registries, Registry};
use crate::state::{Installed, Project};
use crate::{fsx, git, hash};

#[derive(Debug, Clone, Default)]
pub struct Request {
    /// A path, or the short name of an installed or local item.
    pub source: String,
    pub to: Option<String>,
    pub namespace: Option<String>,
    pub kind: Option<Kind>,
    /// Publish at this version instead of the next one (copy and move keep theirs).
    pub version: Option<String>,
    pub overwrite: bool,
    pub message: Option<String>,
    /// Written into the manifest as provenance (copy, move, fork).
    pub derived_from: Option<String>,
    /// Publish under this name instead of the source's (fork, copy).
    pub rename: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub name: String,
    pub kind: Kind,
    pub registry: String,
    pub version: String,
    pub previous: Option<String>,
    pub action: &'static str,
    pub tag: String,
}

/// Where the files to publish come from.
struct Source {
    dir: PathBuf,
    kind: Kind,
    name: String,
    installed: Option<(Scope, Installed)>,
}

/// The installed item whose files are the folder `dir` (canonical), if any.
fn installed_at(scopes: &[Scope], dir: &Path, kind: Option<Kind>) -> Result<Option<Source>> {
    for scope in scopes {
        let st = install::load_state(scope)?;
        for it in &st.items {
            if kind.is_some_and(|k| k != it.kind) {
                continue;
            }
            let files = install::files_of(scope, it);
            if std::fs::canonicalize(&files).is_ok_and(|f| f == dir) {
                return Ok(Some(Source {
                    dir: files,
                    kind: it.kind,
                    name: names::split_full(&it.name)?.1,
                    installed: Some((scope.clone(), it.clone())),
                }));
            }
        }
    }
    Ok(None)
}

fn find_source(
    req: &Request,
    cwd: &Path,
    agent_setting: &str,
    ignore: &crate::config::Ignore,
) -> Result<Source> {
    let mut scopes = Vec::new();
    if let Some(root) = Project::find(cwd) {
        scopes.push(Scope::Project(root));
    }
    scopes.push(Scope::Machine);
    let p = cwd.join(&req.source);
    let looks_like_path = req.source.contains('/') || req.source.starts_with('.');
    if p.is_dir() && (looks_like_path || Kind::of_dir(&p).is_some()) {
        let dir = std::fs::canonicalize(&p)?;
        // An install folder (on the machine, a link into the version store)
        // is that installed item, not a folder named after a store version.
        if let Some(src) = installed_at(&scopes, &dir, req.kind)? {
            return Ok(src);
        }
        // A bare name that is also an installed item is ambiguous: publishing
        // the folder would leave the edited install behind.
        if !looks_like_path {
            for scope in &scopes {
                let st = install::load_state(scope)?;
                if let Some(it) = st
                    .find_any(&req.source)
                    .into_iter()
                    .find(|i| req.kind.is_none_or(|k| k == i.kind))
                {
                    bail!(
                        "`{0}` is both an installed {1} ({2}, {3} scope) and a folder here; \
                         `ctmgr upload ./{0}` publishes the folder, `ctmgr upload {2}` the installed copy",
                        req.source,
                        it.kind,
                        it.name,
                        scope.label()
                    );
                }
            }
        }
        let kind = match req.kind {
            Some(k) => k,
            None => Kind::of_dir(&dir).with_context(|| {
                format!(
                    "{} holds no SKILL.md, PERSONA.md or SPACE.toml",
                    dir.display()
                )
            })?,
        };
        let name = dir
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Ok(Source {
            dir,
            kind,
            name,
            installed: None,
        });
    }
    let short = req
        .source
        .rsplit('/')
        .next()
        .unwrap_or(&req.source)
        .to_string();
    for scope in &scopes {
        let st = install::load_state(scope)?;
        let hits: Vec<_> = st
            .find_any(&short)
            .into_iter()
            .filter(|i| req.kind.is_none_or(|k| k == i.kind))
            .cloned()
            .collect();
        if hits.len() > 1 {
            bail!("`{short}` is both a skill and a persona; pass --kind");
        }
        if let Some(it) = hits.into_iter().next() {
            return Ok(Source {
                dir: install::files_of(scope, &it),
                kind: it.kind,
                name: names::split_full(&it.name)?.1,
                installed: Some((scope.clone(), it)),
            });
        }
    }
    for scope in &scopes {
        let found: Vec<_> = install::foreign(scope, agent_setting, ignore)?
            .into_iter()
            .filter(|(k, n, _)| *n == short && req.kind.is_none_or(|rk| rk == *k))
            .collect();
        if let Some((kind, name, dir)) = found.into_iter().next() {
            return Ok(Source {
                dir: std::fs::canonicalize(&dir)?,
                kind,
                name,
                installed: None,
            });
        }
    }
    bail!("no item `{short}` installed or found in an agent's folder; pass a path to it")
}

/// Publish an item.
pub fn upload(regs: &mut Registries, req: &Request, cwd: &Path) -> Result<Report> {
    let agent_setting = regs.cfg.agents.clone();
    let ignore = regs.cfg.ignore.clone();
    let src = find_source(req, cwd, &agent_setting, &ignore)?;
    let meta = item::validate_as(src.kind, &src.dir, &src.name)?;
    if item::SCAFFOLD_DESCRIPTIONS.contains(&meta.description.trim()) {
        bail!(
            "{}: `description` is still the placeholder from `ctmgr new`; write what the item does \
             and when to use it (agents choose by it)",
            src.kind.manifest()
        );
    }
    let size: u64 = hash::list_files(&src.dir)?
        .iter()
        .filter_map(|f| std::fs::metadata(src.dir.join(f)).ok())
        .map(|m| m.len())
        .sum();
    if size > 10 * 1024 * 1024 {
        bail!("`{}` is larger than 10 MiB", meta.name);
    }

    let project_rule = Project::find(cwd)
        .and_then(|r| Project::open(&r).ok())
        .and_then(|p| p.upload_rule().map(String::from));
    let ri = match (&src.installed, &req.to) {
        (Some((_, it)), None) => regs
            .all()?
            .iter()
            .position(|r| r.id() == it.registry)
            .with_context(|| {
                format!(
                    "`{}` came from registry {}, which is not configured here; pass --to",
                    it.name, it.registry
                )
            })?,
        (None, None) => match checkout_id(&src.dir, src.kind) {
            // A folder inside a registry checkout belongs to that registry.
            Some(id) if regs.all()?.iter().any(|r| r.id() == id) => {
                regs.all()?.iter().position(|r| r.id() == id).unwrap_or(0)
            }
            _ => regs.target(None, project_rule.as_deref())?,
        },
        _ => regs.target(req.to.as_deref(), project_rule.as_deref())?,
    };
    // Publishing an installed item back to the registry it came from, under its
    // own name, is a new version of the same item, whether or not `--to` named
    // that registry: it continues from the installed version and refreshes it.
    let same_line = match &src.installed {
        Some((_, it)) => req.rename.is_none() && regs.get(ri)?.id() == it.registry,
        None => false,
    };
    let reg = regs.get(ri)?;
    let name = req.rename.clone().unwrap_or_else(|| src.name.clone());
    names::validate("name", &name)?;
    let namespace = match (&req.namespace, &src.installed) {
        (Some(ns), _) => ns.clone(),
        (None, Some((_, it))) if same_line => names::split_full(&it.name)?.0,
        _ => match checkout_namespace(&src.dir, src.kind)
            .filter(|_| req.rename.is_none())
            .or_else(|| reg.namespace.clone())
        {
            Some(ns) => ns,
            None => default_namespace(&reg.dir).with_context(|| {
                format!(
                    "no namespace known for registry `{}`; pass --namespace",
                    reg.name
                )
            })?,
        },
    };
    names::validate("namespace", &namespace)?;
    let base = src
        .installed
        .as_ref()
        .filter(|_| same_line)
        .map(|(_, it)| it.version.clone());

    let mut attempt = 0;
    loop {
        attempt += 1;
        registry::sync(&reg.dir).context("refreshing the registry before publishing")?;
        *reg = Registry::load(
            reg.name.clone(),
            reg.url.clone(),
            reg.namespace.clone(),
            reg.dir.clone(),
        )?;
        let email = git::user_email(&reg.dir);
        if !reg.manifest.namespaces.contains_key(&namespace) {
            bail!(
                "registry `{}` has no namespace `{namespace}`; create it with `ctmgr namespace create {namespace} --registry {}`",
                reg.name,
                reg.name
            );
        }
        if !reg.is_owner(&namespace, email.as_deref()) {
            let owners = reg
                .manifest
                .namespaces
                .get(&namespace)
                .map(|n| n.owners.join(", "))
                .unwrap_or_default();
            bail!(
                "you ({}) are not an owner of namespace `{namespace}` in registry `{}` (owners: {owners}); \
                 an owner can add you with `ctmgr namespace add-owner {namespace} <your email> --registry {}`, \
                 or publish it in a namespace you own with `--namespace <yours>`",
                email.as_deref().unwrap_or("no git user.email"),
                reg.name,
                reg.name
            );
        }
        let category = meta.category();
        if !reg.manifest.categories.contains_key(category) {
            bail!(
                "category `{category}` is not declared in registry `{}`",
                reg.name
            );
        }
        if let Some(existing) = reg
            .items()?
            .into_iter()
            .find(|i| i.namespace == namespace && i.name == name && i.kind != src.kind)
        {
            bail!(
                "`{}` already exists in `{}` as a {}; names are unique across kinds",
                existing.full(),
                reg.name,
                existing.kind
            );
        }
        let full = names::full(&namespace, &name);
        if src.kind != Kind::Space && !meta.requires.is_empty() {
            let missing = crate::deps::unpublished(reg, &full, &meta.requires)?;
            if !missing.is_empty() {
                bail!(
                    "`{full}` requires {}, which {} not published in registry `{}`; publish {} there first \
                     (`ctmgr copy <item> {} --with-requires` copies an item with what it requires)",
                    missing.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", "),
                    if missing.len() == 1 { "is" } else { "are" },
                    reg.name,
                    if missing.len() == 1 { "it" } else { "them" },
                    reg.name
                );
            }
        }
        let latest = reg.latest(&full);
        let item = ItemRef {
            kind: src.kind,
            namespace: namespace.clone(),
            name: name.clone(),
            dir: reg.dir.join(src.kind.dir()).join(&namespace).join(&name),
        };

        let (version, overwrite) = match &latest {
            None => (
                req.version
                    .as_deref()
                    .map(names::parse_version)
                    .transpose()?
                    .unwrap_or(Version::new(1, 0, 0)),
                false,
            ),
            Some(l) => {
                if same_content(reg, &item, l, &src.dir, req.derived_from.as_deref())? {
                    return Ok(Report {
                        name: full.clone(),
                        kind: src.kind,
                        registry: reg.name.clone(),
                        version: l.to_string(),
                        previous: Some(l.to_string()),
                        action: "unchanged",
                        tag: reg.tag_of(&full, l),
                    });
                }
                if let Some(b) = &base {
                    let bv = names::parse_version(b)?;
                    if &bv < l && !req.overwrite {
                        bail!(
                            "your copy of `{full}` is based on {bv}, but the registry is at {l}; \
                             run `ctmgr merge {name}` first so {l} is not lost"
                        );
                    }
                }
                if req.overwrite {
                    (l.clone(), true)
                } else if let Some(v) = &req.version {
                    let v = names::parse_version(v)?;
                    if reg.versions(&full).iter().any(|x| x >= &v) {
                        bail!(
                            "version {v} must be higher than every published version (latest {l})"
                        );
                    }
                    (v, false)
                } else {
                    (l.next(), false)
                }
            }
        };

        if src.kind == Kind::Space
            && !overwrite
            && latest.is_some()
            && !src
                .dir
                .join("migrations")
                .join(format!("{version}.md"))
                .is_file()
        {
            crate::ui::info(&format!(
                "no migrations/{version}.md: the upgrade brief for {version} will have only the diff; \
                 add a note when projects made from the template need to change"
            ));
        }

        // Write the item into the clone.
        fsx::remove(&item.dir)?;
        fsx::copy_dir(&src.dir, &item.dir)?;
        if name != src.name && src.kind != Kind::Space {
            item::set_metadata_name(src.kind, &item.dir, &name)?;
        }
        let mut fields = vec![("version", version.to_string())];
        if let Some(d) = &req.derived_from {
            fields.push(("derived_from", d.clone()));
        }
        let fields_ref: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        item::set_metadata(src.kind, &item.dir, &fields_ref)?;

        let tag = if overwrite {
            reg.tag_of(&full, &version)
        } else {
            names::tag(&full, &version)
        };
        // ctmgr 1.x reads only `1.2.3` tags; make it ask for an upgrade instead
        // of missing `name@3`.
        let needs_counters = !tag.rsplit_once('@').is_some_and(|(_, v)| v.contains('.'));
        let raised = needs_counters && raise_min_ctmgr(&reg.dir, COUNTERS_SINCE)?;
        // Older apps would install the item without what it requires.
        let needs_requires = src.kind != Kind::Space && !meta.requires.is_empty();
        let raised = (needs_requires && raise_min_ctmgr(&reg.dir, REQUIRES_SINCE)?) || raised;
        let msg = req.message.clone().unwrap_or_else(|| {
            if latest.is_none() {
                "first version".into()
            } else {
                "update".into()
            }
        });
        let subject = format!("{tag}: {msg}");
        git::run(&reg.dir, &["add", "-A", "--", &item.tree_path()])?;
        if raised {
            git::run(&reg.dir, &["add", "--", "registry.toml"])?;
        }
        if git::ok(&reg.dir, &["diff", "--cached", "--quiet"])? && !overwrite {
            bail!("nothing changed in the registry tree for `{full}`");
        }
        git::run(&reg.dir, &["commit", "--quiet", "-m", &subject])?;
        let mut tag_args = vec!["tag", "-a"];
        if overwrite {
            tag_args.push("-f");
        }
        tag_args.extend(["-m", msg.as_str(), tag.as_str()]);
        git::run(&reg.dir, &tag_args)?;
        let branch = registry::upstream(&reg.dir)?
            .map(|u| u.trim_start_matches("origin/").to_string())
            .unwrap_or_else(|| "main".into());
        let tag_ref = if overwrite {
            format!("+refs/tags/{tag}")
        } else {
            format!("refs/tags/{tag}")
        };
        let head = format!("HEAD:refs/heads/{branch}");
        match git::run(
            &reg.dir,
            &["push", "--quiet", "--atomic", "origin", &head, &tag_ref],
        ) {
            Ok(_) => {
                let _ = registry::sync(&reg.dir);
                *reg = Registry::load(
                    reg.name.clone(),
                    reg.url.clone(),
                    reg.namespace.clone(),
                    reg.dir.clone(),
                )?;
                if let Some((scope, it)) = &src.installed {
                    if same_line {
                        refresh_installed(reg, &item, &version, scope, it, &agent_setting)?;
                    }
                }
                return Ok(Report {
                    name: full,
                    kind: src.kind,
                    registry: reg.name.clone(),
                    version: version.to_string(),
                    previous: latest.map(|l| l.to_string()),
                    action: if overwrite {
                        "overwritten"
                    } else {
                        "published"
                    },
                    tag,
                });
            }
            Err(e) if attempt < 3 => {
                crate::ui::warn(&format!(
                    "the registry moved while publishing ({e:#}); checking again"
                ));
                let _ = git::run(&reg.dir, &["tag", "-d", &tag]);
                continue;
            }
            Err(e) => {
                let _ = git::run(&reg.dir, &["tag", "-d", &tag]);
                let _ = registry::sync(&reg.dir);
                return Err(e.context("publishing failed three times; nothing was published"));
            }
        }
    }
}

fn same_content(
    reg: &Registry,
    item: &ItemRef,
    v: &Version,
    src: &Path,
    derived_from: Option<&str>,
) -> Result<bool> {
    let tmp =
        std::env::temp_dir().join(format!("ctmgr-cmp-{}-{}", std::process::id(), fsx::stamp()));
    reg.extract(item, v, &tmp)?;
    // Compare without the version line, which the registry copy carries.
    let staged =
        std::env::temp_dir().join(format!("ctmgr-src-{}-{}", std::process::id(), fsx::stamp()));
    fsx::copy_dir(src, &staged)?;
    if item.kind != Kind::Space && item::read_meta(item.kind, &staged)?.name != item.name {
        item::set_metadata_name(item.kind, &staged, &item.name)?;
    }
    let v = v.to_string();
    let mut fields = vec![("version", v.as_str())];
    if let Some(d) = derived_from {
        fields.push(("derived_from", d));
    }
    item::set_metadata(item.kind, &staged, &fields)?;
    let a = hash::hash_dir(&tmp)?;
    let b = hash::hash_dir(&staged)?;
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::remove_dir_all(&staged);
    Ok(a == b)
}

/// After publishing an installed item, make the installed copy the new version.
fn refresh_installed(
    reg: &Registry,
    item: &ItemRef,
    v: &Version,
    scope: &Scope,
    it: &Installed,
    agent_setting: &str,
) -> Result<()> {
    let mut st = install::load_state(scope)?;
    let mut rec = it.clone();
    rec.hash = hash::hash_dir(&install::files_of(scope, it))?;
    st.upsert(rec);
    match scope {
        Scope::Machine => crate::state::save_machine(&st)?,
        Scope::Project(root) => {
            let mut p = Project::open(root)?;
            p.lock.items = st.items;
            p.save()?;
        }
    }
    let opts = install::Options {
        rename: (it.short() != item.name).then(|| it.short().to_string()),
        reason: it.reason.clone(),
        ..install::Options::default()
    };
    install::place(
        reg,
        item,
        v,
        scope,
        &opts,
        &Selector::parse(&it.selector)?,
        it.pinned,
        agent_setting,
    )?;
    Ok(())
}

/// The namespace of an item folder inside a registry checkout
/// (`<checkout>/<kind>/<namespace>/<name>`), if it is one.
fn checkout_namespace(dir: &Path, kind: Kind) -> Option<String> {
    let ns_dir = dir.parent()?;
    let kind_dir = ns_dir.parent()?;
    let root = kind_dir.parent()?;
    let is_checkout = kind_dir.file_name()? == kind.dir() && root.join("registry.toml").is_file();
    is_checkout
        .then(|| ns_dir.file_name().map(|n| n.to_string_lossy().into_owned()))
        .flatten()
}

/// The registry id of the checkout an item folder sits in, if it is in one.
fn checkout_id(dir: &Path, kind: Kind) -> Option<String> {
    checkout_namespace(dir, kind)?;
    let root = dir.parent()?.parent()?.parent()?;
    let text = std::fs::read_to_string(root.join("registry.toml")).ok()?;
    let m: registry::Manifest = toml::from_str(&text).ok()?;
    Some(m.id)
}

/// A person's namespace when none is configured: the local part of their git
/// email, as `ctmgr init` derives it.
pub fn default_namespace(repo: &Path) -> Option<String> {
    let email = git::user_email(repo)?;
    let ns = email
        .split('@')
        .next()?
        .to_lowercase()
        .replace(['.', '_', '+'], "-");
    names::validate("namespace", &ns).ok().map(|_| ns)
}

/// Copy or move an item to another registry, keeping its version number. What
/// it requires must exist in the target under the same name; with
/// `with_requires`, what does not is copied first (never moved), and the
/// item's `requires` name the copies. The item's own report comes last.
pub fn transfer(
    regs: &mut Registries,
    reference: &names::Reference,
    to: &str,
    namespace: Option<String>,
    moving: bool,
    with_requires: bool,
) -> Result<Vec<Report>> {
    let mut reports = Vec::new();
    let mut busy = Vec::new();
    transfer_one(
        regs,
        reference,
        to,
        namespace,
        moving,
        with_requires,
        &mut busy,
        &mut reports,
    )?;
    Ok(reports)
}

#[allow(clippy::too_many_arguments)]
fn transfer_one(
    regs: &mut Registries,
    reference: &names::Reference,
    to: &str,
    namespace: Option<String>,
    moving: bool,
    with_requires: bool,
    busy: &mut Vec<String>,
    reports: &mut Vec<Report>,
) -> Result<()> {
    let (si, item) = regs.resolve(reference)?;
    let src = regs.get(si)?;
    let latest = src
        .latest(&item.full())
        .with_context(|| format!("`{}` has no published version", item.full()))?;
    let v = if reference.has_selector {
        reference
            .selector
            .pick(&src.versions(&item.full()))
            .cloned()
            .context("no version matches")?
    } else {
        latest
    };
    let tmp = std::env::temp_dir()
        .join(format!(
            "ctmgr-transfer-{}-{}",
            std::process::id(),
            fsx::stamp()
        ))
        .join(&item.name);
    let provenance = format!("{}:{}@{v}", src.id(), item.full());
    let src_name = src.name.clone();
    let requires = src.meta_at(&item, &v)?.requires;

    // Requirements: the same name in the target, or copied there first.
    let key = format!("{src_name}:{}", item.full());
    if busy.contains(&key) {
        bail!(
            "`{}` is part of a cycle of requirements; copy those items one at a time",
            item.full()
        );
    }
    busy.push(key);
    let (ti, target_ns) = {
        let ti = regs.target(Some(to), None)?;
        let t = regs.get(ti)?;
        let ns = namespace
            .clone()
            .or_else(|| t.namespace.clone())
            .or_else(|| default_namespace(&t.dir));
        (ti, ns)
    };
    let mut rewritten = Vec::new();
    let mut changed = false;
    let mut missing = Vec::new();
    for raw in &requires {
        let Ok(r) = crate::deps::parse(raw) else {
            rewritten.push(raw.clone());
            continue;
        };
        let target = regs.get(ti)?;
        let there = target.find(&r.namespace, &r.name)?.is_some()
            && r.selector.pick(&target.versions(&r.full())).is_some();
        if there {
            rewritten.push(raw.clone());
            continue;
        }
        if !with_requires {
            missing.push(raw.clone());
            continue;
        }
        let ns = target_ns
            .clone()
            .with_context(|| format!("no namespace known for registry `{to}`; pass --namespace"))?;
        let sel = r
            .selector
            .0
            .as_ref()
            .map(|v| format!("@{v}"))
            .unwrap_or_default();
        let dep = names::Reference::parse(&format!("{src_name}:{}{sel}", r.full()))?;
        transfer_one(regs, &dep, to, Some(ns.clone()), false, true, busy, reports)?;
        let copied = names::full(&ns, &r.name);
        if copied != r.full() {
            changed = true;
        }
        rewritten.push(format!("{copied}{sel}"));
    }
    busy.pop();
    if !missing.is_empty() {
        bail!(
            "`{}` requires {}, which {} not in registry `{to}`; pass --with-requires to copy {} along, or copy {} first",
            item.full(),
            missing.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", "),
            if missing.len() == 1 { "is" } else { "are" },
            if missing.len() == 1 { "it" } else { "them" },
            if missing.len() == 1 { "it" } else { "them" },
        );
    }

    let src = regs.get(si)?;
    src.extract(&item, &v, &tmp)?;
    if changed {
        item::set_requires(item.kind, &tmp, &rewritten)?;
    }
    let req = Request {
        source: tmp.display().to_string(),
        to: Some(to.to_string()),
        namespace: if with_requires {
            target_ns.clone().or(namespace)
        } else {
            namespace
        },
        kind: Some(item.kind),
        version: Some(v.to_string()),
        message: Some(format!(
            "{} from {src_name}",
            if moving { "moved" } else { "copied" }
        )),
        derived_from: Some(provenance),
        ..Request::default()
    };
    let report = upload(regs, &req, Path::new("/"))?;
    if moving {
        let target_id = regs
            .all()?
            .iter()
            .find(|r| r.name == report.registry)
            .map(|r| r.id().to_string())
            .unwrap_or_default();
        let src = regs.get(si)?;
        mark_moved(src, &item, &format!("{target_id}:{}", report.name))?;
    }
    let _ = std::fs::remove_dir_all(tmp.parent().unwrap_or(&tmp));
    reports.push(report);
    Ok(())
}

fn mark_moved(reg: &mut Registry, item: &ItemRef, dest: &str) -> Result<()> {
    registry::sync(&reg.dir)?;
    let p = reg.dir.join("registry.toml");
    let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(&p)?.parse()?;
    if !doc.contains_key("moved") {
        doc["moved"] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    doc["moved"][item.full().as_str()] = toml_edit::value(dest);
    std::fs::write(&p, doc.to_string())?;
    git::run(&reg.dir, &["add", "registry.toml"])?;
    git::run(
        &reg.dir,
        &[
            "commit",
            "--quiet",
            "-m",
            &format!("{}: moved to {dest}", item.full()),
        ],
    )?;
    git::run(&reg.dir, &["push", "--quiet", "origin", "HEAD"])?;
    registry::sync(&reg.dir)?;
    Ok(())
}

/// The first ctmgr that reads counter versions (`name@3`).
const COUNTERS_SINCE: &str = "2.0.0";

/// The first ctmgr that installs what skills and personas require.
const REQUIRES_SINCE: &str = "2.1.0";

/// Raise `min_ctmgr` in the registry's `registry.toml` to `min` if it is lower.
/// Returns whether the file changed.
fn raise_min_ctmgr(dir: &Path, min: &str) -> Result<bool> {
    let path = dir.join("registry.toml");
    let text = std::fs::read_to_string(&path)?;
    let want = registry::parse_app_version(min)?;
    let mut changed = false;
    let mut found = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim_start();
        if !found && t.starts_with("min_ctmgr") && t.contains('=') {
            found = true;
            let cur = t
                .split_once('=')
                .map(|(_, v)| v.trim().trim_matches('"'))
                .unwrap_or("");
            if registry::parse_app_version(cur).map_or(true, |c| c < want) {
                out.push(format!("min_ctmgr = \"{min}\""));
                changed = true;
                continue;
            }
        }
        out.push(line.to_string());
    }
    if !found {
        // Top-level keys come before the first table.
        let at = out
            .iter()
            .position(|l| l.trim_start().starts_with('['))
            .unwrap_or(out.len());
        out.insert(at, format!("min_ctmgr = \"{min}\""));
        changed = true;
    }
    if changed {
        std::fs::write(&path, out.join("\n") + "\n")?;
    }
    Ok(changed)
}
