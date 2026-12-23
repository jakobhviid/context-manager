# ROADMAP.md

What is not built yet. Nothing shipped stays in this file: when something lands,
delete its entry.

## Before the team uses it

- **Dogfood.** A real registry made with `ctmgr init` exists. Still to do: use
  it on a second machine, adopt the team's existing spaces (a client report, a
  standards corpus, a problem-understanding space, a persona library), and have
  the template family produce spaces of their shape.

## Gaps in what exists

- **Base-template migration notes.** `space upgrade` puts the migration notes of
  the template itself into the brief, not those of the templates it extends. A
  change in a base reaches a space only when the extending template is
  republished, and its own note has to repeat what changed. Recording each
  layer's version in `ctmgr.toml` would let the brief include every layer.
- **Plain installs follow major versions.** `install <name>` records no
  selector, so a publisher's major bump reaches every such install on the next
  `update`. Recording `@<major>` by default (as Cargo does) would make "don't
  surprise people" the default; it changes what existing locks mean, so it
  needs a decision.
- **Missing space files in `status`.** After `space adopt` without
  `--add-missing`, `status` says everything is current even though template
  files are missing; only `space adopt` reports the distance.
- **Detached personas keep their subagent files.** `detach` leaves the
  rendered files as they are and ctmgr no longer renders them.
- **Project shadows machine.** A project item with the same name as a machine
  item shadows it; `status` does not yet warn when their versions differ.
- **`install --link`.** Linking a project item to a working copy on this machine,
  for trying a skill under development in a real project.
- **`requires` on skills and personas.** Only space templates have `requires`.
  A skill that needs another skill or a persona is not resolved yet.
- **Forks follow their origin.** `merge` takes newer versions of the item
  itself; taking changes from the item a fork was derived from is not built.
- **Single-file personas.** `upload ./agents/dso.md --kind persona` (a persona
  written as a subagent file) should wrap the file into a persona folder.
- **Project upload rule from the CLI.** `[upload] registry` in `ctmgr.toml`
  takes a registry id that only `registry list --json` shows; a command
  (`ctmgr upload --set-default <name>` or similar) should write it.
- **Brief anchors.** Migration notes say what changed, not where in the
  project's files to put it; a template author can add that only as prose.
- **Command index in `--llm`.** The guide has a table of contents with line
  ranges; a one-line-per-command index near the top would help agents that
  read only the start (second Haiku run).
- **Interactive tests.** The `[Y/n]` upgrade question, the bump question in
  `upload` and the variable questions in `space new` are tested by hand only.

## Phase 2

- **PR mode.** `upload --branch` pushes a branch instead of the main branch; the
  host's PR flow and CODEOWNERS take it from there.
- **Retiring items.** Mark an item or a version as deprecated, so `update` and
  `show` warn and `search` hides it.

## Open questions

- **Owner identity.** `git config user.email` is easy to change. Good enough for
  a team that trusts each other; if not, signed commits could be verified
  against an allowed-signers file in the registry.
- **Should `--overwrite` exist at all?** It is convenient for fixing a typo
  minutes after an upload, and it breaks reproducibility for anyone who froze
  that version. The alternative is always bumping the patch.
- **Agent priority.** Which agents to test first, given the local-model setups
  in use.
- **A GUI.** Not planned. The CLI plus `--llm` covers the one user who prefers a
  GUI, by letting their agent drive it.
