# ARCHITECTURE.md

The model: what exists, where it lives, and how each part changes over time.
This is the functionality map. Where it and [SPEC.md](SPEC.md) differ, this file
wins until SPEC is rewritten to match.

## The parts

| Part | What it is | Versioned by |
|---|---|---|
| **The app** | the `ctmgr` binary | CI, from Conventional Commits |
| **The registry** | the team's git repository of items | a `format` number in `registry.toml` |
| **Items** | skills, personas and space templates in the registry | git tags with a counter (`1`, `2`, `3`), one per upload |
| **Targets** | where items land: the **machine** (user scope) or a **project** | the project's `ctmgr.toml` and `ctmgr.lock` |

A **context space** is a project created from a space template, like a client
report built from meetings or a corpus generated from standards documents. It is an ordinary git repository that also
records which template and version it came from.

### Engine and data

As with temper: the app is the engine and knows nothing about any team; the
registry is the data and decides everything. `ctmgr` ships no skills, personas
or templates of its own. A change of method is a registry change, never a
release of the app.

### A new registry starts with samples

`ctmgr init` provisions a registry that works from the first minute:
`registry.toml` with namespaces and categories, a `GUIDE.md`, a skill, two
personas, a `basic-space` base template with one template extending it, the
`context-space` and `persona-review` skills those require, and a CI step that
runs `ctmgr check`. The samples are generic and fictional; a team edits or
deletes them as it makes the registry its own.

The samples live in the app's repository as `sample-registry/`, embedded in the
binary. The same folder is the fixture the test suite runs every verb against,
so what `init` provisions is always something that works.

### Taken from temper, and left there

Taken, because the problem is the same:

- **Discovery and setup.** `$CTMGR_DIR`, walk up, saved pointer, scan; `setup`
  picks what to use, `init` creates one.
- **Version stamp.** `registry.toml` records the lowest `ctmgr` version that can
  read it, so an older app says it is too old instead of failing on a field it
  does not know.
- **Scope decides the verb set.** Every kind exists at both scopes.
- **The real workload is the acceptance test.** The team's existing spaces (a
  client report, a standards corpus, a problem-understanding space and a persona
  library) must all be adoptable, and the template family must be able to produce spaces of their
  shape. Where the design cannot handle one, the design is wrong.
- **No silent skips, `--json` on every verb, `--llm`.**

Left, because the problem is different:

- **The per-kind drift matrix.** temper watches many kinds of state that many
  actors change behind its back. Here there is one kind of tracked state, files
  installed from a known version, and one actor that changes them on purpose:
  a person improving them. Drift is one decision, below, not a matrix.
- **The undo journal.** In a project, git is the undo. At machine scope the one
  thing worth protecting is local edits, and the rule for that is "never
  overwrite them", not a journal.
- **Auto-commit and auto-pull toggles for the folder.** Projects are the team's
  own repositories; ctmgr never commits in them. The registry is written only by
  `upload`, which commits and pushes as its whole job.
- **Checking for a newer app on every command.** See "Upgrading the app" below
  for what replaces it.

## Several registries

A person usually has more than one registry: a private one to work in, and the
company's to share from. They work like git remotes: one is the default, the way
`origin` is, and the others are named alongside it.

```sh
ctmgr registry add mine git@github.com:alice/context-registry.git
ctmgr registry add team git@github.com:acme/context-registry.git
ctmgr registry default mine          # where new things go unless told otherwise
ctmgr registry list
```

### Identity and names

- Each registry has a stable `id` in its `registry.toml`, written by `init`. The
  local name ("mine", "team") is personal, and the URL changes when the
  registry moves host; the id does neither. Locks and provenance record the id,
  plus the last known URL.
- An item's full name is `<registry>:<namespace>/<name>`, for example
  `team:energy/dso`. Shorter forms work when they are unambiguous across the
  configured registries, by the same rule as short names.
- Your namespace is set per registry (`alice` in the company registry, perhaps
  something else, or anything, in your own).
- Reading commands (`search`, `list`, `suggest`, `show`) cover every registry and
  label each result with its registry.
- The highest `min_ctmgr` across the registries applies.

### Where writes go

Like a git branch that tracks its upstream, an item remembers where it came
from:

| Writing | Goes to |
|---|---|
| An edit to an installed item | the registry it was installed from |
| A new item (`upload`, `fork`, `adopt`) | `--to`, else the project's standing rule, else the default registry |
| `copy`, `move` | the registry named in the command |

- A project's standing rule lives in its `ctmgr.toml` (`[upload] registry = "<id>"`),
  for a team that wants everything made in a project to go to the company
  registry. `--to` overrides it.
- With several registries and no default or standing rule, writes refuse without
  `--to`. Nothing guesses.
- Every write names its target in its output and in `--json`, so the person (or
  the agent reporting back) always sees where something went.

### Copy and move

Sharing is the workflow: build in your own registry, use it for a while, then
copy or move what turned out well to the company registry. It works the other
way too, for taking a company item into your own registry to specialise it.

- `ctmgr copy mine:alice/pr-review team` publishes it in your namespace in the
  target registry. Both lines continue independently.
- `ctmgr move mine:alice/pr-review team` does the same, then marks the source
  as moved. Your installed copies switch to the new location, and anyone else who
  installed the original is told on their next `update` and offered the switch.
  The source's history stays in git.
- The version number is kept, so `4` means the same content in both places.
  Provenance records the source by registry id, name and version; a private
  registry's URL is never written into a shared one.
- What the item requires must already be in the target under the same name,
  or the copy is refused with the list. `--with-requires` copies the missing
  ones first, into the same namespace as the item, and rewrites the item's
  `requires` to name the copies. Requirements are copied, never moved, even
  by `move`: other items in the source registry may still need them.

### Projects and private items

Using an item from a private registry in a project is the person's own choice
and responsibility. The files are committed, so colleagues' clones still work;
they just cannot update or restore those items. `status` labels such items, and
`ctmgr.toml` lists the registries a project uses, so a colleague who has access
is offered to add them.

`requires` stays within one registry: an item may only require items from its
own registry, because a shared item that needs a private one is broken for
everyone else.

### What agents are told

`--llm` and the `context-manager` skill say plainly:

- there may be more than one registry, and the default is not automatically
  right for a given item. Before uploading, copying or moving, say which
  registry it will go to, unless the person has set a default or the project a
  standing rule;
- building in a private registry and then copying or moving to the shared one
  is a normal, intended workflow, and worth suggesting when a private item has
  proved itself.

## Kinds

Every item has exactly one kind. The kind decides the manifest file, the checks,
where it lands and how it upgrades. Adding a kind later means adding a column
here and a row in the code's kind table, not new commands.

| | Skill | Persona | Space template |
|---|---|---|---|
| Answers | *how* to do a task | *who* looks at the work | *what shape* a project has |
| Example | `pipeline-phase`, `marked-diff` | `energy/dso` | `acme/basic-space` |
| Manifest | `SKILL.md` | `PERSONA.md` | `SPACE.toml` + `files/` |
| Registry path | `skills/<ns>/<name>/` | `personas/<ns>/<name>/` | `spaces/<ns>/<name>/` |
| Default scope | machine | project | used to create a project |
| Lands in | `.agents/skills/` + agent folders | `.agents/personas/` + rendered subagents | a new repository |
| Upgrade | replaced | replaced | managed files replaced, the rest by migration brief |

The kind is stated twice, by the registry folder and by the manifest file name,
and `ctmgr check` refuses a registry where they disagree.

Names are unique within a namespace across all kinds, so `install energy/dso`
never needs a kind. `--kind` exists as a filter for `search` and `list`.

### Categories

Namespaces say who owns an item. Categories say what it is for, so the skills
that carry a space's method do not get mixed up with the skills people share for
general use.

- `metadata.category` in the manifest, one per item.
- `registry.toml` declares the categories with a line of description each, and
  `ctmgr check` refuses an unknown one. Starting set: `general` (the default) and
  `space`, for skills and personas that space templates require.
- `search` and `list` group by category; `--category` filters.

Installed skills stay flat (`.agents/skills/<name>/`), because agents only look
one level deep. The lock records each item's category and why it is there
(required by the space template, or added by hand), and `ctmgr status` groups
by that.

## Scopes

The rule: **on the machine, links; in a project, real files.** Either can be
overridden (`--copy` on the machine, `--link` in a project), and both overrides
have a narrow use.

### Machine: a versioned store and links

Installed versions live in a store, the way Homebrew's Cellar works:

```
~/.local/share/ctmgr/store/<ns>/<name>/<version>/   # the files, one folder per version
~/.agents/skills/<name>    -> store/<ns>/<name>/<version>
~/.agents/personas/<name>  -> store/<ns>/<name>/<version>
~/.claude/skills/<name>    -> ~/.agents/skills/<name>   # each tool that does not read ~/.agents
```

Why links on the machine:

- **One copy per machine.** Every agent tool sees the same files, and an edit
  made through any of them lands in one place, where the hash check finds it.
- **Updates and rollbacks are a link swap.** `update` writes the new version
  beside the old one and moves the link; going back to 1.2 is moving it back,
  with no download. A half-written update is never visible.
- **Pins are free.** A pinned item's link simply is not moved.
- `ctmgr cleanup` removes versions nothing links to, as `brew cleanup` does.

Linking straight into the registry clone instead was considered and rejected:
the clone has one checkout, so a fetch would change installed skills under the
agents and pins would be impossible.

`--copy` installs real files into each tool's folder, for a tool that does not
follow symlinks.

What is installed is recorded in `~/.local/state/ctmgr/installed.toml`.

### Project

A project is any directory tree with a `ctmgr.toml` at its root (found by
walking up from the current directory).

```
ctmgr.toml        # what the project wants: space template, required items and pins
ctmgr.lock        # what it got: exact versions, commits, content hashes
.agents/skills/      # project skills
.agents/personas/    # project personas
.claude/agents/ ...  # subagent files rendered from personas, per agent tool
```

Why real files in a project: a project travels. It is cloned onto other
machines, opened by cloud agents and CI, and read by colleagues who may not have
ctmgr. A link to `~/.local/share/ctmgr/store` exists only on the machine that
made it, so in a project the files themselves are committed.

Inside the repository, links are fine, because a relative link survives a clone
the same way `CLAUDE.md -> AGENTS.md` does. So there is one real copy per item
in `.agents/`, and a tool folder that needs the same format gets a relative
link to it (`.claude/skills/<name> -> ../../.agents/skills/<name>`). Subagent
files are a different format per tool, so they are rendered, not linked.

`--link` links a project item to a working copy on this machine, for someone
developing a skill and trying it in a real project. The lock records it as
local only, and `status` and `check` warn that the project does not work on
other machines until it is installed for real.

- `ctmgr install` with no arguments, inside a project, installs exactly what
  the lock says. A colleague who clones the project runs that once.
- Installed files are committed to the project. Colleagues without
  ctmgr, agents in CI and private-model setups then get them from a plain
  clone; the lock's hashes detect hand edits.
- A project item shadows a machine item with the same name. `ctmgr status`
  warns when the two differ in version.
- Commands pick the scope from the kind's default. `--project` and `--global`
  override it.

## Drift: local edits are improvements

Drift in temper is a machine wandering from its spec, and the spec is right.
Here it runs the other way. A skill or persona that someone edited after
installing it is, most of the time, a skill getting better through use, which is
the whole reason the tool exists. So drift is not something to correct; it is
the moment an improvement either reaches the team or stays on one laptop.

### What is tracked

Every installed item records its base: full name, version, commit, and a hash of
its files (in `ctmgr.lock` for a project, in the state file for the machine).
Comparing the hash with the files on disk shows a local edit without network
access. Comparing the version with the registry shows that others have moved
on. Managed files of a space are tracked the same way.

That gives four states per item:

| | Registry unchanged | Registry has a newer version |
|---|---|---|
| **Not edited** | current | `update` takes it |
| **Edited** | an improvement waiting for a decision | the same, plus a merge |

### The decision for an edited item

`ctmgr status` lists edited items with their diff against the base. For each,
the person (or their agent) picks one:

| Choice | Command | When |
|---|---|---|
| **Publish** | `upload` | the edit improves the item for everyone. It becomes the next version, and every other project and machine sees an update |
| **Fork** | `fork <name> <new-name>` | the edit specialises it for this project or domain: a client project's DSO who knows water utilities. A new item, recorded as derived from the original version |
| **Keep** | nothing | not decided yet. `update` skips the item and says why, `status` keeps listing it |
| **Detach** | `detach` | the item becomes the project's own file, no longer tracked |
| **Discard** | `install --discard` | the edit was a mistake. The edited copy is saved under the state directory first |

Publish and fork are the two that matter, and telling them apart is the real
judgement: an improvement belongs to everyone, a specialisation belongs to a
project. A persona edited inside a project is more often a specialisation; a
skill edited at machine scope is more often an improvement. `status` shows the
diff to make that call, and nothing is ever published without someone choosing
to.

### When both sides moved

An edit made against 1.2 while the registry reached 1.4 cannot simply be
uploaded: that would throw away 1.3 and 1.4. `upload` refuses and points to
`merge`.

`ctmgr merge <name>` has all three versions, the base from its tag, the local
files, and the latest, and runs a three-way merge per file. Markdown edits in
different sections usually merge cleanly. Conflicts are left marked in the
files with a brief for the agent, as in a space upgrade, and the item stays in
"edited" until the person is satisfied. Then `upload` publishes the merged
result on top of 1.4.

### Following an original

A forked item remembers what it came from (`derived_from = "energy/dso@2"`).
When the original moves on, `status` says so, and `merge` offers the same
three-way merge from 1.2 to the original's latest into the fork. Improvements to
the general DSO then keep reaching the project's DSO, without the project's changes going
back up.

### Things that are not from the registry

Skills and personas in an agent's folders that ctmgr did not install are listed
once by `status` as "not from the registry", with `adopt` to upload and track
them, and `ignore` to stop listing them. This is how good work that was never
shared gets found, and how a machine or project with years of hand-made skills
joins without starting over.

### Housekeeping

The rest is mechanical and has one obvious answer each: an item in the lock but
missing on disk is restored by `install`; a real `CLAUDE.md` is fixed as
described under Spaces.

### Space-managed files

A managed file of a space that was edited locally gets the same choices: publish
the change as a new template version, keep it, or detach the file so it becomes
owned by the project. Fork is the template's own `extends`.

## Choosing items: help for agents

With more than a handful of items, the hard part is not installing them but
knowing which one fits. An agent asked "review this as the grid operator" or "is
there something for writing meeting articles?" needs to find the right item, and
to tell a skill from a persona.

### The distinction, stated once

- A **skill** is a procedure the agent follows: "do X".
- A **persona** is a perspective the agent takes, or a subagent it consults:
  "what would Y think", "review this as Y".

`ctmgr --llm` and the authoring guide both say this. The word **persona** is
used throughout, never "agent", because "agent" already means the AI tool
itself and, in most tools, a subagent with its own tools and model.

### `ctmgr suggest`

`ctmgr suggest "<what the user wants>"` ranks items from the registry and the
current project against the request and returns the best few, grouped as skills
and personas, each with its description, its `use_when` and `not_for` lines,
whether and where it is installed, and the words that matched.

- It ranks with plain text search over names, descriptions and headings. No
  model is called: the agent asking is the model, and it makes the final choice
  from a short, well-described list.
- `--json` is the main form; the human form is for browsing.
- `ctmgr compare <a> <b>` shows two items side by side, for when two look alike.

### Descriptions that separate items

Search can only be as good as the descriptions. So every item can carry two
optional lines in its frontmatter metadata, `use_when` and `not_for`, and the
authoring guide asks for them whenever a similar item exists. `ctmgr check`
warns when two items in the registry have descriptions so alike that an agent
could not tell them apart.

### The way in

The sample registry includes a `context-manager` skill, which triggers on
requests like "is there a skill or persona for this" and teaches the agent to
run `ctmgr suggest`, then install what fits with the user's approval. A space's
`AGENTS.md` mentions it as well.

## Dependencies

Any item may declare `requires`: other items, following their latest version,
or pinned with `@<version>` as in `install`. A space template lists them in
`SPACE.toml`; a skill or persona in its frontmatter:

```yaml
metadata:
  requires: acme/pipeline-phase, acme/persona-review@2, energy/dso, energy/tso
```

A skill is prose an agent reads, so nothing links against a requirement and
nothing fails when one is missing: the agent just never finds the skill it was
told to use. ctmgr's part is presence. It installs what an item requires beside
it and keeps it there while something needs it; the item's text still says
when to use it.

- **One string, not a list.** The Agent Skills spec makes `metadata` a map of
  strings, and other tools read these files too. ctmgr reads a YAML list as
  well, but writes a string.
- **Same registry.** A shared item that needs a private one is broken for
  everyone else, so an entry names a namespace and a name, never a registry.
  `upload` refuses an entry the target registry has not published.
- **Same scope.** Requirements install into the scope of the item that needs
  them. A machine copy does not count for a project item: project files are
  committed, and a colleague's clone has to work.
- **One version per name per scope, no solver.** An unpinned entry is met by
  whatever is installed. Two different pins, or a pin against the user's own,
  are refused before anything changes, naming both items. The registry is small
  and owned by one team; a clash is a conversation, not a search problem.
  Versions are a counter and a change of purpose is a new item, so pins are
  rare.
- **Who asked is recorded.** An item installed for another has
  `reason = "required"` and `required_by`. Asking for it by name makes it the
  scope's own, so it stays when its dependents go.
- **Removal follows.** `uninstall` refuses to remove an item that something
  installed still requires. Removing an item, or an `update` that drops a
  requirement, removes what nothing needs any more. That is an explicit
  command, so it keeps "installed means stable". An edited requirement is never
  removed this way; it becomes the scope's own.
- **Local edits count.** `update` reads what the installed files declare, so a
  requirement added by a local edit is installed too.
- **Older apps.** The first skill or persona with `requires` raises the
  registry's `min_ctmgr`, so an older app asks for an upgrade instead of
  installing items without what they need.

Left out on purpose: optional ("works better with") requirements, which
`use_when` and `not_for` already cover; requirements on the environment (a CLI
tool), which the Agent Skills `compatibility` field covers; and rendering a
persona's requirements into one agent's subagent format, which would break
agent-neutrality.

## Personas

### Format

`PERSONA.md`, Markdown with frontmatter:

```markdown
---
name: dso
description: Distribution System Operator. Reviews from a local-grid, infrastructure-first view.
metadata:
  version: 3
  domain: energy
  language: en
---

# DSO, Distribution System Operator

## Identity
...
```

The body is the persona. The authoring guide recommends the shape the team's
personas already use (Identity, Core mandate, Primary interests, Pressures and
constraints, What you advocate for, What you are critical of, How to engage),
without enforcing it.

### Where they land

There is no cross-tool standard for personas. Skills converged on `SKILL.md` and
`.agents/skills/`; subagents did not converge at all, and every tool has its own
folder and format:

| Agent tool | Rendered as |
|---|---|
| Claude Code | `.claude/agents/<name>.md` |
| OpenCode | `.opencode/agents/<name>.md`, `mode: subagent` |
| Codex | `.codex/agents/<name>.toml`, body as `developer_instructions` |
| GitHub Copilot | `.github/agents/<name>.agent.md` |

So the persona itself is stored once, tool-neutral, in `.agents/personas/<name>/`,
mirroring `.agents/skills/`. For each detected tool that supports subagents,
ctmgr renders a subagent file from it, marked as generated with the persona's
name and version, so nobody edits the copy. Paths above are checked against each
tool's docs when the renderer is built.

Rendering is on by default, because the way people use a persona is by name:
"@dso, review section 5", "have the TSO comment on this". That only works when
the tool knows the persona as a subagent. `--no-subagents` skips it.

Personas install per project by default, which is the common case. `--global`
installs one for every project on the machine: `~/.agents/personas/`, rendered
into each tool's user folder (`~/.claude/agents/`, `~/.config/opencode/agents/`,
`~/.codex/agents/`, `~/.copilot/agents/`).

Personas are written in English by default. `metadata.language: da` marks a
Danish one. A persona that exists in both languages is two items (`dso` and
`dso-da`).

Why not a visible `agents/` folder, as some projects use: "agent" already means a subagent
with tools and a model in every harness, and `AGENTS.md` is something else
again. A visible folder also reads as content the project owns, while installed
personas are managed by ctmgr and replaced on update. A project can still
keep its own hand-written personas wherever it likes, and publish one with
`ctmgr upload ./agents/dso.md --kind persona`.

### How they are used

Through a skill, not through the app. A `persona-review` skill in the registry
knows where installed personas live and runs a panel ("review this section as
the DSO, the TSO and the BRP"). A space template that needs reviews requires it.

## Spaces

### What the existing spaces have in common

Four repositories show the range:

| | Client report | Standards corpus | Problem understanding | Persona library |
|---|---|---|---|---|
| Purpose | a report for a client | a generated corpus of standards | understanding a problem before building | a persona library |
| Raw input | `source/` | `sources/` | `sources/` | `topics/` |
| Personal work | `temp/<name>/` | | `temp/<initials>/` | |
| Distilled | `context/` | `context/` (generated, OKF) | `context/` (OKF, with trust levels) | |
| Deliverable | `content/`, `releases/` | `docs/`, `export/` | | `agents/` |
| Record | `context/møder/STATUS.md` | `internal/` | `internal/` | `TASKS.md` |
| Tooling | `content/tools/` | `_build/` | `tools/` | |

The shared core is the pipeline the method describes (source to temp to context
to content), governing agent instructions, READMEs that bind
the agent per folder, and an `internal/` record. The differences are in the
deliverable and in how `context/` is produced. They also show drift that a base
template would remove: `source/` against `sources/`, `STATUS.md` against
`internal/`, a real `CLAUDE.md` that leaves every other agent without the rules,
and the same 21 energy personas copied byte for byte into both the report and
the persona library.

### Templates extend templates

So templates form a small family instead of one per project:

- `basic-space`, the base: `sources/`, `temp/<person>/`, `context/` as an OKF
  bundle, `internal/`, `AGENTS.md` with `CLAUDE.md` as a symlink to it, and the
  `context-space` skill.
- `report-space` extends it with `content/`, `releases/`, a report template and
  the marked-diff skill (the client report).
- `corpus-space` extends it with a `_build/` pipeline that generates `context/`,
  and a browsable `docs/` (the standards corpus).
- A space for understanding a problem is close to the base plus
  provenance and trust levels, and may simply be the base.

`extends = "acme/basic-space"` in `SPACE.toml`. Files overlay the base,
`requires` and `managed` are merged. When the base gets a new version, every
space built on it sees an upgrade.

### The methodology belongs in skills

Today the method lives in each project's `CLAUDE.md` and READMEs: where to
write, `mv` not `cp`, never touch someone else's `temp/`, how material moves
through the pipeline. One project has already started moving parts of it into
a `pipeline-phase` skill.

Moving it into skills the template requires (`context-space`, `pipeline-phase`,
`persona-review`) makes them managed and versioned. A change to the method then
reaches every space through `ctmgr update`, and the owned files shrink to
what is truly project-specific: what the project is, who is on it, where it
stands. The less the owned files say, the smaller every migration brief gets.

This is the method's own split, machinery against content: machinery becomes
skills and managed files, content stays owned.

### Agent instructions: one file, `AGENTS.md`

`AGENTS.md` holds a space's agent instructions. `CLAUDE.md` is always a symlink
to it, never a file of its own: the team uses more than one agent, and a real
`CLAUDE.md` silently leaves the others without the rules. The same goes for any
other agent's instruction file a project wants (`GEMINI.md`, for example).

- `space new` creates the symlink.
- A `CLAUDE.md` with no `AGENTS.md` beside it is renamed to `AGENTS.md` and
  linked back, without asking, by any command that writes to the project
  (`space adopt`, `install`, `update`, `fix`). It says that it did so. Git keeps
  the history across the rename.
- Both files present with the same content: the same, `CLAUDE.md` becomes the
  link.
- Both present with different content: merging is judgement, so `ctmgr fix`
  writes a brief for the agent, the same way upgrades do, and `status` reports it
  until it is done.

### Template

The registry holds the templates; the app ships none. Templates differ too much
between kinds of work for one built into the binary to be useful.

```
spaces/acme/basic-space/
  SPACE.toml
  files/                 # the tree written into a new project
  migrations/
    2.md                 # what changed in version 2 and what a space must do
```

`SPACE.toml` holds the name, description, variables to ask for (project name,
the people who get a `temp/<name>/` folder), `requires`, and the `managed` list.

### Two layers

- **Managed files** are the ones listed under `managed` in `SPACE.toml`: shared
  conventions, tooling scripts, anything the template keeps owning. ctmgr
  replaces them on upgrade. If one was edited locally (its hash no longer
  matches the lock), the upgrade stops and shows the diff, unless `--force`.
- **Owned files** are everything else: `AGENTS.md`, `README.md` files, the
  folder layout, starter documents. They are written once and belong to the
  project from then on. ctmgr never rewrites them.

### Creating

`ctmgr space new acme/basic-space ./new-project` renders `files/` with the
variables, installs the template's `requires` into the new project, and writes
`ctmgr.toml` and `ctmgr.lock`:

```toml
[space]
template = "acme/basic-space"
version = "3"
```

`ctmgr space adopt <template>` does the same for an existing repository
without overwriting any file: it records the template and version, installs
the required items, and reports how far the project is from it;
`--add-missing` also writes the template files the repository lacks.

### Upgrading

Owned files cannot be upgraded mechanically: every space has diverged from its
template on purpose. They are upgraded the way a person would do it, by reading
what changed and applying it with judgement. ctmgr prepares that work; an
agent does it; a human reviews the git diff.

`ctmgr space upgrade [--to <version>]`:

1. Requires a clean git worktree. The project's git history is the undo.
2. Upgrades required items and managed files mechanically.
3. Writes a migration brief to `.ctmgr/upgrade/<from>-to-<to>/`:
   - `BRIEF.md`: instructions for the agent, including the rules that hold in
     every space (never touch `source/`, ask before deleting, finish with
     `ctmgr space upgrade --done`);
   - the `migrations/*.md` notes of every version in between, in order;
   - `template.diff`: the git diff of the template between the two tags;
   - `template/`: the new template rendered with this project's variables, for
     reference.
4. Records the upgrade as pending in `ctmgr.toml`. `ctmgr status` and
   `ctmgr --llm` both show it, so any agent opening the project sees it.
5. The user tells their agent to carry out the brief, then reviews the diff.
   `ctmgr space upgrade --done` records the new version and removes the
   brief. `--abort` discards it.

ctmgr never calls a model itself. Everyone uses their own agent, local or
cloud, which keeps private data where it already is.

A template version that changes what spaces must do should come with
`migrations/<version>.md`; `upload` says when one is missing, and the brief
then has only the template diff for that version.

## Versions and upgrade paths

| What | Version | Upgraded by | When it is ahead |
|---|---|---|---|
| App | semver, CI | Homebrew or `install.sh` | n/a |
| Registry layout | `format` and `min_ctmgr` in `registry.toml` | `ctmgr check` names what to change | an older app stops and offers the upgrade (see above) |
| Skill, persona | counter tag (`name@3`) | `update`, replaced; pins respected | n/a |
| Space template | counter tag | `space upgrade`: managed files replaced, owned files by brief | n/a |

Items use a counter, not semver: nothing compiles against a skill, so there is
no compatibility to signal. An item that would start doing something else is a
new item (`fork`). The app itself keeps semver, because scripts depend on its
commands and output.
| Project files | format stamp in `ctmgr.toml` and `ctmgr.lock` | self-healed on load (CLI guidelines) | an older app refuses: "upgrade ctmgr" |

## Upgrading the app

There are two different signals, and they need different handling:

1. **The app is too old for the registry.** It cannot work correctly, so this
   must stop the command.
2. **A newer app exists.** Nice to know, never urgent.

Both come from the registry, which is fetched anyway on its own interval, so
neither costs a network call of its own:

```toml
# registry.toml
min_ctmgr = "1.3.0"           # lowest version that can read this registry; written by ctmgr
recommended_ctmgr = "1.5.0"   # set by the registry's maintainers when they want people to move
```

Asking GitHub or Homebrew for the latest release on every command was rejected:
it costs a round trip per command, ties the app to one host, and nags about
releases the team has not adopted. The team decides when to nudge, by setting
`recommended_ctmgr`.

**Too old:** the command stops.

- In a terminal it asks `ctmgr 1.2.0 is too old for this registry (needs
  1.3.0). Upgrade now? [Y/n]`. Enter or yes runs the upgrade for the way it was
  installed (`brew upgrade context-manager`, or the install script) and then re-runs the
  original command.
- With `--json` or outside a terminal it never asks; it fails with the upgrade
  command.
- The `update_auto` setting (default off) skips the question and upgrades
  directly. It applies only here, where the alternative is a command that cannot
  run, so the delay of an upgrade is never spent on a command that would have
  worked.

**Older than recommended:** one line on stderr, at most once a day, only in a
terminal: `ctmgr 1.5.0 is recommended for this registry: brew upgrade context-manager`.
Never a question and never an automatic upgrade, because Homebrew's upgrade
runs `brew update` first and can take a minute, which is too much to spend
uninvited in the middle of other work.

## Command map

| Area | Commands |
|---|---|
| Machine | `setup`, `configure` |
| Finding | `search`, `list`, `show`, `versions`, `suggest`, `compare` |
| Items | `install`, `uninstall`, `update`, `pin`, `unpin`, `cleanup` |
| Local edits | `status`, `upload`, `fork`, `merge`, `detach`, `adopt`, `ignore`, `install --discard` |
| Project | `install` (no arguments: restore from lock), `status`, `fix` |
| Spaces | `space new`, `space adopt`, `space upgrade`, `space status` |
| Authoring | `new <kind> <name>`, `guide [registry]`, `upload` |
| Registry | `init`, `check`, `namespace create`, `namespace add-owner`, `registry add/remove/list/default`, `copy`, `move` |
