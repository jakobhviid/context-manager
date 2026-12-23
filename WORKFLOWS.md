# WORKFLOWS.md

How Context Manager is used, task by task. Every command takes `--json`; agents
should use it. `ctmgr --llm` prints this file with the rest of the reference.

## First time on a machine

```sh
ctmgr setup                       # finds your registry and clones it
ctmgr setup --url git@github.com:acme/context-registry.git   # or name it
ctmgr registry add mine git@github.com:alice/context-registry.git
ctmgr registry default mine       # where new items go unless told otherwise
ctmgr registry list
```

`setup` looks at `CTMGR_REGISTRY`, then registry checkouts in your development
folders, then likely names (`context-registry`, `skills`, `agent-skills`) under
the owners of the repositories you already have. The first registry added
becomes the default. Settings live in `config.toml`:

```sh
ctmgr configure list
ctmgr configure set fetch_interval 1h
ctmgr configure keys              # every setting, with its help
```

## Finding something

```sh
ctmgr suggest "review this design for security problems"   # ranked, for agents
ctmgr search review --kind persona
ctmgr compare security-reviewer plain-reader
ctmgr show team/security-reviewer
ctmgr versions context-manager
ctmgr list                        # everything in every registry
ctmgr list --installed
```

`suggest` returns skills, personas and space templates grouped, with
`use_when`, `not_for` and where each is installed. An agent reads the list and
proposes; the user decides.

## Installing and staying current

```sh
ctmgr install context-manager     # skills default to the machine
ctmgr install security-reviewer   # personas default to the current project
ctmgr install pr-review --project # override either way with --project / --global
ctmgr install pr-review@5         # follow major 5
ctmgr install pr-review@5.1.2     # pinned at exactly 5.1.2
ctmgr update                      # project items, then machine items
ctmgr update --dry-run
ctmgr pin pr-review               # freeze where it is
ctmgr pin pr-review 5.0.0         # go back to 5.0.0 and freeze there
ctmgr unpin pr-review
ctmgr uninstall pr-review
ctmgr cleanup                     # remove stored versions nothing uses
```

On the machine, a version lives once in the store and agents' folders link to
it. In a project, items are real files committed with the project, so a plain
clone works for colleagues, CI and local models. A colleague who clones a
project and lacks the files runs `ctmgr install` with no arguments; it restores
exactly what `ctmgr.lock` lists.

Personas are also rendered as subagents for the tools that have them (Claude
Code, Codex, OpenCode, Copilot), so "have the security reviewer look at section
3" works. `--no-subagents` skips that.

## Local edits

Editing an installed item is how items get better. `ctmgr status` shows it:

```sh
ctmgr status                      # exits 1 when something needs attention
ctmgr upload pr-review            # publish the edit as a new version
ctmgr upload pr-review --bump minor -m "handles monorepos"
ctmgr fork pr-review pr-review-strict    # publish it as a separate item
ctmgr merge pr-review             # take a newer registry version, keep the edit
ctmgr detach pr-review            # keep it, stop tracking it
ctmgr install pr-review --discard # throw the edit away (a copy is kept)
```

`upload` of a changed item asks for patch, minor or major in a terminal, and
otherwise needs `--bump`, `--version` or `--overwrite`. If the registry moved on
since your copy was installed, it refuses until you `merge`, so nobody's work is
lost.

Skills and personas in agents' folders that ctmgr did not install are listed
too:

```sh
ctmgr adopt dba-search            # publish it, keep a copy, install it from the registry
ctmgr ignore old-experiment       # stop listing it
```

## Writing and sharing

```sh
ctmgr guide                       # the registry's authoring rules
ctmgr new skill pr-review         # a folder with a SKILL.md to fill in
ctmgr new persona dso
ctmgr upload ./pr-review          # first version is 1.0.0, in your namespace
```

Where a write goes, in order: `--to <registry>`; the registry whose checkout the
folder is in; the project's standing rule (`[upload] registry` in
`ctmgr.toml`); the default registry. An edited installed item goes back to the
registry it came from. With several registries and none of these, ctmgr
refuses. Every write prints its target.

## Several registries

Build in your own registry, use it a while, then share what proved itself:

```sh
ctmgr copy mine:alice/pr-review team     # same version, both continue
ctmgr move mine:alice/pr-review team     # and mark the original as moved
```

After a move, `ctmgr update` switches installed copies to the new location,
for you and for anyone else who installed the original. The new copy records
where it came from in `derived_from`.

## Context spaces

```sh
ctmgr space new report-space ./acme-report --var people=alice,bob
ctmgr space adopt team/basic-space        # an existing repository
ctmgr space status
ctmgr space upgrade                       # writes .ctmgr/upgrade/<from>-to-<to>/BRIEF.md
ctmgr space upgrade --done                # after the agent followed the brief
ctmgr space upgrade --abort
```

`space new` asks for missing variables in a terminal. It installs the items the
template requires into the new space, and makes `AGENTS.md` the instruction
file with `CLAUDE.md` linking to it. `space upgrade` replaces managed files
that were not edited, then leaves the judgement (moved folders, changed
conventions, edited managed files) to an agent through the brief.

`ctmgr fix` applies the `AGENTS.md` rule to any repository: a lone `CLAUDE.md`
is renamed and linked; two differing files get a merge brief.

## Starting a registry

```sh
git clone git@github.com:acme/context-registry.git && cd context-registry
ctmgr init --push                 # samples, your namespace, tags
ctmgr check                       # what CI runs; exits 1 on errors
ctmgr namespace create acme-infra
ctmgr namespace add-owner acme-infra bob@acme.example
```

`init` writes `registry.toml` with a new id, the `general` and `space`
categories, your namespace owned by your git email, a shared `team` namespace,
a `GUIDE.md`, sample skills, personas and space templates, and a CI example.
Edit or delete the samples; they are there so the registry works from the first
minute.

## Moving the registry to another host

Push the repository to the new host, then on each machine:

```sh
ctmgr registry remove team
ctmgr registry add team git@forgejo.acme.example:acme/context-registry.git
```

The registry's `id` lives in `registry.toml`, so installed items and projects
keep pointing at the right registry.

## When ctmgr is too old

A registry can require a newer ctmgr (`min_ctmgr`). The command stops and asks
`Upgrade now? [Y/n]`, runs `brew upgrade ctmgr` or the install script, and
re-runs the command. With `--json` or outside a terminal it fails with the
upgrade command instead. `ctmgr configure set update_auto true` skips the
question.
