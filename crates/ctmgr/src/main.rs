//! ctmgr (Context Manager): skills, personas and space templates shared through
//! plain git registries.
//!
//! This is the thin CLI layer; all logic lives in `ctmgr-core`. Each command
//! resolves its arguments, calls one core function, and renders the typed result
//! as text or `--json`, so the two views cannot drift (ARCHITECTURE.md).

use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use ctmgr_core::install::{self, Scope};
use ctmgr_core::item::{self, Kind};
use ctmgr_core::names::{self, Reference};
use ctmgr_core::registry::{Refresh, Registries, TooOld};
use ctmgr_core::state::Project;
use ctmgr_core::upload::{self, Request};
use ctmgr_core::{
    agentsmd, check, config, edits, git, init, paths, search, setup, space, status, ui,
};
use serde::Serialize;

mod completions;

const AFTER_HELP: &str = concat!(
    "Repository: https://github.com/jakobhviid/context-manager\n",
    "LLM guide: `ctmgr --llm` prints the full machine-readable reference ",
    "(every command and the design)."
);

#[derive(Parser)]
#[command(
    name = "ctmgr",
    version,
    about = "Context Manager: share skills, personas and space templates through git registries.",
    after_help = AFTER_HELP,
    after_long_help = AFTER_HELP,
    disable_help_subcommand = true
)]
struct Cli {
    /// Emit machine-readable JSON instead of human output.
    #[arg(long, global = true)]
    json: bool,

    /// Print the full LLM-readable guide (every command and the design) and exit.
    #[arg(long)]
    llm: bool,

    /// Show extra detail where available.
    #[arg(short = 'v', long, global = true)]
    verbose: bool,

    /// Do not fetch registries; use the local checkouts as they are.
    #[arg(long, global = true, conflicts_with = "refresh")]
    offline: bool,

    /// Fetch registries now, even if they were fetched recently.
    #[arg(long, global = true)]
    refresh: bool,

    #[command(subcommand)]
    cmd: Option<Cmd>,
}

/// Where an install or a change applies. Without either flag, the kind's default
/// applies: skills for the machine, personas for the current project.
#[derive(Args, Clone, Copy, Default)]
struct ScopeArgs {
    /// Apply to the machine (every project).
    #[arg(short = 'g', long, conflicts_with = "project")]
    global: bool,
    /// Apply to the current project.
    #[arg(short = 'p', long)]
    project: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// Find your registries and configure ctmgr (run once per machine).
    ///
    /// Detection order: the CTMGR_REGISTRY variable, registry checkouts in your
    /// development folders, then likely names (context-registry, skills,
    /// agent-skills) under the owners of the repositories you already have.
    Setup {
        /// Use this registry URL instead of detecting one.
        #[arg(long)]
        url: Option<String>,
        /// Local name for the registry (default: from the URL).
        #[arg(long)]
        name: Option<String>,
        /// Your own namespace in it (default: from your git email).
        #[arg(long)]
        namespace: Option<String>,
        /// Accept the first detected registry without asking.
        #[arg(short, long)]
        yes: bool,
    },
    /// Read or change settings in config.toml.
    Configure {
        #[command(subcommand)]
        action: ConfigureCmd,
    },
    /// Add, remove and list registries, and choose the default one.
    Registry {
        #[command(subcommand)]
        action: RegistryCmd,
    },
    /// Turn a git repository into a registry, with sample items.
    Init {
        /// The repository (default: the current directory).
        dir: Option<PathBuf>,
        /// The registry's suggested name (default: the folder name).
        #[arg(long)]
        name: Option<String>,
        /// Your namespace (default: from your git email).
        #[arg(long)]
        namespace: Option<String>,
        /// Start empty instead of with sample items.
        #[arg(long)]
        no_samples: bool,
        /// Push the result to `origin`.
        #[arg(long)]
        push: bool,
    },
    /// Validate a registry checkout (for CI). Exits 1 on errors.
    Check {
        /// The checkout (default: the current directory).
        dir: Option<PathBuf>,
    },
    /// Search items by name, description and content.
    Search {
        /// Words to search for.
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        /// Only this kind (skill, persona, space).
        #[arg(long)]
        kind: Option<String>,
        /// Only this category.
        #[arg(long)]
        category: Option<String>,
        /// At most this many results.
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Suggest skills and personas for a task, for an agent to choose from.
    ///
    /// Ranks by name, description, `use_when` and headings. No model is called;
    /// the agent asking makes the final choice, with the user's approval.
    Suggest {
        /// What the user wants, in their words.
        #[arg(required = true, num_args = 1..)]
        task: Vec<String>,
        /// Only this kind.
        #[arg(long)]
        kind: Option<String>,
        /// At most this many per kind.
        #[arg(long, default_value_t = 5)]
        limit: usize,
    },
    /// Show two or more items side by side.
    Compare {
        #[arg(required = true, num_args = 2..)]
        items: Vec<String>,
    },
    /// List items in the registries, or installed ones with --installed.
    List {
        /// Only this kind.
        #[arg(long)]
        kind: Option<String>,
        /// Only this registry.
        #[arg(long)]
        registry: Option<String>,
        /// List installed items instead.
        #[arg(long)]
        installed: bool,
    },
    /// Show an item: its manifest, text and versions.
    Show {
        /// `[registry:][namespace/]name[@version]`
        item: String,
    },
    /// List the published versions of an item.
    Versions { item: String },
    /// Install items. In a project, with no arguments, installs what ctmgr.lock lists.
    ///
    /// `name` follows the latest version; `name@3` pins version 3.
    Install {
        items: Vec<String>,
        #[command(flatten)]
        scope: ScopeArgs,
        /// Install under another name.
        #[arg(long = "as", value_name = "NAME")]
        rename: Option<String>,
        /// Replace local edits (a copy is kept in the discarded folder).
        #[arg(long)]
        discard: bool,
        /// Machine scope: copy the files instead of linking to the store.
        #[arg(long)]
        copy: bool,
        /// Personas: do not render subagent files.
        #[arg(long)]
        no_subagents: bool,
        /// Project scope: why the item is here (shown by `status`).
        #[arg(long)]
        reason: Option<String>,
    },
    /// Remove installed items.
    Uninstall {
        #[arg(required = true, num_args = 1..)]
        items: Vec<String>,
        #[command(flatten)]
        scope: ScopeArgs,
        /// Only this kind, when a skill and a persona share the name.
        #[arg(long)]
        kind: Option<String>,
        /// Remove even with local edits (a copy is kept).
        #[arg(long)]
        discard: bool,
    },
    /// Update installed items within their version selectors.
    Update {
        /// Only these items (default: all).
        items: Vec<String>,
        #[command(flatten)]
        scope: ScopeArgs,
        /// Report what would change without changing it.
        #[arg(long)]
        dry_run: bool,
    },
    /// Pin an installed item at its version, or at the version given.
    Pin {
        item: String,
        version: Option<String>,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Let a pinned item follow updates again.
    Unpin {
        item: String,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Remove stored versions that nothing on this machine links to. Registry
    /// checkouts and project files are not touched.
    Cleanup {
        /// List what would be removed without removing it.
        #[arg(long)]
        dry_run: bool,
    },
    /// Installed items, local edits, items ctmgr does not track, and the project's
    /// instruction file and space. Exits 1 when something needs attention.
    Status {
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Publish an item (a path, or an installed item with local edits).
    Upload {
        /// A path, or the name of an installed or local item.
        source: String,
        /// The registry to publish to (default: the project rule, then the default registry).
        #[arg(long)]
        to: Option<String>,
        /// The namespace (default: yours in that registry).
        #[arg(long)]
        namespace: Option<String>,
        /// The kind, when it cannot be told from the folder.
        #[arg(long)]
        kind: Option<String>,
        /// Replace the latest version instead of adding the next one.
        #[arg(long)]
        overwrite: bool,
        /// What changed: the commit and tag message, shown by `ctmgr versions`.
        #[arg(short, long)]
        message: Option<String>,
        /// Publish under another name.
        #[arg(long = "as", value_name = "NAME")]
        rename: Option<String>,
    },
    /// Publish an edited item as a new item derived from it, and switch to it.
    Fork {
        item: String,
        new_name: String,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        namespace: Option<String>,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Merge a newer registry version into an edited item, keeping the edits.
    Merge {
        item: String,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Stop tracking an item; its files stay as your own.
    Detach {
        item: String,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Publish an item ctmgr did not install, then track it.
    Adopt {
        /// A path, or the name of an item in an agent's folder.
        source: String,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        namespace: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Stop listing an untracked local item in `status`.
    Ignore {
        item: String,
        /// skill or persona (default: skill).
        #[arg(long, default_value = "skill")]
        kind: String,
    },
    /// Copy an item to another registry, keeping its version.
    Copy {
        item: String,
        /// The target registry.
        to: String,
        #[arg(long)]
        namespace: Option<String>,
        /// Also copy what the item requires that the target lacks.
        #[arg(long)]
        with_requires: bool,
    },
    /// Move an item to another registry and mark the original as moved.
    Move {
        item: String,
        to: String,
        #[arg(long)]
        namespace: Option<String>,
        /// Also copy (not move) what the item requires that the target lacks.
        #[arg(long)]
        with_requires: bool,
    },
    /// Start a new skill, persona or space template in a folder.
    New {
        /// skill, persona or space.
        kind: String,
        name: String,
        /// Where to create the folder (default: the current directory).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Print a registry's authoring guide (GUIDE.md).
    Guide {
        /// The registry (default: the default registry).
        registry: Option<String>,
    },
    /// Make AGENTS.md the instruction file, with CLAUDE.md as a link to it, and
    /// render edited personas' subagent files again.
    Fix,
    /// Create, adopt and upgrade context spaces.
    Space {
        #[command(subcommand)]
        action: SpaceCmd,
    },
    /// Create namespaces and add owners.
    Namespace {
        #[command(subcommand)]
        action: NamespaceCmd,
    },
    /// Print a shell completion script.
    Completions { shell: Shell },
}

#[derive(Subcommand)]
enum ConfigureCmd {
    /// Print a setting.
    Get { key: String },
    /// Change a setting.
    Set { key: String, value: String },
    /// Return a setting to its default.
    Unset { key: String },
    /// Print every setting.
    List,
    /// Print the setting names with their help.
    Keys,
}

#[derive(Subcommand)]
enum RegistryCmd {
    /// Add a registry and clone it.
    Add {
        name: String,
        url: String,
        /// Your namespace in it.
        #[arg(long)]
        namespace: Option<String>,
        /// Make it the default.
        #[arg(long)]
        default: bool,
    },
    /// Remove a registry from the configuration.
    Remove { name: String },
    /// List the configured registries.
    List,
    /// Choose the registry new items go to.
    Default { name: String },
}

#[derive(Subcommand)]
enum SpaceCmd {
    /// Create a new space from a template.
    New {
        /// `[registry:]namespace/name[@version]`
        template: String,
        dir: PathBuf,
        /// A variable, `name=value`. Lists are comma separated.
        #[arg(long = "var", value_name = "NAME=VALUE")]
        vars: Vec<String>,
    },
    /// Record that the current repository follows a template. Changes no files
    /// except making AGENTS.md the instruction file (CLAUDE.md links to it).
    Adopt {
        template: String,
        #[arg(long = "var", value_name = "NAME=VALUE")]
        vars: Vec<String>,
        /// Also write the template's files the repository lacks (never overwrites).
        #[arg(long)]
        add_missing: bool,
    },
    /// Show the space's template, version and pending upgrade.
    Status,
    /// Upgrade to a newer template version, writing a brief for an agent.
    Upgrade {
        /// Target version (default: the latest).
        #[arg(long)]
        to: Option<String>,
        /// Finish the pending upgrade.
        #[arg(long, conflicts_with_all = ["abort", "to"])]
        done: bool,
        /// Abandon the pending upgrade.
        #[arg(long, conflicts_with = "to")]
        abort: bool,
    },
}

#[derive(Subcommand)]
enum NamespaceCmd {
    /// Create a namespace owned by you.
    Create {
        namespace: String,
        #[arg(long)]
        registry: Option<String>,
    },
    /// Add an owner (a git email) to a namespace you own.
    AddOwner {
        namespace: String,
        email: String,
        #[arg(long)]
        registry: Option<String>,
    },
}

fn main() -> ExitCode {
    // Restore the default SIGPIPE disposition so `ctmgr list | head` ends quietly.
    // SAFETY: `signal` with a standard handler is async-signal-safe and this runs
    // once before any threads are spawned.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }

    // `--llm` and `--man` work from anywhere and need no subcommand. Scan only the
    // leading options so a later value equal to `--llm` cannot hijack them.
    let leading: Vec<String> = std::env::args()
        .skip(1)
        .take_while(|a| a.starts_with('-'))
        .collect();
    if leading.iter().any(|a| a == "--llm") {
        print!("{}", llm_guide());
        return ExitCode::SUCCESS;
    }
    if leading.iter().any(|a| a == "--man") {
        return match completions::print_man() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }

    let cli = Cli::parse();
    let json = cli.json;
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            if let Some(old) = e.downcast_ref::<TooOld>() {
                return too_old(old, json);
            }
            report_error(&e, json);
            ExitCode::FAILURE
        }
    }
}

fn report_error(e: &anyhow::Error, json: bool) {
    if json {
        #[derive(Serialize)]
        struct ErrorReport {
            error: String,
        }
        let doc = ErrorReport {
            error: format!("{e:#}"),
        };
        println!("{}", serde_json::to_string(&doc).unwrap_or_default());
    } else {
        ui::err(&format!("{e:#}"));
    }
}

fn interactive(json: bool) -> bool {
    !json && std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// The upgrade command for the way ctmgr was installed.
fn upgrade_command() -> (String, Vec<String>) {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::canonicalize(p).ok())
        .unwrap_or_default();
    let s = exe.to_string_lossy();
    if s.contains("/Cellar/") || s.contains("linuxbrew") || s.contains("/homebrew/") {
        (
            "brew".into(),
            vec!["upgrade".into(), "context-manager".into()],
        )
    } else {
        (
            "sh".into(),
            vec![
                "-c".into(),
                "curl -fsSL https://raw.githubusercontent.com/jakobhviid/context-manager/main/install.sh | sh".into(),
            ],
        )
    }
}

/// The app is too old for a registry: offer the upgrade (default yes), then re-run.
fn too_old(old: &TooOld, json: bool) -> ExitCode {
    let (prog, args) = upgrade_command();
    let shown = if prog == "brew" {
        "brew upgrade context-manager".to_string()
    } else {
        args[1].clone()
    };
    let auto = config::load().map(|c| c.update_auto).unwrap_or(false);
    let go = if auto {
        true
    } else if interactive(json) {
        dialoguer::Confirm::new()
            .with_prompt(format!("{old}. Upgrade now?"))
            .default(true)
            .interact()
            .unwrap_or(false)
    } else {
        report_error(&anyhow::anyhow!("{old}; upgrade with: {shown}"), json);
        return ExitCode::FAILURE;
    };
    if !go {
        ui::info(&format!("upgrade later with: {shown}"));
        return ExitCode::FAILURE;
    }
    ui::info(&format!("running {shown}"));
    match std::process::Command::new(&prog).args(&args).status() {
        Ok(s) if s.success() => {}
        _ => {
            ui::err(&format!("the upgrade failed; run it yourself: {shown}"));
            return ExitCode::FAILURE;
        }
    }
    // Re-run the original command with the new binary.
    let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ctmgr"));
    match std::process::Command::new(me)
        .args(std::env::args_os().skip(1))
        .status()
    {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            ui::err(&format!("re-running the command failed: {e}"));
            ExitCode::FAILURE
        }
    }
}

struct Ctx {
    json: bool,
    verbose: bool,
    refresh: Refresh,
    cwd: PathBuf,
}

impl Ctx {
    fn regs(&self) -> Result<Registries> {
        Ok(Registries::new(config::load()?, self.refresh))
    }

    fn print<T: Serialize + ?Sized>(&self, v: &T) -> Result<()> {
        println!("{}", serde_json::to_string_pretty(v)?);
        Ok(())
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let refresh = if cli.offline {
        Refresh::Offline
    } else if cli.refresh {
        Refresh::Force
    } else {
        Refresh::Auto
    };
    let ctx = Ctx {
        json: cli.json,
        verbose: cli.verbose,
        refresh,
        cwd: std::env::current_dir()?,
    };
    let Some(cmd) = cli.cmd else {
        Cli::command().print_help()?;
        println!();
        return Ok(ExitCode::SUCCESS);
    };
    match cmd {
        Cmd::Setup {
            url,
            name,
            namespace,
            yes,
        } => cmd_setup(&ctx, url, name, namespace, yes),
        Cmd::Configure { action } => cmd_configure(&ctx, action),
        Cmd::Registry { action } => cmd_registry(&ctx, action),
        Cmd::Init {
            dir,
            name,
            namespace,
            no_samples,
            push,
        } => cmd_init(&ctx, dir, name, namespace, no_samples, push),
        Cmd::Check { dir } => cmd_check(&ctx, dir),
        Cmd::Search {
            query,
            kind,
            category,
            limit,
        } => cmd_search(&ctx, &query.join(" "), kind, category, limit),
        Cmd::Suggest { task, kind, limit } => cmd_suggest(&ctx, &task.join(" "), kind, limit),
        Cmd::Compare { items } => cmd_compare(&ctx, &items),
        Cmd::List {
            kind,
            registry,
            installed,
        } => cmd_list(&ctx, kind, registry, installed),
        Cmd::Show { item } => cmd_show(&ctx, &item),
        Cmd::Versions { item } => cmd_versions(&ctx, &item),
        Cmd::Install {
            items,
            scope,
            rename,
            discard,
            copy,
            no_subagents,
            reason,
        } => {
            let opts = install::Options {
                rename,
                discard,
                copy,
                no_subagents,
                reason,
            };
            cmd_install(&ctx, &items, scope, opts)
        }
        Cmd::Uninstall {
            items,
            scope,
            kind,
            discard,
        } => cmd_uninstall(&ctx, &items, scope, kind, discard),
        Cmd::Update {
            items,
            scope,
            dry_run,
        } => cmd_update(&ctx, &items, scope, dry_run),
        Cmd::Pin {
            item,
            version,
            scope,
        } => cmd_pin(&ctx, &item, version, scope, true),
        Cmd::Unpin { item, scope } => cmd_pin(&ctx, &item, None, scope, false),
        Cmd::Cleanup { dry_run } => cmd_cleanup(&ctx, dry_run),
        Cmd::Status { scope } => cmd_status(&ctx, scope),
        Cmd::Upload {
            source,
            to,
            namespace,
            kind,
            overwrite,
            message,
            rename,
        } => {
            let req = Request {
                source,
                to,
                namespace,
                kind: kind.as_deref().map(Kind::parse).transpose()?,
                version: None,
                overwrite,
                message,
                derived_from: None,
                rename,
            };
            cmd_upload(&ctx, req)
        }
        Cmd::Fork {
            item,
            new_name,
            to,
            namespace,
            scope,
        } => cmd_fork(&ctx, &item, &new_name, to, namespace, scope),
        Cmd::Merge { item, scope } => cmd_merge(&ctx, &item, scope),
        Cmd::Detach { item, scope } => cmd_detach(&ctx, &item, scope),
        Cmd::Adopt {
            source,
            to,
            namespace,
            kind,
            scope,
        } => cmd_adopt(&ctx, &source, to, namespace, kind, scope),
        Cmd::Ignore { item, kind } => cmd_ignore(&ctx, &item, &kind),
        Cmd::Copy {
            item,
            to,
            namespace,
            with_requires,
        } => cmd_transfer(&ctx, &item, &to, namespace, false, with_requires),
        Cmd::Move {
            item,
            to,
            namespace,
            with_requires,
        } => cmd_transfer(&ctx, &item, &to, namespace, true, with_requires),
        Cmd::New { kind, name, dir } => cmd_new(&ctx, &kind, &name, dir),
        Cmd::Guide { registry } => cmd_guide(&ctx, registry),
        Cmd::Fix => cmd_fix(&ctx),
        Cmd::Space { action } => cmd_space(&ctx, action),
        Cmd::Namespace { action } => cmd_namespace(&ctx, action),
        Cmd::Completions { shell } => {
            completions::print_completions(shell);
            Ok(ExitCode::SUCCESS)
        }
    }
}

// ----- scope -----

/// The project root for project scope: the nearest `ctmgr.toml`, else the git
/// repository's top level.
fn project_root(cwd: &Path) -> Option<PathBuf> {
    if let Some(r) = Project::find(cwd) {
        return Some(r);
    }
    git::run(cwd, &["rev-parse", "--show-toplevel"])
        .ok()
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_dir())
}

/// The scope for installing an item of `kind`.
fn install_scope(ctx: &Ctx, s: ScopeArgs, kind: Kind) -> Result<Scope> {
    if s.global {
        return Ok(Scope::Machine);
    }
    let root = project_root(&ctx.cwd);
    if s.project {
        return root
            .map(Scope::Project)
            .context("not inside a project (no ctmgr.toml and no git repository here)");
    }
    match (kind, root) {
        (Kind::Persona, Some(r)) => Ok(Scope::Project(r)),
        (Kind::Persona, None) => {
            ui::info("not inside a project; installing the persona for the machine");
            Ok(Scope::Machine)
        }
        _ => Ok(Scope::Machine),
    }
}

/// The scopes to look in for an installed item: the one asked for, else the
/// project (if any) and then the machine.
fn lookup_scopes(ctx: &Ctx, s: ScopeArgs) -> Result<Vec<Scope>> {
    if s.global {
        return Ok(vec![Scope::Machine]);
    }
    let root = Project::find(&ctx.cwd);
    if s.project {
        let r = root
            .or_else(|| project_root(&ctx.cwd))
            .context("not inside a project")?;
        return Ok(vec![Scope::Project(r)]);
    }
    let mut v = Vec::new();
    if let Some(r) = root {
        v.push(Scope::Project(r));
    }
    v.push(Scope::Machine);
    Ok(v)
}

/// The scope where `short` is installed.
fn scope_of(ctx: &Ctx, s: ScopeArgs, short: &str) -> Result<Scope> {
    let scopes = lookup_scopes(ctx, s)?;
    for scope in &scopes {
        if !install::load_state(scope)?.find_any(short).is_empty() {
            return Ok(scope.clone());
        }
    }
    let at = if scopes.len() == 1 {
        format!(" at {} scope", scopes[0].label())
    } else {
        String::new()
    };
    bail!("`{short}` is not installed{at}")
}

fn kind_opt(k: &Option<String>) -> Result<Option<Kind>> {
    k.as_deref().map(Kind::parse).transpose()
}

fn short_name(s: &str) -> &str {
    let s = s.split('@').next().unwrap_or(s);
    let s = s.rsplit(':').next().unwrap_or(s);
    s.rsplit('/').next().unwrap_or(s)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

// ----- setup and configuration -----

fn open_new_registry(ctx: &Ctx, name: &str, url: &str) -> Result<String> {
    let mut regs = ctx.regs()?;
    match regs.by_name(name).map(|r| r.id().to_string()) {
        Ok(id) => Ok(id),
        Err(e) => {
            config::remove_registry(name)?;
            Err(e.context(format!("could not open {url}; nothing was added")))
        }
    }
}

fn cmd_setup(
    ctx: &Ctx,
    url: Option<String>,
    name: Option<String>,
    namespace: Option<String>,
    yes: bool,
) -> Result<ExitCode> {
    let cfg = config::load()?;
    let url = match url {
        Some(u) => u,
        None => {
            ui::info("looking for registries...");
            let found: Vec<_> = setup::detect(true)?
                .into_iter()
                .filter(|c| !cfg.registries.iter().any(|r| r.url == c.url))
                .collect();
            if found.is_empty() {
                if !cfg.registries.is_empty() {
                    ui::ok(&format!(
                        "already set up with {}; see `ctmgr registry list`",
                        plural(cfg.registries.len(), "registry", "registries")
                    ));
                    return Ok(ExitCode::SUCCESS);
                }
                bail!(
                    "no registry found. Add one with `ctmgr setup --url <git-url>` or \
                     `ctmgr registry add <name> <url>`, or start one with `ctmgr init`"
                );
            }
            if yes || !interactive(ctx.json) {
                found[0].url.clone()
            } else {
                let labels: Vec<String> = found
                    .iter()
                    .map(|c| format!("{} ({})", c.url, c.source))
                    .collect();
                let i = dialoguer::Select::new()
                    .with_prompt("Which registry?")
                    .items(&labels)
                    .default(0)
                    .interact()?;
                found[i].url.clone()
            }
        }
    };
    let name = name.unwrap_or_else(|| setup::name_for(&url));
    let first = cfg.registries.is_empty();
    config::add_registry(&config::RegistryConfig {
        name: name.clone(),
        url: url.clone(),
        namespace,
        id: None,
    })?;
    let id = open_new_registry(ctx, &name, &url)?;
    if first {
        config::set("default_registry", Some(&name))?;
    }
    #[derive(Serialize)]
    struct Out {
        name: String,
        url: String,
        id: String,
        default: bool,
    }
    if ctx.json {
        ctx.print(&Out {
            name,
            url,
            id,
            default: first,
        })?;
    } else {
        ui::ok(&format!(
            "added registry `{name}` ({url}){}",
            if first { " as the default" } else { "" }
        ));
        ui::info("next: `ctmgr suggest \"<task>\"` or `ctmgr list` to see what is there");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_configure(ctx: &Ctx, action: ConfigureCmd) -> Result<ExitCode> {
    match action {
        ConfigureCmd::Get { key } => {
            let v = config::get(&config::load()?, &key)?;
            if ctx.json {
                ctx.print(&BTreeMap::from([(key, v)]))?;
            } else {
                println!("{v}");
            }
        }
        ConfigureCmd::Set { key, value } => {
            config::set(&key, Some(&value))?;
            if ctx.json {
                ctx.print(&BTreeMap::from([(key, value)]))?;
            } else {
                ui::ok(&format!("{key} = {value}"));
            }
        }
        ConfigureCmd::Unset { key } => {
            config::set(&key, None)?;
            if ctx.json {
                ctx.print(&BTreeMap::from([("unset", key)]))?;
            } else {
                ui::ok(&format!("{key} is back to its default"));
            }
        }
        ConfigureCmd::List => {
            let cfg = config::load()?;
            let mut m = BTreeMap::new();
            for k in config::keys() {
                m.insert(k.to_string(), config::get(&cfg, k)?);
            }
            if ctx.json {
                ctx.print(&m)?;
            } else {
                for (k, v) in m {
                    println!("{k} = {v}");
                }
                println!(
                    "{}",
                    ui::dim(&format!("# {}", paths::tilde(&paths::config_file()?)))
                );
            }
        }
        ConfigureCmd::Keys => {
            if ctx.json {
                let v: Vec<_> = config::SETTINGS
                    .iter()
                    .map(|s| {
                        BTreeMap::from([("key", s.key), ("default", s.default), ("help", s.help)])
                    })
                    .collect();
                ctx.print(&v)?;
            } else {
                for s in config::SETTINGS {
                    println!(
                        "{:16} {} (default: {})",
                        s.key,
                        s.help,
                        if s.default.is_empty() {
                            "none"
                        } else {
                            s.default
                        }
                    );
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_registry(ctx: &Ctx, action: RegistryCmd) -> Result<ExitCode> {
    match action {
        RegistryCmd::Add {
            name,
            url,
            namespace,
            default,
        } => {
            names::validate("registry name", &name)?;
            let first = config::load()?.registries.is_empty();
            config::add_registry(&config::RegistryConfig {
                name: name.clone(),
                url: url.clone(),
                namespace,
                id: None,
            })?;
            let id = open_new_registry(ctx, &name, &url)?;
            if default || first {
                config::set("default_registry", Some(&name))?;
            }
            if ctx.json {
                ctx.print(&BTreeMap::from([("name", name), ("url", url), ("id", id)]))?;
            } else {
                ui::ok(&format!(
                    "added registry `{name}`{}",
                    if default || first {
                        " as the default"
                    } else {
                        ""
                    }
                ));
            }
        }
        RegistryCmd::Remove { name } => {
            config::remove_registry(&name)?;
            if config::load()?.default_registry.as_deref() == Some(name.as_str()) {
                config::set("default_registry", None)?;
            }
            if ctx.json {
                ctx.print(&BTreeMap::from([("removed", name)]))?;
            } else {
                ui::ok(&format!(
                    "removed registry `{name}` (installed items stay; `status` marks them)"
                ));
            }
        }
        RegistryCmd::List => {
            let cfg = config::load()?;
            #[derive(Serialize)]
            struct Row {
                name: String,
                url: String,
                id: Option<String>,
                namespace: Option<String>,
                default: bool,
                checkout: String,
            }
            let dir = paths::registries_dir()?;
            let rows: Vec<Row> = cfg
                .registries
                .iter()
                .map(|r| Row {
                    name: r.name.clone(),
                    url: r.url.clone(),
                    id: r.id.clone(),
                    namespace: r.namespace.clone(),
                    default: cfg.default_registry.as_deref() == Some(r.name.as_str()),
                    checkout: paths::tilde(&dir.join(&r.name)),
                })
                .collect();
            if ctx.json {
                ctx.print(&rows)?;
            } else if rows.is_empty() {
                ui::info("no registries; run `ctmgr setup`");
            } else {
                for r in rows {
                    let mark = if r.default {
                        ui::green("*")
                    } else {
                        " ".into()
                    };
                    let extra = if ctx.verbose {
                        format!("  {}", ui::dim(&r.checkout))
                    } else {
                        String::new()
                    };
                    println!("{mark} {:16} {}{extra}", r.name, r.url);
                }
            }
        }
        RegistryCmd::Default { name } => {
            config::set("default_registry", Some(&name))?;
            if ctx.json {
                ctx.print(&BTreeMap::from([("default", name)]))?;
            } else {
                ui::ok(&format!("new items go to `{name}` unless told otherwise"));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_init(
    ctx: &Ctx,
    dir: Option<PathBuf>,
    name: Option<String>,
    namespace: Option<String>,
    no_samples: bool,
    push: bool,
) -> Result<ExitCode> {
    let dir = dir
        .map(|d| ctx.cwd.join(d))
        .unwrap_or_else(|| ctx.cwd.clone());
    std::fs::create_dir_all(&dir)?;
    let r = init::init(
        &dir,
        name.as_deref(),
        namespace.as_deref(),
        !no_samples,
        push,
    )?;
    if ctx.json {
        ctx.print(&r)?;
    } else {
        ui::ok(&format!(
            "{} is a registry (id {}), your namespace is `{}`",
            r.dir, r.id, r.namespace
        ));
        for t in &r.items {
            println!("  {t}");
        }
        if r.pushed {
            ui::info("next: `ctmgr registry add <name> <url>` on each machine");
        } else {
            ui::info("push it (`git push -u origin HEAD --tags`), then `ctmgr registry add <name> <url>`");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_check(ctx: &Ctx, dir: Option<PathBuf>) -> Result<ExitCode> {
    let dir = dir
        .map(|d| ctx.cwd.join(d))
        .unwrap_or_else(|| ctx.cwd.clone());
    let findings = check::check(&dir)?;
    let errors = findings.iter().filter(|f| f.level == "error").count();
    if ctx.json {
        ctx.print(&findings)?;
    } else {
        for f in &findings {
            let lvl = if f.level == "error" {
                ui::red("error")
            } else {
                ui::yellow("warning")
            };
            println!("{lvl} {}: {}", f.item, f.message);
        }
        if errors == 0 {
            ui::ok(&format!(
                "registry is valid ({})",
                plural(findings.len(), "warning", "warnings")
            ));
        } else {
            ui::alert(&plural(errors, "error", "errors"));
        }
    }
    Ok(if errors > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

// ----- finding things -----

/// Full name -> where it is installed ("project 3", "machine 4").
fn installed_map(cwd: &Path) -> BTreeMap<String, Vec<String>> {
    let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut scopes = vec![Scope::Machine];
    if let Some(r) = Project::find(cwd) {
        scopes.insert(0, Scope::Project(r));
    }
    for s in scopes {
        if let Ok(st) = install::load_state(&s) {
            for it in st.items {
                m.entry(it.name.clone())
                    .or_default()
                    .push(format!("{} {}", s.label(), it.version));
            }
        }
    }
    m
}

fn print_hits(hits: &[&search::Hit], inst: &BTreeMap<String, Vec<String>>, verbose: bool) {
    for h in hits {
        let ver = h.latest.as_deref().unwrap_or("unpublished");
        let where_ = inst
            .get(&h.name)
            .map(|v| format!(" [installed: {}]", v.join(", ")))
            .unwrap_or_default();
        println!(
            "{} {}{}",
            ui::bold(&format!("{}:{}", h.registry, h.name)),
            ui::dim(&format!("{} {ver}", h.kind)),
            ui::green(&where_)
        );
        println!("    {}", h.description);
        if let Some(u) = &h.use_when {
            println!("    use when: {u}");
        }
        if let Some(n) = &h.not_for {
            println!("    not for: {n}");
        }
        if verbose && !h.matched.is_empty() {
            println!(
                "    {}",
                ui::dim(&format!(
                    "matched: {} (score {})",
                    h.matched.join(", "),
                    h.score
                ))
            );
        }
    }
}

fn cmd_search(
    ctx: &Ctx,
    q: &str,
    kind: Option<String>,
    category: Option<String>,
    limit: usize,
) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let mut hits = search::rank(&mut regs, q, kind_opt(&kind)?, category.as_deref())?;
    hits.truncate(limit);
    if ctx.json {
        ctx.print(&hits)?;
    } else if hits.is_empty() {
        ui::info(&format!("nothing matches `{q}`"));
    } else {
        let refs: Vec<&search::Hit> = hits.iter().collect();
        print_hits(&refs, &installed_map(&ctx.cwd), ctx.verbose);
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_suggest(ctx: &Ctx, task: &str, kind: Option<String>, limit: usize) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let kind = kind_opt(&kind)?;
    let hits = search::rank(&mut regs, task, kind, None)?;
    let inst = installed_map(&ctx.cwd);
    #[derive(Serialize)]
    struct Suggestion<'a> {
        #[serde(flatten)]
        hit: &'a search::Hit,
        installed: Vec<String>,
    }
    let mut groups: BTreeMap<&str, Vec<Suggestion>> = BTreeMap::new();
    for k in Kind::ALL {
        if kind.is_some_and(|x| x != k) {
            continue;
        }
        let v: Vec<_> = hits
            .iter()
            .filter(|h| h.kind == k)
            .take(limit)
            .map(|h| Suggestion {
                hit: h,
                installed: inst.get(&h.name).cloned().unwrap_or_default(),
            })
            .collect();
        groups.insert(k.dir(), v);
    }
    if ctx.json {
        ctx.print(&groups)?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut any = false;
    for (g, v) in &groups {
        if v.is_empty() {
            continue;
        }
        any = true;
        println!("{}", ui::cyan(g));
        let hs: Vec<&search::Hit> = v.iter().map(|s| s.hit).collect();
        print_hits(&hs, &inst, ctx.verbose);
    }
    if !any {
        ui::info("nothing fits; it may be worth writing a new skill (`ctmgr new skill <name>`)");
    }
    Ok(ExitCode::SUCCESS)
}

#[derive(Serialize)]
struct Described {
    registry: String,
    name: String,
    kind: Kind,
    #[serde(flatten)]
    meta: MetaFields,
    versions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    space: Option<item::SpaceManifest>,
    /// A space template's variables, including those of the templates it extends.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    variables: Vec<item::Variable>,
}

/// A manifest's fields without its short name (`Described.name` is the full name).
#[derive(Serialize)]
struct MetaFields {
    description: String,
    version: Option<String>,
    category: String,
    use_when: Option<String>,
    not_for: Option<String>,
    language: Option<String>,
    derived_from: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    requires: Vec<String>,
}

impl From<item::Meta> for MetaFields {
    fn from(m: item::Meta) -> Self {
        MetaFields {
            category: m.category().to_string(),
            description: m.description,
            version: m.version,
            use_when: m.use_when,
            not_for: m.not_for,
            language: m.language,
            derived_from: m.derived_from,
            requires: m.requires,
        }
    }
}

fn describe(regs: &mut Registries, s: &str, body: bool) -> Result<Described> {
    let r = Reference::parse(s)?;
    let (i, it) = regs.resolve(&r)?;
    let reg = regs.get(i)?;
    let all = reg.versions(&it.full());
    let versions: Vec<String> = all.iter().map(|v| v.to_string()).collect();
    // Read the published version the reference picks, else the working tree.
    let picked = if r.has_selector {
        r.selector.pick(&all).cloned()
    } else {
        reg.latest(&it.full())
    };
    let tmp = std::env::temp_dir().join(format!(
        "ctmgr-show-{}-{}",
        std::process::id(),
        ctmgr_core::fsx::stamp()
    ));
    let dir = match &picked {
        Some(v) => {
            let d = tmp.join(&it.name);
            reg.extract(&it, v, &d)?;
            d
        }
        None => it.dir.clone(),
    };
    let meta = item::read_meta(it.kind, &dir)?;
    let b = if body && it.kind != Kind::Space {
        Some(item::read_body(it.kind, &dir)?)
    } else {
        None
    };
    let space = if it.kind == Kind::Space {
        item::read_space(&dir).ok()
    } else {
        None
    };
    let _ = std::fs::remove_dir_all(&tmp);
    let reg_name = reg.name.clone();
    let variables = match (&space, &picked) {
        (Some(_), Some(v)) => {
            let r = Reference::parse(&format!("{reg_name}:{}", it.full()))?;
            space::resolve(regs, &r, Some(v))?.variables()
        }
        (Some(sp), None) => sp.variables.clone(),
        _ => Vec::new(),
    };
    Ok(Described {
        registry: reg_name,
        name: it.full(),
        kind: it.kind,
        meta: meta.into(),
        versions,
        body: b,
        space,
        variables,
    })
}

fn cmd_show(ctx: &Ctx, s: &str) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let d = describe(&mut regs, s, true)?;
    if ctx.json {
        ctx.print(&d)?;
        return Ok(ExitCode::SUCCESS);
    }
    println!(
        "{} {}",
        ui::bold(&format!("{}:{}", d.registry, d.name)),
        ui::dim(&d.kind.to_string())
    );
    println!("{}", d.meta.description);
    println!(
        "versions: {}",
        if d.versions.is_empty() {
            "none published".into()
        } else {
            d.versions.join(", ")
        }
    );
    println!("category: {}", d.meta.category);
    for (k, v) in [
        ("use when", &d.meta.use_when),
        ("not for", &d.meta.not_for),
        ("language", &d.meta.language),
        ("derived from", &d.meta.derived_from),
    ] {
        if let Some(v) = v {
            println!("{k}: {v}");
        }
    }
    if !d.meta.requires.is_empty() {
        println!("requires: {}", d.meta.requires.join(", "));
    }
    if let Some(sp) = &d.space {
        if let Some(e) = &sp.extends {
            println!("extends: {e}");
        }
        let _ = sp;
        for v in &d.variables {
            let prompt = v
                .prompt
                .as_deref()
                .map(|p| format!(" ({p})"))
                .unwrap_or_default();
            let default = match &v.default {
                Some(d) if d.is_empty() => " [default: empty]".to_string(),
                Some(d) => format!(" [default: {d}]"),
                None if v.name == "project" => " [default: the new folder's name]".to_string(),
                None => " [required]".to_string(),
            };
            let list = if v.list {
                " [comma-separated list]"
            } else {
                ""
            };
            println!("variable: {}{prompt}{default}{list}", v.name);
        }
    }
    if let Some(b) = &d.body {
        println!("\n{}", b.trim());
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_compare(ctx: &Ctx, items: &[String]) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let ds: Vec<Described> = items
        .iter()
        .map(|s| describe(&mut regs, s, false))
        .collect::<Result<_>>()?;
    if ctx.json {
        ctx.print(&ds)?;
        return Ok(ExitCode::SUCCESS);
    }
    for d in &ds {
        let latest = d
            .versions
            .last()
            .map(String::as_str)
            .unwrap_or("unpublished");
        println!(
            "{} {}",
            ui::bold(&format!("{}:{}", d.registry, d.name)),
            ui::dim(&format!("{} {latest}", d.kind))
        );
        println!("    {}", d.meta.description);
        println!(
            "    use when: {}",
            d.meta.use_when.as_deref().unwrap_or("(not stated)")
        );
        println!(
            "    not for:  {}",
            d.meta.not_for.as_deref().unwrap_or("(not stated)")
        );
        println!("    category: {}", d.meta.category);
    }
    let missing: Vec<_> = ds
        .iter()
        .filter(|d| d.meta.use_when.is_none() || d.meta.not_for.is_none())
        .map(|d| d.name.as_str())
        .collect();
    if !missing.is_empty() {
        ui::info(&format!(
            "tip: use_when and not_for on {} would make the choice clearer",
            missing.join(", ")
        ));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_list(
    ctx: &Ctx,
    kind: Option<String>,
    registry: Option<String>,
    installed: bool,
) -> Result<ExitCode> {
    let kind = kind_opt(&kind)?;
    if installed {
        #[derive(Serialize)]
        struct Row {
            scope: &'static str,
            registry: String,
            kind: Kind,
            name: String,
            version: String,
            pinned: bool,
            path: String,
        }
        let cfg = config::load()?;
        let reg_name = |id: &str| {
            cfg.registries
                .iter()
                .find(|r| r.id.as_deref() == Some(id))
                .map(|r| r.name.clone())
                .unwrap_or_else(|| id.to_string())
        };
        let mut rows = Vec::new();
        for scope in lookup_scopes(ctx, ScopeArgs::default())? {
            for it in install::load_state(&scope)?.items {
                if kind.is_some_and(|k| k != it.kind) {
                    continue;
                }
                rows.push(Row {
                    scope: scope.label(),
                    registry: reg_name(&it.registry),
                    kind: it.kind,
                    name: it.name,
                    version: it.version,
                    pinned: it.pinned,
                    path: it.path,
                });
            }
        }
        if ctx.json {
            ctx.print(&rows)?;
        } else if rows.is_empty() {
            ui::info("nothing installed");
        } else {
            for r in rows {
                println!(
                    "{:8} {:8} {:32} {}{}",
                    r.scope,
                    r.kind.to_string(),
                    format!("{}:{}", r.registry, r.name),
                    r.version,
                    if r.pinned { " (pinned)" } else { "" }
                );
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    let mut regs = ctx.regs()?;
    let mut hits = search::rank(&mut regs, "", kind, None)?;
    if let Some(r) = &registry {
        hits.retain(|h| &h.registry == r);
    }
    hits.sort_by(|a, b| (a.kind, &a.registry, &a.name).cmp(&(b.kind, &b.registry, &b.name)));
    if ctx.json {
        ctx.print(&hits)?;
    } else {
        let mut last = None;
        for h in &hits {
            if last != Some(h.kind) {
                println!("{}", ui::cyan(h.kind.dir()));
                last = Some(h.kind);
            }
            println!(
                "  {:40} {:9} {}",
                format!("{}:{}", h.registry, h.name),
                h.latest.as_deref().unwrap_or("-"),
                truncate(&h.description, 70)
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!(
            "{}...",
            s.chars().take(n.saturating_sub(3)).collect::<String>()
        )
    }
}

fn cmd_versions(ctx: &Ctx, s: &str) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let r = Reference::parse(s)?;
    let (i, it) = regs.resolve(&r)?;
    let reg = regs.get(i)?;
    #[derive(Serialize)]
    struct V {
        version: String,
        date: String,
        message: String,
    }
    let vs: Vec<V> = reg
        .versions(&it.full())
        .iter()
        .rev()
        .map(|v| {
            let (message, date) = reg.tag_info(&it.full(), v);
            V {
                version: v.to_string(),
                date: date.trim().into(),
                message: message.trim().into(),
            }
        })
        .collect();
    if ctx.json {
        ctx.print(&vs)?;
    } else if vs.is_empty() {
        ui::info(&format!(
            "{}:{} has no published version",
            reg.name,
            it.full()
        ));
    } else {
        for v in vs {
            println!("{:10} {}  {}", v.version, v.date, v.message);
        }
    }
    Ok(ExitCode::SUCCESS)
}

// ----- installing -----

fn print_outcomes(ctx: &Ctx, out: &[install::Outcome]) -> Result<()> {
    if ctx.json {
        return ctx.print(out);
    }
    for o in out {
        let prev = o
            .previous
            .as_deref()
            .filter(|p| *p != o.version)
            .map(|p| format!(" (was {p})"))
            .unwrap_or_default();
        ui::ok(&format!(
            "{} {} {}:{}@{} at {} scope{prev}",
            o.action, o.kind, o.registry, o.name, o.version, o.scope
        ));
        if ctx.verbose {
            println!("    {}", o.path);
            for l in o.links.iter().chain(&o.rendered) {
                println!("    {}", ui::dim(l));
            }
        }
        if let Some(n) = &o.note {
            ui::info(&format!("  {n}"));
        }
        for r in &o.requirements {
            let prev = r
                .previous
                .as_deref()
                .filter(|p| *p != r.version)
                .map(|p| format!(" (was {p})"))
                .unwrap_or_default();
            let by = r
                .note
                .as_deref()
                .map(|n| format!(", {n}"))
                .unwrap_or_default();
            ui::ok(&format!(
                "  {} {} {}:{}@{}{prev}{by}",
                r.action, r.kind, r.registry, r.name, r.version
            ));
        }
        for r in &o.removed {
            ui::ok(&format!("  removed {r}, which nothing requires any more"));
        }
    }
    Ok(())
}

fn cmd_install(
    ctx: &Ctx,
    items: &[String],
    s: ScopeArgs,
    opts: install::Options,
) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    if items.is_empty() {
        if s.global {
            bail!(
                "`install` without items restores a project; name items to install for the machine"
            );
        }
        let root = Project::find(&ctx.cwd).context(
            "nothing to install: name an item, or run this in a project with a ctmgr.lock",
        )?;
        if ensure_project_registries(ctx, &root)? {
            regs = ctx.regs()?;
        }
        let out = install::restore(&mut regs, &root)?;
        if out.is_empty() && !ctx.json {
            ui::ok("the project already has everything its lock lists");
        }
        print_outcomes(ctx, &out)?;
        return Ok(ExitCode::SUCCESS);
    }
    if opts.rename.is_some() && items.len() > 1 {
        bail!("--as takes one item");
    }
    let mut out = Vec::new();
    for it in items {
        let r = Reference::parse(it)?;
        let (_, found) = regs.resolve(&r)?;
        if !found.kind.installable() {
            bail!("`{}` is a space template; use `ctmgr space new {} <dir>` to create a space from it", found.full(), found.full());
        }
        let scope = install_scope(ctx, s, found.kind)?;
        out.push(install::install(&mut regs, &r, &scope, &opts)?);
    }
    print_outcomes(ctx, &out)?;
    Ok(ExitCode::SUCCESS)
}

/// A project names the registries it uses (`[registries]` in ctmgr.toml). Offer
/// to add the ones this machine lacks, so a colleague's first `ctmgr install`
/// in a fresh clone works. Returns whether any were added.
fn ensure_project_registries(ctx: &Ctx, root: &Path) -> Result<bool> {
    let p = Project::open(root)?;
    let mut added = false;
    for (id, url) in &p.file.registries {
        let cfg = config::load()?;
        if cfg
            .registries
            .iter()
            .any(|r| r.id.as_deref() == Some(id.as_str()) || &r.url == url)
        {
            continue;
        }
        let mut name = setup::name_for(url);
        while cfg.registries.iter().any(|r| r.name == name) {
            name.push_str("-2");
        }
        let cmd = format!("ctmgr registry add {name} {url}");
        if !interactive(ctx.json) {
            bail!("this project uses the registry at {url}, which is not configured here; add it with `{cmd}`");
        }
        let yes = dialoguer::Confirm::new()
            .with_prompt(format!(
                "This project uses the registry at {url}. Add it here as `{name}`?"
            ))
            .default(true)
            .interact()?;
        if !yes {
            bail!("the project's items come from {url}; add it with `{cmd}` to install them");
        }
        config::add_registry(&config::RegistryConfig {
            name: name.clone(),
            url: url.clone(),
            namespace: None,
            id: None,
        })?;
        open_new_registry(ctx, &name, url)?;
        if cfg.registries.is_empty() {
            config::set("default_registry", Some(&name))?;
        }
        ui::ok(&format!("added registry `{name}`"));
        added = true;
    }
    Ok(added)
}

fn cmd_uninstall(
    ctx: &Ctx,
    items: &[String],
    s: ScopeArgs,
    kind: Option<String>,
    discard: bool,
) -> Result<ExitCode> {
    let kind = kind_opt(&kind)?;
    let mut removed = Vec::new();
    for it in items {
        let short = short_name(it);
        let scope = scope_of(ctx, s, short)?;
        let r = install::uninstall(&scope, short, kind, discard)?;
        if !ctx.json {
            ui::ok(&format!(
                "removed {} {} from {} scope",
                r.kind,
                r.name,
                scope.label()
            ));
        }
        removed.push(r);
        let done = ctmgr_core::deps::settle(&scope)?;
        for k in &done.kept {
            ui::info(&format!(
                "{} is no longer required but has local edits; it stays as your own",
                k.name
            ));
        }
        for o in done.removed {
            if !ctx.json {
                ui::ok(&format!(
                    "removed {} {}, which nothing requires any more",
                    o.kind, o.name
                ));
            }
            removed.push(o);
        }
    }
    if ctx.json {
        ctx.print(&removed)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_update(ctx: &Ctx, items: &[String], s: ScopeArgs, dry: bool) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let only: Vec<String> = items.iter().map(|i| short_name(i).to_string()).collect();
    #[derive(Serialize)]
    struct Row {
        scope: &'static str,
        #[serde(flatten)]
        item: install::UpdateItem,
    }
    let mut rows = Vec::new();
    for scope in lookup_scopes(ctx, s)? {
        for it in install::update(&mut regs, &scope, &only, dry)? {
            rows.push(Row {
                scope: scope.label(),
                item: it,
            });
        }
    }
    if ctx.json {
        ctx.print(&rows)?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut quiet = true;
    for r in &rows {
        let i = &r.item;
        let to =
            i.to.as_deref()
                .map(|t| format!(" -> {t}"))
                .unwrap_or_default();
        let note = i
            .note
            .as_deref()
            .map(|n| format!(": {n}"))
            .unwrap_or_default();
        match i.status {
            "current" => {
                if ctx.verbose {
                    println!("  {} {} {} is current", r.scope, i.kind, i.name);
                }
            }
            "updated" | "restored" | "switched" | "installed" | "removed" => {
                quiet = false;
                ui::ok(&format!(
                    "{} {} {} {}{to}{note}",
                    i.status, r.scope, i.name, i.from
                ));
            }
            "pinned" => println!("  {} {} {} pinned{to}{note}", r.scope, i.name, i.from),
            "available" => {
                quiet = false;
                println!("  {} {} {}{to} available", r.scope, i.name, i.from);
            }
            _ => {
                quiet = false;
                ui::alert(&format!(
                    "{} {} {}{to} {}{note}",
                    r.scope, i.name, i.from, i.status
                ));
            }
        }
    }
    if quiet {
        ui::ok("everything is current");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_pin(
    ctx: &Ctx,
    item: &str,
    version: Option<String>,
    s: ScopeArgs,
    on: bool,
) -> Result<ExitCode> {
    let short = short_name(item);
    let scope = scope_of(ctx, s, short)?;
    if let Some(v) = version {
        let mut regs = ctx.regs()?;
        let st = install::load_state(&scope)?;
        let it = st
            .find_any(short)
            .into_iter()
            .next()
            .cloned()
            .context("not installed")?;
        let reg_name = regs
            .by_id(&it.registry)?
            .map(|r| r.name.clone())
            .context("its registry is not configured here")?;
        let exact = names::parse_version(&v)?;
        let r = Reference::parse(&format!("{reg_name}:{}@{exact}", it.name))?;
        let out = install::install(
            &mut regs,
            &r,
            &scope,
            &install::Options {
                reason: it.reason.clone(),
                ..Default::default()
            },
        )?;
        print_outcomes(ctx, &[out])?;
        return Ok(ExitCode::SUCCESS);
    }
    let it = install::pin(&scope, short, on)?;
    if ctx.json {
        ctx.print(&it)?;
    } else if on {
        ui::ok(&format!("pinned {} at {}", it.name, it.version));
    } else {
        let follows = if it.selector.is_empty() {
            "the latest version".into()
        } else {
            format!("@{}", it.selector)
        };
        ui::ok(&format!("{} follows {follows} again", it.name));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_cleanup(ctx: &Ctx, dry_run: bool) -> Result<ExitCode> {
    let removed = install::cleanup(dry_run)?;
    if ctx.json {
        ctx.print(&removed)?;
    } else if removed.is_empty() {
        ui::ok("nothing to clean up");
    } else {
        let verb = if dry_run { "would remove" } else { "removed" };
        for r in &removed {
            println!("  {verb} {r}");
        }
        ui::ok(&format!(
            "{verb} {}",
            plural(removed.len(), "unused version", "unused versions")
        ));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_status(ctx: &Ctx, s: ScopeArgs) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let st = status::status(&mut regs, &ctx.cwd, !s.project, !s.global)?;
    let bad = st.has_problems();
    let code = if bad {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    };
    if ctx.json {
        ctx.print(&st)?;
        return Ok(code);
    }
    if let Some(p) = &st.project {
        println!("{} {}", ui::cyan("project"), p);
    }
    for i in &st.items {
        let latest = match (&i.latest, i.state) {
            (Some(l), "outdated" | "edited-outdated" | "pinned") => format!(" ({l} available)"),
            _ => String::new(),
        };
        let state = match i.state {
            "current" => ui::green("current"),
            "pinned" => ui::dim("pinned"),
            other => ui::yellow(other),
        };
        let reason = match (i.reason.as_deref(), i.required_by.is_empty()) {
            (_, false) => ui::dim(&format!(" [required by {}]", i.required_by.join(", "))),
            (Some(r), true) => ui::dim(&format!(" [{r}]")),
            (None, true) => String::new(),
        };
        println!(
            "  {:8} {:8} {:36} {:8} {state}{latest}{reason}",
            i.scope,
            i.kind.to_string(),
            format!("{}:{}", i.registry, i.name),
            i.version
        );
        for f in &i.stale_subagents {
            println!(
                "           {}",
                ui::yellow(&format!("{f} is older than the persona"))
            );
        }
    }
    for f in &st.foreign {
        println!(
            "  {:8} {:8} {:36} {:8} {}",
            f.scope,
            f.kind.to_string(),
            f.name,
            "",
            ui::yellow("not from a registry")
        );
    }
    if st.items.iter().any(|i| i.state.starts_with("edited")) {
        ui::info("edited: `ctmgr upload <name>` shares it, `fork` publishes it separately, `merge` takes a newer version, `detach` keeps it locally");
    }
    if st.items.iter().any(|i| !i.stale_subagents.is_empty()) {
        ui::info("subagent files are generated from the persona: `ctmgr fix` renders them again");
    }
    if !st.foreign.is_empty() {
        ui::info("untracked: `ctmgr adopt <name>` publishes and tracks it, `ctmgr ignore <name>` stops listing it");
    }
    match &st.agents_md {
        Some(agentsmd::Fix::Renamed | agentsmd::Fix::Linked) => {
            ui::alert("CLAUDE.md should be a link to AGENTS.md; run `ctmgr fix`")
        }
        Some(agentsmd::Fix::NeedsMerge(_)) => {
            ui::alert("AGENTS.md and CLAUDE.md differ; run `ctmgr fix` for a merge brief")
        }
        _ => {}
    }
    if let Some(sp) = &st.space {
        let latest = sp
            .latest
            .as_deref()
            .filter(|l| *l != sp.version)
            .map(|l| format!(" ({l} available)"))
            .unwrap_or_default();
        println!(
            "{} {}@{}{latest}",
            ui::cyan("space"),
            sp.template,
            sp.version
        );
        if !latest.is_empty() && sp.pending.is_none() {
            ui::info("a newer template version: commit your work, then `ctmgr space upgrade`");
        }
        if let Some(p) = &sp.pending {
            ui::alert(&format!("upgrade to {p} pending: follow the brief in .ctmgr/upgrade/, then `ctmgr space upgrade --done`"));
        }
        for m in &sp.edited_managed {
            ui::alert(&format!("managed file edited: {m}"));
        }
    }
    if st.items.is_empty() && st.foreign.is_empty() && st.space.is_none() {
        ui::info("nothing installed");
    } else if !bad {
        ui::ok("everything is current");
    }
    Ok(code)
}

// ----- publishing -----

fn print_report(ctx: &Ctx, r: &upload::Report) -> Result<()> {
    if ctx.json {
        return ctx.print(r);
    }
    let prev = r
        .previous
        .as_deref()
        .map(|p| format!(" (was {p})"))
        .unwrap_or_default();
    ui::ok(&format!(
        "{} {} {}:{}@{}{prev}",
        r.action, r.kind, r.registry, r.name, r.version
    ));
    Ok(())
}

fn cmd_upload(ctx: &Ctx, req: Request) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let r = upload::upload(&mut regs, &req, &ctx.cwd)?;
    print_report(ctx, &r)?;
    Ok(ExitCode::SUCCESS)
}

fn cmd_fork(
    ctx: &Ctx,
    item: &str,
    new_name: &str,
    to: Option<String>,
    namespace: Option<String>,
    s: ScopeArgs,
) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let short = short_name(item);
    let scope = scope_of(ctx, s, short)?;
    let r = edits::fork(
        &mut regs,
        &scope,
        short,
        new_name,
        to.as_deref(),
        namespace,
        &ctx.cwd,
    )?;
    print_report(ctx, &r)?;
    if !ctx.json {
        ui::info(&format!(
            "{short} was replaced by {} at {} scope",
            r.name,
            scope.label()
        ));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_merge(ctx: &Ctx, item: &str, s: ScopeArgs) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let short = short_name(item);
    let scope = scope_of(ctx, s, short)?;
    let m = edits::merge(&mut regs, &scope, short)?;
    if ctx.json {
        ctx.print(&m)?;
    } else if m.conflicts.is_empty() {
        ui::ok(&format!(
            "merged {} {} onto {}; your edits are kept. `ctmgr upload {short}` shares the result",
            m.name, m.base, m.onto
        ));
    } else {
        ui::alert(&format!(
            "merged {} onto {} with conflicts in: {}",
            m.name,
            m.onto,
            m.conflicts.join(", ")
        ));
        ui::info("resolve the <<<<<<< markers, then `ctmgr upload` or keep it as a local edit");
    }
    Ok(if m.conflicts.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn cmd_detach(ctx: &Ctx, item: &str, s: ScopeArgs) -> Result<ExitCode> {
    let short = short_name(item);
    let scope = scope_of(ctx, s, short)?;
    let it = edits::detach(&scope, short)?;
    if ctx.json {
        ctx.print(&it)?;
    } else {
        ui::ok(&format!(
            "{} is now your own at {} scope; ctmgr no longer tracks it",
            it.name,
            scope.label()
        ));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_adopt(
    ctx: &Ctx,
    source: &str,
    to: Option<String>,
    namespace: Option<String>,
    kind: Option<String>,
    s: ScopeArgs,
) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let kind = kind_opt(&kind)?;
    let scope = if s.global {
        Scope::Machine
    } else if s.project {
        Scope::Project(project_root(&ctx.cwd).context("not inside a project")?)
    } else {
        // Where it was found: a path inside a project, or a name in a project's agent folder.
        let p = ctx.cwd.join(source);
        match Project::find(&ctx.cwd).or_else(|| project_root(&ctx.cwd)) {
            Some(root)
                if p.is_dir()
                    && std::fs::canonicalize(&p)
                        .map(|c| c.starts_with(&root))
                        .unwrap_or(false) =>
            {
                Scope::Project(root)
            }
            Some(root)
                if !p.is_dir()
                    && install::foreign(
                        &Scope::Project(root.clone()),
                        &regs.cfg.agents,
                        &regs.cfg.ignore,
                    )?
                    .iter()
                    .any(|(_, n, _)| n == source) =>
            {
                Scope::Project(root)
            }
            _ => Scope::Machine,
        }
    };
    let r = edits::adopt(
        &mut regs,
        &scope,
        source,
        to.as_deref(),
        namespace,
        kind,
        &ctx.cwd,
    )?;
    print_report(ctx, &r)?;
    if !ctx.json {
        ui::info(&format!(
            "now installed from the registry at {} scope",
            scope.label()
        ));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_ignore(ctx: &Ctx, item: &str, kind: &str) -> Result<ExitCode> {
    let k = Kind::parse(kind)?;
    if !k.installable() {
        bail!("only skills and personas can be ignored");
    }
    config::ignore(k.dir(), item)?;
    if ctx.json {
        ctx.print(&BTreeMap::from([("ignored", item)]))?;
    } else {
        ui::ok(&format!("`status` no longer lists the local {k} {item}"));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_transfer(
    ctx: &Ctx,
    item: &str,
    to: &str,
    namespace: Option<String>,
    moving: bool,
    with_requires: bool,
) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let r = Reference::parse(item)?;
    let mut reps = upload::transfer(&mut regs, &r, to, namespace, moving, with_requires)?;
    let rep = reps.pop().context("nothing was copied")?;
    if ctx.json {
        #[derive(Serialize)]
        struct Transferred {
            #[serde(flatten)]
            item: upload::Report,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            requirements: Vec<upload::Report>,
        }
        ctx.print(&Transferred {
            item: rep,
            requirements: reps,
        })?;
        return Ok(ExitCode::SUCCESS);
    }
    for d in &reps {
        print_report(ctx, d)?;
    }
    print_report(ctx, &rep)?;
    if moving && !ctx.json {
        ui::info("the original is marked as moved; others are offered the switch on their next `ctmgr update`");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_new(ctx: &Ctx, kind: &str, name: &str, dir: Option<PathBuf>) -> Result<ExitCode> {
    let k = Kind::parse(kind)?;
    names::validate("name", name)?;
    let base = dir
        .map(|d| ctx.cwd.join(d))
        .unwrap_or_else(|| ctx.cwd.clone());
    let d = base.join(name);
    if d.exists() {
        bail!("{} already exists", d.display());
    }
    std::fs::create_dir_all(&d)?;
    match k {
        Kind::Skill => std::fs::write(
            d.join("SKILL.md"),
            format!(
                "---\nname: {name}\ndescription: What this skill does and when to use it. Name the triggers.\nmetadata:\n  \
                 use_when: One line, when to pick this skill.\n  not_for: One line, when not to, and what to use instead.\n---\n\n\
                 # {name}\n\nSteps, rules and examples. Keep this file short; put long reference material in other files and point to them.\n"
            ),
        )?,
        Kind::Persona => std::fs::write(
            d.join("PERSONA.md"),
            format!(
                "---\nname: {name}\ndescription: Who this is, and the point of view they review from.\nmetadata:\n  \
                 use_when: One line, when to ask this persona.\n  not_for: One line, when to ask someone else.\n  language: en\n---\n\n\
                 # {name}\n\nWho you are.\n\n## What you care about\n\n- \n\n## How you give feedback\n\n- \n"
            ),
        )?,
        Kind::Space => {
            std::fs::write(
                d.join("SPACE.toml"),
                format!(
                    "name = \"{name}\"\ndescription = \"What spaces made from this template are for\"\ncategory = \"space\"\n\
                     # extends = \"team/basic-space@1\"\nrequires = []\nmanaged = []\n\n[[variables]]\nname = \"project\"\nprompt = \"Project name\"\n"
                ),
            )?;
            std::fs::create_dir_all(d.join("files"))?;
            std::fs::create_dir_all(d.join("migrations"))?;
            std::fs::write(d.join("files").join("AGENTS.md"), "# {{project}}\n\nWhat this space is for.\n")?;
        }
    }
    if ctx.json {
        ctx.print(&BTreeMap::from([
            ("path", d.display().to_string()),
            ("kind", k.to_string()),
        ]))?;
    } else {
        ui::ok(&format!("created {} {}", k, paths::tilde(&d)));
        ui::info(&format!(
            "fill it in (see `ctmgr guide`), then `ctmgr upload {}`",
            paths::tilde(&d)
        ));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_guide(ctx: &Ctx, registry: Option<String>) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let rule = Project::find(&ctx.cwd)
        .and_then(|r| Project::open(&r).ok())
        .and_then(|p| p.upload_rule().map(String::from));
    let i = regs.target(registry.as_deref(), rule.as_deref())?;
    let reg = regs.get(i)?;
    let text = std::fs::read_to_string(reg.dir.join("GUIDE.md"))
        .unwrap_or_else(|_| format!("Registry `{}` has no GUIDE.md.\n", reg.name));
    if ctx.json {
        ctx.print(&BTreeMap::from([
            ("registry", reg.name.clone()),
            ("guide", text),
        ]))?;
    } else {
        print!("{text}");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_fix(ctx: &Ctx) -> Result<ExitCode> {
    let cfg = config::load()?;
    let mut rendered = install::refresh_subagents(&install::Scope::Machine, &cfg)?;
    if let Some(root) = Project::find(&ctx.cwd) {
        rendered.extend(install::refresh_subagents(
            &install::Scope::Project(root),
            &cfg,
        )?);
    }
    if !ctx.json {
        for f in &rendered {
            ui::ok(&format!("rendered {f} from its persona again"));
        }
    }
    let Some(root) = project_root(&ctx.cwd) else {
        if ctx.json {
            ctx.print(&rendered)?;
        } else if rendered.is_empty() {
            ui::info("nothing to fix outside a project");
        }
        return Ok(ExitCode::SUCCESS);
    };
    let fix = agentsmd::apply(&root)?;
    if ctx.json {
        ctx.print(&fix)?;
        return Ok(if matches!(fix, agentsmd::Fix::NeedsMerge(_)) {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    }
    match &fix {
        agentsmd::Fix::Fine => {
            ui::ok("AGENTS.md is the instruction file and CLAUDE.md links to it")
        }
        agentsmd::Fix::Renamed => {
            ui::ok("renamed CLAUDE.md to AGENTS.md and linked CLAUDE.md to it")
        }
        agentsmd::Fix::Linked => ui::ok("CLAUDE.md now links to AGENTS.md"),
        agentsmd::Fix::Absent => ui::info("no AGENTS.md or CLAUDE.md here"),
        agentsmd::Fix::NeedsMerge(brief) => {
            ui::alert("AGENTS.md and CLAUDE.md differ; merging them needs judgement");
            ui::info(&format!("have your agent follow {}", paths::tilde(brief)));
            return Ok(ExitCode::FAILURE);
        }
    }
    Ok(ExitCode::SUCCESS)
}

// ----- spaces -----

/// `--var name=value` pairs. Only list variables split on commas.
fn parse_vars(raw: &[String], chain: &space::Chain) -> Result<space::Vars> {
    let known = chain.variables();
    let mut out = space::Vars::new();
    for r in raw {
        let (k, v) = r
            .split_once('=')
            .with_context(|| format!("--var takes name=value, got `{r}`"))?;
        let k = k.trim();
        if k == "project" && !known.iter().any(|x| x.name == k) {
            out.insert(k.to_string(), vec![v.trim().to_string()]);
            continue;
        }
        let Some(var) = known.iter().find(|x| x.name == k) else {
            let names: Vec<&str> = known.iter().map(|x| x.name.as_str()).collect();
            bail!(
                "the template has no variable `{k}`; its variables: {}",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            );
        };
        out.insert(k.to_string(), space::split_list(var, v.trim()));
    }
    Ok(out)
}

/// Ask for variables that have no value yet, in a terminal.
fn ask_vars(ctx: &Ctx, chain: &space::Chain, vars: &mut space::Vars) -> Result<()> {
    if !interactive(ctx.json) {
        return Ok(());
    }
    for v in chain.variables() {
        if vars.contains_key(&v.name) {
            continue;
        }
        let mut input = dialoguer::Input::<String>::new()
            .with_prompt(v.prompt.clone().unwrap_or_else(|| v.name.clone()))
            .allow_empty(true);
        if let Some(d) = &v.default {
            input = input.default(d.clone());
        }
        let answer = input.interact_text()?;
        vars.insert(v.name.clone(), space::split_list(&v, &answer));
    }
    Ok(())
}

fn cmd_space(ctx: &Ctx, action: SpaceCmd) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    match action {
        SpaceCmd::New {
            template,
            dir,
            vars,
        } => {
            let r = Reference::parse(&template)?;
            let chain = space::resolve(&mut regs, &r, None)?;
            let dest = ctx.cwd.join(&dir);
            let mut vars = parse_vars(&vars, &chain)?;
            let given: Vec<String> = vars.keys().cloned().collect();
            if !vars.contains_key("project") {
                if let Some(n) = dest.file_name() {
                    vars.insert("project".into(), vec![n.to_string_lossy().into_owned()]);
                }
            }
            ask_vars(ctx, &chain, &mut vars)?;
            let vars = space::complete_vars(&chain, &vars)?;
            let c = space::create(&mut regs, &chain, &vars, &dest)?;
            if !ctx.json {
                for (k, v) in &vars {
                    let from = if given.contains(k) || interactive(false) {
                        ""
                    } else {
                        " (template default)"
                    };
                    let from = if k == "project" && !given.contains(k) {
                        " (folder name)"
                    } else {
                        from
                    };
                    ui::info(&format!("  {k} = {}{from}", v.join(", ")));
                }
            }
            if ctx.json {
                ctx.print(&c)?;
            } else {
                ui::ok(&format!(
                    "created {} from {}@{} ({})",
                    c.dir,
                    c.template,
                    c.version,
                    plural(c.files, "file", "files")
                ));
                print_outcomes(ctx, &c.installed)?;
                ui::info("the space is a git repository with nothing committed yet; review it, then commit");
            }
        }
        SpaceCmd::Adopt {
            template,
            vars,
            add_missing,
        } => {
            let root = project_root(&ctx.cwd).context("not inside a git repository")?;
            let r = Reference::parse(&template)?;
            let chain = space::resolve(&mut regs, &r, None)?;
            let mut vars = parse_vars(&vars, &chain)?;
            ask_vars(ctx, &chain, &mut vars)?;
            let a = space::adopt(&mut regs, &chain, &vars, &root, add_missing)?;
            if ctx.json {
                ctx.print(&a)?;
            } else {
                ui::ok(&format!(
                    "this repository now follows {}@{}",
                    a.template, a.version
                ));
                match a.agents_md {
                    agentsmd::Fix::Renamed => {
                        ui::ok("renamed CLAUDE.md to AGENTS.md and linked CLAUDE.md to it")
                    }
                    agentsmd::Fix::Linked => ui::ok("CLAUDE.md now links to AGENTS.md"),
                    agentsmd::Fix::NeedsMerge(ref brief) => {
                        ui::alert("AGENTS.md and CLAUDE.md differ; merging them needs judgement");
                        ui::info(&format!("have your agent follow {}", paths::tilde(brief)));
                    }
                    _ => {}
                }
                for m in &a.added {
                    println!("  added from the template: {m}");
                }
                for m in &a.missing {
                    println!("  missing: {m}");
                }
                for m in &a.differing_managed {
                    println!("  differs from the template (managed): {m}");
                }
                print_outcomes(ctx, &a.installed)?;
                for m in &a.requires_missing {
                    println!("  required item not installed: {m}");
                }
                if !(a.missing.is_empty()
                    && a.differing_managed.is_empty()
                    && a.requires_missing.is_empty())
                {
                    if !a.missing.is_empty() {
                        ui::info("`ctmgr space adopt <template> --add-missing` writes the missing files from the template");
                    }
                    if !a.differing_managed.is_empty() {
                        ui::info("managed files that differ count as edited; the next `space upgrade` keeps them and lists them in its brief");
                    }
                    if !a.requires_missing.is_empty() {
                        ui::info("fix the cause, then `ctmgr install --project <item>`");
                    }
                }
            }
        }
        SpaceCmd::Status => {
            let root = Project::find(&ctx.cwd).context("not inside a project")?;
            let st = space::status(&mut regs, &root)?;
            if ctx.json {
                ctx.print(&st)?;
            } else {
                println!("{}@{}", st.template, st.version);
                if let Some(l) = st.latest.as_deref().filter(|l| *l != st.version) {
                    println!("  {l} is available: `ctmgr space upgrade`");
                }
                if let Some(p) = &st.pending {
                    println!("  upgrade to {p} pending");
                }
                for m in &st.edited_managed {
                    println!("  managed file edited: {m}");
                }
            }
        }
        SpaceCmd::Upgrade { to, done, abort } => {
            let root = Project::find(&ctx.cwd).context("not inside a project")?;
            if done || abort {
                let v = space::finish(&root, abort)?;
                let action = if abort { "aborted" } else { "done" };
                if ctx.json {
                    ctx.print(&BTreeMap::from([
                        ("version", v),
                        ("action", action.to_string()),
                    ]))?;
                } else if abort {
                    ui::ok(&format!("abandoned the upgrade; the space stays at {v}"));
                } else {
                    ui::ok(&format!("the space is now at {v}"));
                }
                return Ok(ExitCode::SUCCESS);
            }
            let u = space::upgrade(&mut regs, &root, to.as_deref())?;
            if ctx.json {
                ctx.print(&u)?;
            } else {
                ui::ok(&format!("prepared the upgrade {} -> {}", u.from, u.to));
                for f in &u.replaced {
                    println!("  replaced (managed): {f}");
                }
                for f in &u.kept_edited {
                    println!("  kept, has local edits: {f}");
                }
                for i in &u.items {
                    println!("  {i}");
                }
                ui::info(&format!(
                    "next: have your agent follow {}, then run `ctmgr space upgrade --done`",
                    u.brief
                ));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_namespace(ctx: &Ctx, action: NamespaceCmd) -> Result<ExitCode> {
    let mut regs = ctx.regs()?;
    let (ns, msg) = match action {
        NamespaceCmd::Create {
            namespace,
            registry,
        } => {
            let i = regs.target(registry.as_deref(), None)?;
            let reg = regs.get(i)?;
            init::namespace_create(reg, &namespace)?;
            let m = format!("created namespace `{namespace}` in `{}`", reg.name);
            (namespace, m)
        }
        NamespaceCmd::AddOwner {
            namespace,
            email,
            registry,
        } => {
            let i = regs.target(registry.as_deref(), None)?;
            let reg = regs.get(i)?;
            init::namespace_add_owner(reg, &namespace, &email)?;
            let m = format!("{email} can now publish in `{namespace}` in `{}`", reg.name);
            (namespace, m)
        }
    };
    if ctx.json {
        ctx.print(&BTreeMap::from([("namespace", ns)]))?;
    } else {
        ui::ok(&msg);
    }
    Ok(ExitCode::SUCCESS)
}

// ----- the LLM guide -----

fn render_commands(out: &mut String, cmd: &clap::Command, prefix: &str) {
    for sub in cmd.get_subcommands() {
        if sub.is_hide_set() {
            continue;
        }
        let name = format!("{prefix} {}", sub.get_name());
        out.push_str(&format!("\n\n----- {name} -----\n\n"));
        out.push_str(&sub.clone().render_long_help().to_string());
        render_commands(out, sub, &name);
    }
}

/// The `--llm` guide: a short orientation with a table of contents, then the
/// workflows, the command reference generated from the one clap definition, and
/// the design docs, all embedded at build time so they match this binary.
fn llm_guide() -> String {
    let mut command = Cli::command();
    command.build();
    let mut commands = command.render_long_help().to_string();
    render_commands(&mut commands, &command, "ctmgr");

    let parts: Vec<(&str, &str, String)> = vec![
        ("README", "what ctmgr is, install, a quick look", include_str!("../../../README.md").to_string()),
        (
            "WORKFLOWS",
            "START HERE: the model, rules for agents, use cases with commands, status and scope tables",
            include_str!("../../../WORKFLOWS.md").to_string(),
        ),
        ("COMMANDS", "every command and flag (the --help of each)", commands),
        ("SPEC", "file formats: names, registry.toml, manifests, config, ctmgr.toml and the lock", include_str!("../../../SPEC.md").to_string()),
        ("ARCHITECTURE", "why it works this way: the design and its trade-offs", include_str!("../../../ARCHITECTURE.md").to_string()),
        ("PRINCIPLES", "rules the code follows", include_str!("../../../PRINCIPLES.md").to_string()),
        ("ROADMAP", "what is not built yet", include_str!("../../../ROADMAP.md").to_string()),
    ];

    let intro = "# ctmgr LLM guide\n\n\
        ctmgr (Context Manager) shares agent skills, personas and space templates through \
        git registries, and installs them for this machine or into a project.\n\n\
        Rules when acting for a user (WORKFLOWS, \"Who drives it\", has all of them):\n\
        - Use --json. Find items with `ctmgr suggest \"<task>\" --json`; propose, and ask before any write.\n\
        - With several registries, never guess where a write goes: pass --to the one the user named, or ask.\n\
        - Report the registry and version every write prints.\n\
        - `ctmgr status` is the hub: run it, read it, run what it names.\n\n\
        Parts (read WORKFLOWS first; the line numbers are for `sed -n 'A,Bp'`):\n";
    // The table of contents needs line numbers, which depend on its own length:
    // it has one line per part, so the header's length is known before the numbers.
    let header_lines = intro.lines().count() + parts.len() + 1;
    let mut toc = String::new();
    let mut line = header_lines + 1;
    let mut body = String::new();
    for (name, about, text) in &parts {
        let block = format!("\n===== {name} =====\n\n{}\n", text.trim_end());
        let n = block.lines().count();
        toc.push_str(&format!(
            "- {name} (lines {}-{}): {about}\n",
            line + 1,
            line + n - 1
        ));
        line += n;
        body.push_str(&block);
    }
    format!("{intro}{toc}\n{body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn short_names_strip_registry_namespace_and_version() {
        assert_eq!(short_name("mine:alice/pr-review@1.2"), "pr-review");
        assert_eq!(short_name("pr-review"), "pr-review");
    }

    #[test]
    fn llm_guide_covers_every_command() {
        let g = llm_guide();
        for c in Cli::command().get_subcommands() {
            assert!(
                g.contains(&format!("----- ctmgr {} -----", c.get_name())),
                "{} missing",
                c.get_name()
            );
        }
    }

    #[test]
    fn docs_mention_every_command() {
        let docs = [
            include_str!("../../../WORKFLOWS.md"),
            include_str!("../../../ARCHITECTURE.md"),
            include_str!("../../../README.md"),
        ]
        .concat();
        for c in Cli::command().get_subcommands() {
            let n = c.get_name();
            if n == "completions" {
                continue;
            }
            assert!(
                docs.contains(&format!("ctmgr {n}")),
                "no doc mentions `ctmgr {n}`"
            );
        }
    }
}
