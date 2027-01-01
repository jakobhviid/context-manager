//! End-to-end: a registry in a local bare repository, a sandboxed HOME, and the
//! main workflows driven through the real binary.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use assert_cmd::prelude::*;
use predicates::prelude::*;

struct Sandbox {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Sandbox {
    fn new() -> Sandbox {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let home = root.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        let s = Sandbox {
            _tmp: tmp,
            root,
            home,
        };
        for (k, v) in [
            ("user.email", "alice@example.com"),
            ("user.name", "Alice"),
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
            ("init.defaultBranch", "main"),
        ] {
            s.git(&s.root, &["config", "--global", k, v]);
        }
        s
    }

    fn env(&self, c: &mut Command) {
        c.env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("GIT_CONFIG_GLOBAL", self.home.join(".gitconfig"))
            .env("NO_COLOR", "1")
            .env_remove("CTMGR_REGISTRY");
    }

    fn git(&self, dir: &Path, args: &[&str]) {
        let mut c = Command::new("git");
        self.env(&mut c);
        let out = c.current_dir(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn ctmgr(&self, dir: &Path) -> Command {
        let mut c = Command::cargo_bin("ctmgr").unwrap();
        self.env(&mut c);
        c.current_dir(dir);
        c
    }

    /// A registry with the samples, pushed to a bare repository, added as `team`.
    fn registry(&self) -> PathBuf {
        let bare = self.root.join("team.git");
        self.git(
            &self.root,
            &["init", "-q", "--bare", bare.to_str().unwrap()],
        );
        let work = self.root.join("work");
        self.git(
            &self.root,
            &[
                "clone",
                "-q",
                bare.to_str().unwrap(),
                work.to_str().unwrap(),
            ],
        );
        self.ctmgr(&work)
            .args(["init", "--name", "team", "--push"])
            .assert()
            .success();
        self.ctmgr(&self.root)
            .args(["registry", "add", "team", bare.to_str().unwrap()])
            .assert()
            .success();
        work
    }
}

#[test]
fn init_produces_a_valid_registry() {
    let s = Sandbox::new();
    let work = s.registry();
    s.ctmgr(&work)
        .arg("check")
        .assert()
        .success()
        .stderr(predicate::str::contains("registry is valid"));
    s.ctmgr(&s.root)
        .args(["list", "--json"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("team/context-manager")
                .and(predicate::str::contains("team/basic-space")),
        );
}

// CI checks out one upload's commit while the next upload's tag is already
// pushed. That newer tag is a later commit's to match, not this one's.
#[test]
fn check_ignores_tags_pushed_after_the_checkout() {
    let s = Sandbox::new();
    s.registry();
    s.ctmgr(&s.home)
        .args(["install", "context-manager"])
        .assert()
        .success();
    let skill = s.home.join(".agents/skills/context-manager/SKILL.md");
    let mut text = fs::read_to_string(&skill).unwrap();
    text.push_str("\nAn improvement.\n");
    fs::write(&skill, text).unwrap();
    s.ctmgr(&s.home)
        .args(["upload", "context-manager", "-m", "improve"])
        .assert()
        .success();

    let ci = s.root.join("ci");
    let bare = s.root.join("team.git");
    s.git(
        &s.root,
        &["clone", "-q", bare.to_str().unwrap(), ci.to_str().unwrap()],
    );
    s.git(&ci, &["checkout", "-q", "--detach", "HEAD~1"]);
    s.ctmgr(&ci)
        .arg("check")
        .assert()
        .success()
        .stderr(predicate::str::contains("registry is valid"));
}

// Run from the folder that holds the install folders, the item's name is also a
// folder there. It is still the installed item, not the store version it
// links to.
#[test]
fn upload_from_beside_the_install_folder() {
    let s = Sandbox::new();
    s.registry();
    s.ctmgr(&s.home)
        .args(["install", "context-manager"])
        .assert()
        .success();
    let skills = s.home.join(".agents/skills");
    let skill = skills.join("context-manager/SKILL.md");
    for (arg, n) in [("context-manager", 2), ("./context-manager", 3)] {
        let mut text = fs::read_to_string(&skill).unwrap();
        text.push_str("\nAn improvement.\n");
        fs::write(&skill, text).unwrap();
        s.ctmgr(&skills)
            .args(["upload", arg, "-m", "improve"])
            .assert()
            .success()
            .stderr(predicate::str::contains(format!(
                "team:team/context-manager@{n} (was {})",
                n - 1
            )));
    }
}

#[test]
fn install_edit_upload_and_update() {
    let s = Sandbox::new();
    s.registry();
    s.ctmgr(&s.home)
        .args(["install", "context-manager"])
        .assert()
        .success();
    let link = s.home.join(".agents/skills/context-manager");
    assert!(link.join("SKILL.md").is_file());
    assert!(
        fs::symlink_metadata(s.home.join(".claude/skills/context-manager"))
            .unwrap()
            .file_type()
            .is_symlink()
    );

    // A local edit is reported, then published as a new version.
    let mut text = fs::read_to_string(link.join("SKILL.md")).unwrap();
    text.push_str("\nAn improvement.\n");
    fs::write(link.join("SKILL.md"), text).unwrap();
    s.ctmgr(&s.home)
        .arg("status")
        .assert()
        .code(1)
        .stdout(predicate::str::contains("edited"));
    // Every upload is the next number. Naming the item's own registry is
    // still the same line of versions.
    s.ctmgr(&s.home)
        .args(["upload", "context-manager", "-m", "improve", "--to", "team"])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "team:team/context-manager@2 (was 1)",
        ));
    s.ctmgr(&s.home).arg("status").assert().success();

    // Pin to the old version, then follow again.
    // The edit was made through the link, in the stored version 1. Going back
    // must give the published 1, not the edited folder.
    s.ctmgr(&s.home)
        .args(["pin", "context-manager", "1"])
        .assert()
        .success();
    let back = fs::read_to_string(link.join("SKILL.md")).unwrap();
    assert!(
        !back.contains("An improvement."),
        "pinning 1 brought back the local edit"
    );
    s.ctmgr(&s.home)
        .args(["status"])
        .assert()
        .stdout(predicate::str::contains("pinned (2 available)"));
    s.ctmgr(&s.home)
        .args(["unpin", "context-manager"])
        .assert()
        .success();
    s.ctmgr(&s.home).args(["update"]).assert().success();
    s.ctmgr(&s.home)
        .args(["list", "--installed", "--json"])
        .assert()
        .stdout(predicate::str::contains("\"version\": \"2\""));
}

#[test]
fn versions_published_before_counters_still_work() {
    let s = Sandbox::new();
    let work = s.registry();
    // A registry from ctmgr 1.x tagged `name@1.1.0`.
    s.git(
        &work,
        &["tag", "-a", "-m", "old", "team/persona-review@1.1.0"],
    );
    s.git(&work, &["push", "-q", "origin", "--tags"]);
    s.ctmgr(&s.home)
        .args(["install", "persona-review", "--refresh"])
        .assert()
        .success()
        .stderr(predicate::str::contains("persona-review@1.1.0"));
    s.ctmgr(&s.home)
        .args(["versions", "persona-review"])
        .assert()
        .success()
        .stdout(predicate::str::contains("1.1.0"));
    let md = s.home.join(".agents/skills/persona-review/SKILL.md");
    let mut text = fs::read_to_string(&md).unwrap();
    text.push_str("\nOne more rule.\n");
    fs::write(&md, text).unwrap();
    s.ctmgr(&s.home)
        .args(["upload", "persona-review", "-m", "a rule"])
        .assert()
        .success()
        .stderr(predicate::str::contains("persona-review@2 (was 1.1.0)"));
    // ctmgr 1.x cannot read `@2`, so the registry now asks for 2.0.0.
    s.git(&work, &["pull", "-q"]);
    assert!(fs::read_to_string(work.join("registry.toml"))
        .unwrap()
        .contains("min_ctmgr = \"2.0.0\""));
}

#[test]
fn personas_go_into_the_project_and_restore_from_the_lock() {
    let s = Sandbox::new();
    s.registry();
    let proj = s.root.join("proj");
    fs::create_dir_all(&proj).unwrap();
    s.git(&proj, &["init", "-q"]);
    fs::write(proj.join("CLAUDE.md"), "# Instructions\n").unwrap();
    s.ctmgr(&proj)
        .args(["install", "security-reviewer"])
        .assert()
        .success();
    assert!(proj
        .join(".agents/personas/security-reviewer/PERSONA.md")
        .is_file());
    assert!(
        fs::read_to_string(proj.join(".claude/agents/security-reviewer.md"))
            .unwrap()
            .contains("Generated by ctmgr")
    );
    // A lone CLAUDE.md became AGENTS.md with CLAUDE.md linking to it.
    assert!(proj.join("AGENTS.md").is_file());
    assert_eq!(
        fs::read_link(proj.join("CLAUDE.md")).unwrap(),
        PathBuf::from("AGENTS.md")
    );

    fs::remove_dir_all(proj.join(".agents")).unwrap();
    s.ctmgr(&proj)
        .arg("status")
        .assert()
        .code(1)
        .stdout(predicate::str::contains("missing"));
    s.ctmgr(&proj).arg("install").assert().success();
    assert!(proj
        .join(".agents/personas/security-reviewer/PERSONA.md")
        .is_file());

    // An edited persona leaves its subagent file behind until `fix`.
    let persona = proj.join(".agents/personas/security-reviewer/PERSONA.md");
    let sub = proj.join(".claude/agents/security-reviewer.md");
    let mut text = fs::read_to_string(&persona).unwrap();
    text.push_str("\n- Watch for secrets in logs.\n");
    fs::write(&persona, text).unwrap();
    s.ctmgr(&proj)
        .arg("status")
        .assert()
        .code(1)
        .stdout(predicate::str::contains("older than the persona"));
    s.ctmgr(&proj).arg("fix").assert().success();
    assert!(fs::read_to_string(&sub)
        .unwrap()
        .contains("secrets in logs"));

    // After detach, --discard brings the registry version back.
    s.ctmgr(&proj)
        .args(["detach", "security-reviewer"])
        .assert()
        .success();
    s.ctmgr(&proj)
        .args(["install", "security-reviewer"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--discard"));
    s.ctmgr(&proj)
        .args(["install", "security-reviewer", "--discard"])
        .assert()
        .success();
    assert!(!fs::read_to_string(&persona)
        .unwrap()
        .contains("secrets in logs"));
    assert!(!fs::read_to_string(&sub)
        .unwrap()
        .contains("secrets in logs"));
}

#[test]
fn spaces_are_created_and_upgraded_with_a_brief() {
    let s = Sandbox::new();
    let work = s.registry();
    s.ctmgr(&s.root)
        .args([
            "space",
            "new",
            "report-space",
            "acme",
            "--var",
            "people=alice,bob",
            "--var",
            "audience=the board",
        ])
        .assert()
        .success();
    let sp = s.root.join("acme");
    assert!(sp.join("temp/alice/README.md").is_file() && sp.join("temp/bob/README.md").is_file());
    assert!(fs::read_to_string(sp.join("AGENTS.md"))
        .unwrap()
        .starts_with("# acme"));
    assert!(fs::read_to_string(sp.join("report/OUTLINE.md"))
        .unwrap()
        .contains("Audience: the board"));
    assert!(sp.join(".agents/skills/context-space/SKILL.md").is_file());
    s.git(&sp, &["add", "-A"]);
    s.git(&sp, &["commit", "-qm", "init"]);

    // A template version without a migration note is published with a hint.
    let wf = work.join("spaces/team/report-space/files/report/OUTLINE.md");
    fs::write(
        &wf,
        "# {{project}}\n\nAudience: {{audience}}\n\n1. Summary\n2. Detail\n",
    )
    .unwrap();
    s.ctmgr(&s.root)
        .args(["upload", "./work/spaces/team/report-space"])
        .assert()
        .success()
        .stderr(predicate::str::contains("no migrations/2.md"));
    // The next one has a note.
    fs::write(
        &wf,
        "# {{project}}\n\nAudience: {{audience}}\n\n1. Summary\n",
    )
    .unwrap();
    fs::write(
        work.join("spaces/team/report-space/migrations/3.md"),
        "# 3\n\nShorter outline.\n",
    )
    .unwrap();
    s.ctmgr(&s.root)
        .args(["upload", "./work/spaces/team/report-space"])
        .assert()
        .success()
        .stderr(predicate::str::contains("report-space@3"));

    s.ctmgr(&sp).args(["space", "upgrade"]).assert().success();
    let brief = fs::read_to_string(sp.join(".ctmgr/upgrade/1-to-3/BRIEF.md")).unwrap();
    assert!(brief.contains("Shorter outline."));
    s.ctmgr(&sp).arg("status").assert().code(1);
    s.ctmgr(&sp)
        .args(["space", "upgrade", "--done"])
        .assert()
        .success();
    s.ctmgr(&sp)
        .args(["space", "status", "--json"])
        .assert()
        .stdout(predicate::str::contains("\"version\": \"3\""));
}

#[test]
fn several_registries_need_a_target_and_items_can_be_copied() {
    let s = Sandbox::new();
    s.registry();
    let bare = s.root.join("mine.git");
    s.git(&s.root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    let mw = s.root.join("minework");
    s.git(
        &s.root,
        &["clone", "-q", bare.to_str().unwrap(), mw.to_str().unwrap()],
    );
    s.ctmgr(&mw)
        .args(["init", "--name", "mine", "--no-samples", "--push"])
        .assert()
        .success();
    s.ctmgr(&s.root)
        .args(["registry", "add", "mine", bare.to_str().unwrap()])
        .assert()
        .success();
    s.ctmgr(&s.root)
        .args(["configure", "unset", "default_registry"])
        .assert()
        .success();

    // The scaffold's placeholder description is refused.
    s.ctmgr(&s.root)
        .args(["new", "skill", "draft"])
        .assert()
        .success();
    s.ctmgr(&s.root)
        .args(["upload", "./draft", "--to", "mine"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("placeholder"));
    let md = s.root.join("draft/SKILL.md");
    let text = std::fs::read_to_string(&md).unwrap().replace(
        "What this skill does and when to use it. Name the triggers.",
        "Drafts release notes from merged pull requests.",
    );
    std::fs::write(&md, text).unwrap();
    s.ctmgr(&s.root)
        .args(["upload", "./draft"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--to"));
    s.ctmgr(&s.root)
        .args(["upload", "./draft", "--to", "mine"])
        .assert()
        .success()
        .stderr(predicate::str::contains("mine:alice/draft@1"));
    s.ctmgr(&s.root)
        .args(["copy", "mine:alice/draft", "team"])
        .assert()
        .success();
    s.ctmgr(&s.root)
        .args(["show", "team:alice/draft", "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains("derived_from"));
}

#[test]
fn adopting_a_hand_made_skill_publishes_and_tracks_it() {
    let s = Sandbox::new();
    s.registry();
    let d = s.home.join(".claude/skills/hand-made");
    fs::create_dir_all(&d).unwrap();
    fs::write(
        d.join("SKILL.md"),
        "---\nname: hand-made\ndescription: Something made by hand.\n---\n\nBody.\n",
    )
    .unwrap();
    s.ctmgr(&s.home)
        .arg("status")
        .assert()
        .stdout(predicate::str::contains("not from a registry"));
    s.ctmgr(&s.home)
        .args(["adopt", "hand-made"])
        .assert()
        .success();
    s.ctmgr(&s.home)
        .arg("status")
        .assert()
        .success()
        .stdout(predicate::str::contains("team:alice/hand-made"));
    assert!(fs::symlink_metadata(&d).unwrap().file_type().is_symlink());
}

/// Write a skill folder `name` under `dir` that requires `requires`.
fn skill_requiring(dir: &Path, name: &str, requires: &str, extra: &str) -> PathBuf {
    let d = dir.join(name);
    fs::create_dir_all(&d).unwrap();
    fs::write(
        d.join("SKILL.md"),
        format!(
            "---\nname: {name}\ndescription: Runs a review panel with the security-reviewer persona.\n\
             metadata:\n  requires: \"{requires}\"\n---\n\n# {name}\n\nAsk security-reviewer for a review.{extra}\n"
        ),
    )
    .unwrap();
    d
}

#[test]
fn requirements_install_beside_their_item_and_leave_with_it() {
    let s = Sandbox::new();
    s.registry();

    // What is required must be published first, in the same registry.
    skill_requiring(&s.root, "broken", "team/nowhere", "");
    s.ctmgr(&s.root)
        .args(["upload", "./broken", "--namespace", "team"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not published in registry `team`"));
    skill_requiring(&s.root, "panel", "team/security-reviewer", "");
    s.ctmgr(&s.root)
        .args(["upload", "./panel", "--namespace", "team"])
        .assert()
        .success();
    let toml = fs::read_to_string(
        s.home
            .join(".local/share/ctmgr/registries/team/registry.toml"),
    )
    .unwrap();
    assert!(toml.contains("min_ctmgr = \"2.1.0\""), "{toml}");
    s.ctmgr(&s.root)
        .args(["show", "team/panel"])
        .assert()
        .success()
        .stdout(predicate::str::contains("requires: team/security-reviewer"));

    // Installing the skill brings the persona into the same scope.
    let proj = s.root.join("proj");
    fs::create_dir_all(&proj).unwrap();
    s.git(&proj, &["init", "-q"]);
    s.ctmgr(&proj)
        .args(["install", "panel", "--project"])
        .assert()
        .success()
        .stderr(predicate::str::contains("required by team/panel"));
    assert!(proj
        .join(".agents/personas/security-reviewer/PERSONA.md")
        .is_file());
    let lock = fs::read_to_string(proj.join("ctmgr.lock")).unwrap();
    assert!(lock.contains("reason = \"required\""), "{lock}");
    assert!(lock.contains("required_by = [\"team/panel\"]"), "{lock}");
    s.ctmgr(&proj)
        .arg("status")
        .assert()
        .stdout(predicate::str::contains("[required by team/panel]"));

    // It cannot be removed from under the skill, and goes with it.
    s.ctmgr(&proj)
        .args(["uninstall", "security-reviewer"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("required by `team/panel`"));
    s.ctmgr(&proj)
        .args(["uninstall", "panel"])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "removed persona team/security-reviewer, which nothing requires any more",
        ));
    assert!(!proj.join(".agents/personas/security-reviewer").exists());

    // Asked for by name, it stays when the skill goes.
    s.ctmgr(&proj)
        .args(["install", "security-reviewer"])
        .assert()
        .success();
    s.ctmgr(&proj)
        .args(["install", "panel", "--project"])
        .assert()
        .success();
    s.ctmgr(&proj)
        .args(["uninstall", "panel"])
        .assert()
        .success();
    assert!(proj
        .join(".agents/personas/security-reviewer/PERSONA.md")
        .is_file());
}

#[test]
fn update_installs_new_requirements_and_pins_are_kept() {
    let s = Sandbox::new();
    s.registry();
    // Version 1 requires nothing; version 2 requires the persona.
    let d = skill_requiring(&s.root, "panel", "", "");
    s.ctmgr(&s.root)
        .args(["upload", "./panel", "--namespace", "team"])
        .assert()
        .success();
    s.ctmgr(&s.home)
        .args(["install", "panel"])
        .assert()
        .success();
    fs::remove_dir_all(&d).unwrap();
    skill_requiring(&s.root, "panel", "team/security-reviewer@1", "\nVersion 2.");
    s.ctmgr(&s.root)
        .args(["upload", "./panel", "--namespace", "team"])
        .assert()
        .success();
    s.ctmgr(&s.home)
        .arg("update")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "installed machine team/security-reviewer",
        ));
    assert!(s
        .home
        .join(".agents/personas/security-reviewer/PERSONA.md")
        .exists());

    // A newer persona does not move past the skill's pin.
    s.ctmgr(&s.home)
        .args(["install", "security-reviewer", "--global"])
        .assert()
        .success();
    let persona = s.home.join(".agents/personas/security-reviewer/PERSONA.md");
    let work = s.root.join("persona-src/security-reviewer");
    fs::create_dir_all(&work).unwrap();
    let text = fs::read_to_string(&persona).unwrap() + "\nMore.\n";
    fs::write(work.join("PERSONA.md"), text).unwrap();
    s.ctmgr(&s.root)
        .args([
            "upload",
            "./persona-src/security-reviewer",
            "--namespace",
            "team",
        ])
        .assert()
        .success();
    s.ctmgr(&s.home)
        .args(["install", "security-reviewer", "--global"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "`team/panel` requires `team/security-reviewer@1`",
        ));
    s.ctmgr(&s.home)
        .args(["unpin", "security-reviewer"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("stays pinned"));
    s.ctmgr(&s.home).arg("update").assert().success();
    let state = fs::read_to_string(s.home.join(".local/state/ctmgr/installed.toml")).unwrap();
    assert!(
        state.contains("name = \"team/security-reviewer\"\nversion = \"1\""),
        "{state}"
    );
}

#[test]
fn copy_with_requires_brings_what_the_item_needs() {
    let s = Sandbox::new();
    s.registry();
    skill_requiring(&s.root, "panel", "team/security-reviewer", "");
    s.ctmgr(&s.root)
        .args(["upload", "./panel", "--namespace", "team"])
        .assert()
        .success();
    let bare = s.root.join("mine.git");
    s.git(&s.root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    let mw = s.root.join("minework");
    s.git(
        &s.root,
        &["clone", "-q", bare.to_str().unwrap(), mw.to_str().unwrap()],
    );
    s.ctmgr(&mw)
        .args(["init", "--name", "mine", "--no-samples", "--push"])
        .assert()
        .success();
    s.ctmgr(&s.root)
        .args(["registry", "add", "mine", bare.to_str().unwrap()])
        .assert()
        .success();
    s.ctmgr(&s.root)
        .args(["copy", "team:team/panel", "mine"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--with-requires"));
    s.ctmgr(&s.root)
        .args(["copy", "team:team/panel", "mine", "--with-requires"])
        .assert()
        .success()
        .stderr(
            predicate::str::contains("mine:alice/security-reviewer@1")
                .and(predicate::str::contains("mine:alice/panel@1")),
        );
    s.ctmgr(&s.root)
        .args(["show", "mine:alice/panel", "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains("alice/security-reviewer"));
}

/// Install `context-manager` for the machine and edit it, adding a requirement
/// to its frontmatter and a line to its text. Returns the installed folder.
fn edit_installed_context_manager(s: &Sandbox) -> PathBuf {
    s.ctmgr(&s.home)
        .args(["install", "context-manager"])
        .assert()
        .success();
    let dir = s.home.join(".agents/skills/context-manager");
    let text = fs::read_to_string(dir.join("SKILL.md")).unwrap().replace(
        "  category: general\n",
        "  category: general\n  requires: team/persona-review\n",
    ) + "\nUse persona-review for panels.\n";
    fs::write(dir.join("SKILL.md"), text).unwrap();
    dir
}

// A bare name that is both an installed item and a folder here is refused:
// publishing the folder would leave the edited install behind.
#[test]
fn upload_by_name_refuses_a_folder_of_the_same_name() {
    let s = Sandbox::new();
    s.registry();
    let installed = edit_installed_context_manager(&s);
    let here = s.root.join("drafts");
    fs::create_dir_all(&here).unwrap();
    let mut c = Command::new("cp");
    c.args(["-rL"])
        .arg(&installed)
        .arg(here.join("context-manager"));
    assert!(c.status().unwrap().success());
    s.ctmgr(&here)
        .args(["upload", "context-manager", "-m", "x"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("./context-manager"));
    // By name from elsewhere, the install becomes the new version.
    s.ctmgr(&s.home)
        .args(["upload", "context-manager", "-m", "x"])
        .assert()
        .success();
    s.ctmgr(&s.home).arg("status").assert().success();
}

// The registry already has exactly the local edit (published from a copy):
// merge is a no-op switch, and a frontmatter change does not break it.
#[test]
fn merge_onto_a_version_equal_to_the_edit() {
    let s = Sandbox::new();
    s.registry();
    let installed = edit_installed_context_manager(&s);
    let src = s.root.join("src");
    fs::create_dir_all(&src).unwrap();
    let mut c = Command::new("cp");
    c.args(["-rL"])
        .arg(&installed)
        .arg(src.join("context-manager"));
    assert!(c.status().unwrap().success());
    s.ctmgr(&s.root)
        .args([
            "upload",
            "./src/context-manager",
            "--namespace",
            "team",
            "-m",
            "from a copy",
        ])
        .assert()
        .success();
    s.ctmgr(&s.home)
        .arg("status")
        .assert()
        .code(1)
        .stdout(predicate::str::contains("edited-outdated"));
    s.ctmgr(&s.home)
        .args(["merge", "context-manager"])
        .assert()
        .success();
    s.ctmgr(&s.home).arg("status").assert().success();
    assert!(fs::read_to_string(installed.join("SKILL.md"))
        .unwrap()
        .contains("Use persona-review"));
}

// A merge whose frontmatter really conflicts reports the conflict instead of
// failing on the conflict markers halfway.
#[test]
fn merge_with_a_frontmatter_conflict_keeps_the_store_clean() {
    let s = Sandbox::new();
    s.registry();
    let installed = edit_installed_context_manager(&s);
    // The registry gets a different requirement in the same place.
    let src = s.root.join("src/context-manager");
    fs::create_dir_all(&src).unwrap();
    let theirs = fs::read_to_string(installed.join("SKILL.md"))
        .unwrap()
        .replace(
            "requires: team/persona-review",
            "requires: team/context-space",
        )
        .replace("Use persona-review for panels.", "Use context-space.");
    fs::write(src.join("SKILL.md"), theirs).unwrap();
    s.ctmgr(&s.root)
        .args([
            "upload",
            "./src/context-manager",
            "--namespace",
            "team",
            "-m",
            "theirs",
        ])
        .assert()
        .success();
    s.ctmgr(&s.home)
        .args(["merge", "context-manager"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("conflicts in: SKILL.md"));
    let merged = fs::read_to_string(installed.join("SKILL.md")).unwrap();
    assert!(merged.contains("<<<<<<<"), "{merged}");
    // Discarding the merge brings back the published 2, keeping the merge once.
    s.ctmgr(&s.home)
        .args(["install", "context-manager", "--discard"])
        .assert()
        .success()
        .stderr(
            predicate::str::contains("kept the edited copy")
                .and(predicate::str::contains("had local edits").not()),
        );
    assert!(!fs::read_to_string(installed.join("SKILL.md"))
        .unwrap()
        .contains("<<<<<<<"));
}

// The same folder under two agent paths (one links to the other) is adopted
// once, and every path is cleared.
#[test]
fn adopt_a_folder_linked_from_another_agent_folder() {
    let s = Sandbox::new();
    s.registry();
    let real = s.home.join(".claude/skills/linked-skill");
    fs::create_dir_all(&real).unwrap();
    fs::write(
        real.join("SKILL.md"),
        "---\nname: linked-skill\ndescription: A skill made by hand, reachable from two agent folders.\n---\n\nBody.\n",
    )
    .unwrap();
    fs::create_dir_all(s.home.join(".agents/skills")).unwrap();
    std::os::unix::fs::symlink(&real, s.home.join(".agents/skills/linked-skill")).unwrap();
    s.ctmgr(&s.home)
        .args(["adopt", "linked-skill", "--namespace", "team"])
        .assert()
        .success();
    s.ctmgr(&s.home).arg("status").assert().success();
}

// One agent's skill folder is a link to another's: installing must not link
// the item onto itself.
#[test]
fn install_when_two_agent_skill_folders_are_one() {
    let s = Sandbox::new();
    s.registry();
    fs::create_dir_all(s.home.join(".agents/skills")).unwrap();
    std::os::unix::fs::symlink(s.home.join(".agents/skills"), s.home.join(".claude/skills"))
        .unwrap();
    s.ctmgr(&s.home)
        .args(["install", "context-manager"])
        .assert()
        .success();
    assert!(s
        .home
        .join(".agents/skills/context-manager/SKILL.md")
        .is_file());
    s.ctmgr(&s.home).arg("status").assert().success();
}
