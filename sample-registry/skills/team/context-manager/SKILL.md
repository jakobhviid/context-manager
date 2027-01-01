---
name: context-manager
description: Find, install and share skills, personas and space templates with ctmgr. Use when the user asks whether a skill or persona exists for something, wants to install, update or share one, or starts a new project space.
metadata:
  version: 1
  category: general
  use_when: Someone asks "is there a skill or persona for this", or wants to install, publish, copy or upgrade one.
  not_for: Writing the content of a skill; follow the registry's GUIDE.md for that.
---

# Context Manager

`ctmgr` manages skills, personas and space templates kept in git registries.
Run `ctmgr --llm` for the full guide. The essentials:

## Finding what fits

1. `ctmgr suggest "<what the user wants>" --json` ranks items by their
   descriptions, `use_when` and `not_for` lines. Read the top few; the user
   makes the final choice.
2. `ctmgr compare <a> <b>` when two look alike.
3. `ctmgr show <name>` for the full text before recommending.

Ask before installing. Say which registry and scope you will use.

## Installing

- `ctmgr install <name>` installs at the kind's default scope: skills for the
  machine, personas into the current project. `--project` and `--global`
  override it.
- Project installs are real files, committed with the project. In a fresh
  clone, `ctmgr install` with no arguments restores what the lock lists.
- `name` follows the latest version; `name@3` pins version 3 (`ctmgr pin
  <name>` pins the installed one). Every upload is the next number.
- An item can require other skills or personas (`ctmgr show` lists them).
  Installing it installs them in the same scope; they leave with it.
  `uninstall` refuses one that something still requires.

## Several registries

A person can have more than one registry, for example a private one and the
company's. Never guess where something goes:

- Writes go to `--to <registry>`, else the project's standing rule
  (`[upload] registry` in `ctmgr.toml`), else the default registry.
- If there are several registries and none of those apply, ctmgr refuses. Ask
  the user which registry to use.
- The default is often the company registry. When the user wants to keep
  something to themselves, pass `--to` their own registry (`ctmgr registry list`
  shows them; `*` marks the default).
- Every write prints where it went. Report that back.

Building in a private registry and later sharing what worked is the intended
workflow: `ctmgr copy mine:alice/pr-review team` publishes a copy in the
company registry; `ctmgr move` does the same and marks the original as moved.

## Local edits

Edit installed items where the agent tools read them (`~/.agents/skills/<name>/`
on the machine, `.agents/...` in a project). Never edit generated subagent
files; edit the persona. An installed item that was edited is an improvement in progress, not an error.
`ctmgr status` lists them. Offer the user one of:

- `ctmgr upload <name>`: publish the edit as a new version
- `ctmgr fork <name> <new-name>`: publish it as a separate item
- `ctmgr merge <name>`: bring in a newer registry version, keeping the edit
- `ctmgr detach <name>`: keep it locally, untracked

After editing a persona, `ctmgr fix` renders its subagent files again. If
`upload` says you do not own the namespace, ask the user: an owner can add
them (`ctmgr namespace add-owner`), or they `fork` it as their own item.

## Spaces

`ctmgr space new <template> <dir>` creates a project from a template.
`ctmgr space upgrade` writes a migration brief to `.ctmgr/upgrade/`; follow its
`BRIEF.md`, then run `ctmgr space upgrade --done`.
