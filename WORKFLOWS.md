# WORKFLOWS.md

How Context Manager is used: who does what, when, and why. `SPEC.md` says what
the files look like; this file says what you run and what happens. It is
compiled into `ctmgr --llm`, so an agent can drive ctmgr for someone, not just
read about it.

## The idea in one page

A team keeps the context its agents work with in git: **skills** (how to do a
task), **personas** (a point of view to review from, like a security reviewer
or a grid operator) and **space templates** (the starting layout of a project
repository, with the skills and personas it needs). ctmgr is the engine that
moves these between the people and the projects that use them. It ships no
content of its own.

- A **registry** is a git repository holding items, one folder each, versioned
  by git tags. A person usually has two: their own private registry and the
  company's. Like git remotes, one is the default.
- An item is **installed** either for the **machine** (every project, every
  agent tool on this computer) or into a **project** (real files committed with
  the repository, so a colleague, a CI job or a local model gets them from a
  plain clone).
- Items get better through use. Editing an installed item is not drift to be
  corrected; it is an improvement that either reaches the team or stays on one
  laptop. ctmgr's job is to notice it and make sharing one command.

The life of an item:

```
write or adopt  ->  upload  ->  install  ->  use and edit  ->  upload again
   (yours)           (1)       (anyone)     (status shows it)      (2)
                                                  |
                       copy to the company registry when it has proved itself
```

`ctmgr status` is the hub. Run it, read what it says, run the command it names.

## Words

| Word | Means |
|---|---|
| item | a skill, a persona or a space template |
| registry | a git repository of items; named locally (`company`, `mine`), identified by an `id` in its `registry.toml` |
| namespace | the first part of an item's name, `team/pr-review`; owned by people, who alone can publish into it |
| upload, publish | the same act: put a new version of an item into a registry (`ctmgr upload`) |
| share | publish to a registry other people use, or `copy` an item there |
| scope | where an item is installed: the machine, or a project |
| version | a counter: every upload is the next number, `1`, `2`, `3` |
| pinned | frozen at one version (`name@3`, or `ctmgr pin`); `update` leaves it alone. Without a pin an item follows the latest |
| edited | an installed item whose files differ from the version installed |

Commands that take an item (`install`, `show`, `update`, ...) take its name,
never a path. `upload` and `adopt` also take a folder path.

Names can be short when they are unambiguous: `pr-review`, `team/pr-review` and
`company:team/pr-review@2` (pinned at 2) all work. When two registries hold the same item
(after a `copy`, say), ctmgr lists both and asks for the long form.

## Tasks

| The user says | Section |
|---|---|
| "set this up on my machine" | 1 |
| "is there a skill / persona for ...?" | 2 |
| "this project should have ..." | 3 |
| "a colleague cloned the project" | 3 |
| "I'm on a new machine and have a project that uses ctmgr" | 1, then 3 |
| "share this skill I made" / "I have a hand-made skill" | 4 |
| "I improved this skill" / status says `edited` | 5 |
| "update everything" / "go back to the old version" | 6 |
| "this is good enough for the company now" | 7 |
| "start a new report / study / project space" | 8 |
| "put this existing repo under a template" | 9 |
| "the template has a new version" | 10 |
| "make a template" | 11 |
| "let Kim publish in our namespace" / "not an owner of namespace" | 12, and 5 |
| "fail CI when the agent setup is outdated" | `--json` and exit codes, at the end |
| "start a registry for the team" | 12 |
| what a status means | Reading `status`, at the end |

## Who drives it

**People** run ctmgr directly when they want to: it has short commands, asks
before anything it cannot undo, and prints where every write went.

**Agents** drive it more often. Tell your agent "use ctmgr" and it reads
`ctmgr --llm`. The sample registry also ships a `context-manager` skill that
triggers on "is there a skill or persona for this" and teaches the same rules.
When an agent operates ctmgr for someone:

1. Use `--json` on every command, and read `ctmgr suggest "<task>" --json`
   before proposing anything.
2. Propose, then wait for a yes before `install`, `upload`, `copy`, `move`,
   `adopt` or `fork`. Say which registry and which scope.
3. With several registries, never guess where a write goes. Pass `--to` when
   the person named one; otherwise ask.
4. Report the target registry and version that ctmgr printed.
5. Never edit generated subagent files (they say so in their first lines); edit
   the persona.
6. During a space upgrade, follow `BRIEF.md`, never touch `sources/`, ask before
   deleting the person's content, and finish with `ctmgr space upgrade --done`.
   When a migration note depends on something you cannot tell from the files
   ("if the report is still open"), ask the person.

ctmgr never calls a model. Where judgement is needed (merging instructions,
migrating a space) it writes a brief and leaves the work to the person's own
agent, local or hosted.

**ctmgr never commits in a project.** Every command that changes a project
(`install`, `update`, `uninstall`, `space new`, `space upgrade`, `fix`, and
anything that writes the AGENTS.md rule) leaves the changes in the worktree.
Review them and commit, so colleagues get the same state; `space upgrade` needs
a clean worktree to start. Registries are different: there ctmgr commits and
pushes itself.

---

## 1. Set up a machine

**When:** a new colleague, a new laptop, or the first time you use ctmgr.

```sh
curl -fsSL https://raw.githubusercontent.com/jakobhviid/context-manager/main/install.sh | sh
# or: brew install jakobhviid/tap/context-manager
ctmgr setup
```

`setup` finds your registry: the `CTMGR_REGISTRY` variable, then registry
checkouts in your development folders, then likely names (`context-registry`,
`skills`, `agent-skills`) under the owners of repositories you already have. It
asks which one in a terminal, clones it, and makes it the default. Git does the
authentication, with your own keys, against any host.

A second registry is added by name:

```sh
ctmgr registry add company git@github.com:acme/context-registry.git
ctmgr registry default mine        # where your new items go
ctmgr registry list                # * marks the default
```

Settings are few and rarely touched:

```sh
ctmgr configure keys               # what exists, with defaults
ctmgr configure set agents claude-code,codex   # instead of every detected tool
ctmgr configure set link copy      # copy instead of symlink on this machine
ctmgr configure set fetch_interval 1h
```

ctmgr fetches a registry when its clone is older than `fetch_interval` (10
minutes by default), so commands stay fast and work offline with the last copy.
`--refresh` fetches now; `--offline` never fetches.

## 2. Find and use what the team has

**When:** "is there a skill for writing release notes?", "who could review this
from a security angle?", or an agent starting a task that someone has likely
solved before.

```sh
ctmgr suggest "write release notes from merged pull requests"
ctmgr search changelog --kind skill       # plain search, for browsing
ctmgr compare release-notes changelog     # two look alike: read use_when / not_for
ctmgr show team/release-notes             # the full text and its versions
ctmgr install release-notes
```

`suggest` ranks skills, personas and space templates by name, description,
`use_when` lines and headings, and says which are installed where. It is plain
text search; the agent asking is the one that judges the short list. When
nothing fits, that is a signal to write a skill (use case 4).

Skills install for the machine by default and appear in every agent tool ctmgr
detects (Claude Code, Codex, OpenCode, Cursor, Copilot, Gemini CLI and the
others that read `SKILL.md`). Most tools read `~/.agents/skills`; the rest get
a link. `ctmgr list --installed` shows what you have.

## 3. Give a project what it needs

**When:** a repository should carry its own skills and personas, so that
everyone working in it, and every agent, sees the same ones.

```sh
cd my-project
ctmgr install security-reviewer           # personas go into the project by default
ctmgr install release-notes --project     # skills need --project
ctmgr install pr-review --project --reason "our review checklist"
git add -A && git commit -m "Add the context this project uses"
```

The files land in `.agents/skills/<name>/` and `.agents/personas/<name>/`, with
relative links for tools that look elsewhere, and are recorded in `ctmgr.toml`
and `ctmgr.lock`. Personas are also rendered as subagents for the tools that
have them (`.claude/agents/`, `.codex/agents/`, `.opencode/agents/`,
`.github/agents/`), which is what makes "have the security reviewer look at
section 3" work. The `persona-review` skill runs a review through several
personas and keeps their disagreements visible.

An item can require others (`ctmgr show` lists them). Installing it installs
them too, into the same scope, and `status` marks each `[required by ...]`.
They stay while something needs them: `uninstall` refuses to remove one that is
still required, and removing the item that needed it removes them as well,
unless you asked for them by name or edited them. `update` installs what a new
version adds and removes what it drops.

A colleague who clones the project already has the files. If something is
missing (a deleted folder, a sparse checkout), one command restores exactly
what the lock lists:

```sh
ctmgr install
```

A colleague's first `ctmgr install` on a machine that lacks the project's
registry offers to add it, from the URL the project records in `ctmgr.toml`.
Outside a terminal it prints the `ctmgr registry add <name> <url>` command to
run instead; the name is only a local label, so any name works, and
`ctmgr setup --url <url>` does the same and makes it the default on a machine
with no registries yet. Then `ctmgr install` again.

Any command that writes to a project also applies the instruction-file rule:
`AGENTS.md` is the one instruction file, and `CLAUDE.md` is a symlink to it,
because the team uses several agent tools and a real `CLAUDE.md` leaves all but
one of them without the project's rules. A lone `CLAUDE.md` is renamed and
linked automatically (git then shows `CLAUDE.md` as a type change and
`AGENTS.md` as new). If both exist with different content, `ctmgr fix` writes a
merge brief for an agent instead of choosing.

## 4. Share something you made

**When:** you wrote a skill or persona that works, or you have hand-made ones
in your agent's folders from before ctmgr.

A new item:

```sh
ctmgr guide                        # the registry's authoring rules
ctmgr new skill release-notes      # a folder with a SKILL.md to fill in
# write it, try it, then:
ctmgr upload ./release-notes       # version 1, in your namespace, in your default registry
```

An existing one, made by hand in an agent's folder:

```sh
ctmgr status                       # lists it as "not from a registry"
ctmgr adopt dba-search --to mine   # publish it, then install it from the registry
ctmgr ignore old-experiment        # or stop listing it
```

Without `--to`, `upload` and `adopt` publish a new item to the **default
registry**, and that is often the company's. When the user says "keep it to
myself", "private" or "not yet for the team", pass `--to` their own registry;
`ctmgr registry list` shows which is which (`*` marks the default).

`adopt` keeps a copy of the original under ctmgr's state folder before it
replaces the folder with the installed version, so nothing is lost. The
installed copy goes back where the original was: a skill adopted from a
project's `.claude/skills/` comes back at project scope, in `.agents/skills/`
with a link from `.claude/skills/`, so git shows the old file as deleted and
the new one as added. To have it on the whole machine too, `ctmgr install
<name> --global`.

Your namespace is the local part of your git email unless the registry is
configured otherwise; a registry refuses uploads to namespaces you do not own
(a registry made by `ctmgr init` has an open `team` namespace and one owned by
you). A first upload is `1`. `upload` refuses an item whose
description is still the placeholder `ctmgr new` wrote.

Registry commands differ in one flag: those that publish into a registry
(`upload`, `adopt`, `fork`, `copy`, `move`) take `--to`; those that change a
registry's settings (`namespace create`, `namespace add-owner`) take
`--registry`.
Write good `description`, `use_when` and `not_for` lines: they are what
`suggest` and every agent choose by.

When a skill only works with another skill or a persona, say so in its
frontmatter, and in its text say when to use it:

```yaml
metadata:
  requires: team/security-reviewer, team/plain-reader@2
```

Entries name a namespace and a name in the same registry; `@2` pins a version,
which is rarely needed. Everyone who installs the skill then gets them too.
Publish what it requires first: `upload` refuses a requirement the registry
has not published, and `ctmgr check` warns when the text never names one.

## 5. Improve an installed item (the core loop)

**When:** you used a skill and fixed it, extended a persona, or an agent edited
one while working. This is the habit that makes the registry better over time.

```sh
ctmgr status
```

```
  machine  skill    company:team/pr-review        4        edited
edited: `ctmgr upload <name>` shares it, `fork` publishes it separately, ...
```

**Where to edit.** Edit the installed files where the agent tools read them:
`~/.agents/skills/<name>/` (or the tool's own folder, which links there) on the
machine, `.agents/skills/<name>/` and `.agents/personas/<name>/` in a project.
On the machine that folder is a link into ctmgr's store, so the edit lands in
the stored copy of that version; ctmgr knows the published content by its hash,
treats that copy as edited, and never hands it out as the published version
again (installing that version later restores the published files and keeps
the edited copy aside). Never edit generated subagent files; edit the persona.
The subagent files (`.claude/agents/<name>.md` and the like) are rendered from
the persona, so after editing it they lag behind: `status` says so, and
`ctmgr fix` renders them again.

Then pick one:

| You want | Run | What happens |
|---|---|---|
| everyone to get the improvement | `ctmgr upload pr-review -m "what changed"` | the next version in the registry it came from |
| a different item, because it now serves another purpose | `ctmgr fork pr-review pr-review-strict` | published as a new item that records `derived_from`; you switch to it |
| the registry's newer version, without losing your edit | `ctmgr merge pr-review` | three-way merge; conflicts are marked in the files; when the newer version already is your edit (you published it from a copy), it simply switches to it |
| to keep it to yourself | `ctmgr detach pr-review` | the files become yours; ctmgr stops tracking them |
| to throw the edit away | `ctmgr install pr-review --discard` | the registry version comes back; a copy of yours is kept |

Versions are a counter: every upload is the next number, and there is no
patch, minor or major to choose. Say what changed with `-m`; `ctmgr versions`
shows it. Everyone who has not pinned the item gets the new version on their
next `update`. When an item would start doing something else, it is a new item
(`fork`), not a new version.

After `upload`, your installed copy is the new version and `status` shows it
`current`. This holds with or without `--to`, as long as the target is the
registry the item came from. `upload` writes the new `metadata.version` into
the item's manifest, in the installed files too. Publishing a folder instead
(`ctmgr upload ./pr-review`, a copy you keep elsewhere) leaves the installed
copy as it was; if it holds the same edit, `ctmgr merge pr-review` switches it
to the new version. A bare name that is also a folder where you stand is
refused until you say which: `./pr-review` or `team/pr-review`.

An installed item keeps its own namespace when you upload it. If you do not
own that namespace (a colleague's `team/` item, say), `upload` refuses and
names the owners. Then either an owner adds you
(`ctmgr namespace add-owner team kim@example.com --registry company`) and you
upload again, or you publish your version as a separate item
(`ctmgr fork pr-review pr-review-kim`). Do not pick for the user; ask which
they want.

To get the registry version back after `detach`, `ctmgr install <name>
--discard`: the detached files are set aside (a copy is kept) and the
registry version is installed in their place.

`upload` refuses when someone published a newer version since you installed
yours, and names `merge`: publishing over it would silently drop their work.
`--overwrite` replaces the latest version instead of adding one, for a typo
caught a minute later.

## 6. Stay current, or deliberately don't

**When:** colleagues publish improvements; or a project needs a fixed version
for a while.

```sh
ctmgr update --dry-run             # what would change
ctmgr update                       # project items here, then machine items
ctmgr install pr-review@2          # install version 2 and stay there
ctmgr pin pr-review                # freeze at the installed version
ctmgr pin pr-review 2              # go back to 2 and freeze
ctmgr unpin pr-review
ctmgr versions pr-review           # every version with its date and message
ctmgr uninstall pr-review          # remove it (refuses with local edits unless --discard)
ctmgr cleanup --dry-run            # what cleanup would remove
ctmgr cleanup                      # remove stored versions nothing uses
```

`update` never overwrites an edited item; it says so and you choose in use
case 5. In a project, commit after updating so colleagues get the same versions.
On the machine, each version is stored once and links point at it, so going
back is instant and `cleanup` frees the old ones. ctmgr's own footprint is
small (registry clones and stored versions under `~/.local/share/ctmgr`); it
is rarely what fills a disk.

`status` and `update` fetch a registry when the last fetch is older than
`fetch_interval` (10 minutes). Right after a colleague publishes, pass
`--refresh` to see it.

## 7. Promote from your registry to the company's

**When:** you built something in your private registry, used it for a few weeks,
and it deserves to be shared. Or the reverse: you take a company item into your
own registry to specialise it.

```sh
ctmgr copy mine:alice/pr-review company      # both continue independently
ctmgr move mine:alice/pr-review company      # and retire the original
```

Use `copy` when both should live on (you keep experimenting privately, the
company gets the proven version). Use `move` when the company's copy replaces
yours: the original is marked as moved, and every install of it switches over
on the next `update`.

After a `copy`, the short name `pr-review` matches both registries, so name it
in full (`company:alice/pr-review`) in commands like `show` and `versions`.
Your installed copy keeps coming from where you installed it; install the
company's copy instead if you want to follow that line.

Both keep the version number, so `4` means the same content in both places,
and the copy records its origin in `derived_from` by registry id (a private
registry's URL is never written into a shared one).

An item that requires others needs them in the target registry too. If they
are not there, `copy` and `move` refuse and list them; add `--with-requires`
to copy them first, into the same namespace, with the item's `requires`
rewritten to name the copies:

```sh
ctmgr copy mine:alice/panel company --with-requires
```

Requirements are only ever copied, even by `move`, because other items in your
registry may still use them. After a `move`, everyone
who installed the original, you included, is switched to the new location on
their next `ctmgr update`.

Where a write goes is never guessed. In order: `--to`; for an installed item,
the registry it came from; for a folder inside a registry checkout, that
registry; the project's standing rule; the default registry. With several
registries and none of these, ctmgr refuses. A company project can make the
company registry its standing rule, so new items made there go there (an
installed item's new versions still go back to the registry it came from):

```toml
# ctmgr.toml
[upload]
registry = "r-5d1f0c7a9b3e"      # the id from `ctmgr registry list --json`
```

## 8. Start a context space

**When:** new work begins (a report, a study, a standards analysis) and you want
a repository with the usual layout and the skills and personas that go with it.

```sh
ctmgr suggest "client report" --kind space
ctmgr space new report-space ./acme-report --var people=alice,bob
cd acme-report && git add -A && git commit -m "Start from report-space 1"
```

`ctmgr show report-space` lists the template's variables, including those of
the templates it extends, with their defaults. `space new` renders the
template's files with your variables (in a terminal it asks for any not given;
outside one it uses the defaults; a variable without a default is required,
and `show` marks it `[required]`; `project` defaults to the folder name) and
prints where each value came from. Only list variables split `--var` values
on commas (`--var people=alice,bob`); `--var "purpose=Churn, in Q3"` stays
one value. A name the template does not have is refused. It creates one
`temp/<person>/` per person, installs the items the template requires into the
project, writes `AGENTS.md` with `CLAUDE.md` linked, and records the template
and version in `ctmgr.toml`. Colleagues clone the repository and have
everything.

Templates build on each other: `report-space` extends `basic-space` (sources,
context, personal scratch folders, process notes), so a family of templates
shares one base.

## 9. Put an existing repository under a template

**When:** a project started before ctmgr, or by copying another project, and
should now follow a template so it can be upgraded.

```sh
cd old-project
ctmgr space adopt team/report-space                 # record it, see what is missing
ctmgr space adopt team/report-space --add-missing   # also write the missing files
```

`space adopt` records the template in `ctmgr.toml`, installs the items the
template requires at project scope, applies the instruction-file rule (a lone
`CLAUDE.md` becomes `AGENTS.md` with `CLAUDE.md` linked, content unchanged),
and reports the distance: template files that are missing and managed files
that differ. Existing files are never overwritten. With `--add-missing` it
writes the missing files from the template; without it, nothing else changes.

Pick the template that fits the work (`ctmgr list --kind space`, then
`ctmgr show <template>` for its files and variables); `basic-space` is the
general base.

A managed file that differs from the template counts as edited. The next
`space upgrade` leaves it alone and lists it in the brief, so a customised
`AGENTS.md` or workflow file is never overwritten. The instruction-file rule
itself (one `AGENTS.md`, `CLAUDE.md` a link) is not optional: it only moves
content, never changes it.

## 10. Upgrade a space when its template improves

**When:** `ctmgr status` shows `space ... (3 available)`.

```sh
git status                         # the worktree must be clean
ctmgr space upgrade
# have your agent follow .ctmgr/upgrade/2-to-3/BRIEF.md (in the project)
ctmgr space upgrade --done         # or --abort
git diff && git commit -am "Upgrade to report-space 3"
```

ctmgr does the mechanical part: files the template still owns (its `managed`
list) are replaced when nobody edited them, and required items are installed.
Everything else belongs to the project and drifted from the template on
purpose, so the rest is judgement. The brief holds the template's migration
notes for each version in between, the template's own diff, the new template
rendered with this project's variables, and the managed files that were kept
because they had local edits. The person's agent does that part; `--done`
records the new version and removes `.ctmgr/upgrade/`, and `--abort` returns
the record to the old version (undo file changes with git).

## 11. Write or change a space template

**When:** a kind of work recurs and its layout should be shared, or an existing
template needs to change.

```sh
ctmgr new space study-space        # SPACE.toml, files/, migrations/
# edit SPACE.toml: description, extends, requires, managed, variables
# put the starting tree in files/; {{name}} is replaced in contents and paths
ctmgr upload ./study-space
ctmgr space new study-space /tmp/try-it     # try it before telling anyone
```

Keep `managed` small: only files the template keeps owning, such as a shared
process note. When a version changes what existing spaces must do, add
`migrations/<version>.md` (the version it will get, such as `3.md`) saying
what changed and what a space must do: that note is what an agent reads during
`space upgrade`. Without one the brief has only the template diff, and
`upload` says so.

## 12. Run a registry

**When:** a team starts sharing, or someone maintains the company registry.

```sh
git clone git@github.com:acme/context-registry.git && cd context-registry
ctmgr init --push                  # samples, namespaces, tags
ctmgr check                        # validation; CI runs it, exits 1 on errors
ctmgr namespace create acme-infra
ctmgr namespace add-owner acme-infra bob@acme.example   # bob may publish there too
```

`init` writes `registry.toml` with a stable id, the `general` and `space`
categories, your namespace owned by your git email, an open `team` namespace,
a `GUIDE.md` for authors, a CI example, and working samples: the
`context-manager`, `context-space` and `persona-review` skills, two personas
and two space templates. Edit or delete them; they exist so the registry is
useful from the first minute.

`check` matches each manifest's version against the newest tag in the checked
out commit's history, so a run is not failed by the next upload's tag landing
while it runs. The CI example runs on branch pushes and pull requests, not on
tag pushes, so each upload is checked once.

A registry is only git, so its host can change. Push it to the new host, then
on each machine:

```sh
ctmgr registry remove company
ctmgr registry add company git@forgejo.acme.example:acme/context-registry.git
```

Installed items and projects refer to the registry by its id, so they keep
working.

## 13. When ctmgr is too old

A registry can require a newer ctmgr (`min_ctmgr`). The command stops and asks
`Upgrade now? [Y/n]`; Enter runs `brew upgrade context-manager` or the install
script and re-runs the command. With `--json` or outside a terminal it fails
with the upgrade command instead. `ctmgr configure set update_auto true`
upgrades without asking, only in this case. A registry's `recommended_ctmgr`
produces at most one note a day, never a question.

---

## Reading `status`

| State | Means | Next |
|---|---|---|
| `current` | the latest version (or the pinned one), unedited | nothing |
| `outdated` | a newer version is available | `ctmgr update` |
| `edited` | you changed it since installing | use case 5 |
| `edited-outdated` | you changed it, and the registry moved on | `ctmgr merge`, then upload |
| `pinned` | frozen; a newer version exists | `ctmgr unpin` when ready |
| `missing` | recorded but the files are gone | `ctmgr install` (project) or `ctmgr update` |
| `unknown-registry` | its registry is not configured here | `ctmgr registry add` |
| not from a registry | in an agent's folder, not installed by ctmgr | `ctmgr adopt` or `ctmgr ignore` |

A persona whose subagent files lag behind its edited files gets a line under
it; `ctmgr fix` renders them again.

Below the items, `status` reports the project's instruction files and its space
(template, version, a pending upgrade, edited managed files). It exits `1`
whenever something needs attention, local edits included.

## Which scope

| Item | Default | Override | Lives in |
|---|---|---|---|
| skill | machine | `--project` | store + links (machine), committed files (project) |
| persona | the current project (the machine outside one) | `--global` | the same, plus rendered subagent files |
| space template | never installed | | `ctmgr space new` creates a project from it |

A project item with the same name as a machine item wins inside that project.

## What each command changes

| Command | Your machine | The project | A registry (pushed) |
|---|---|---|---|
| `setup`, `registry`, `configure`, `ignore` | config, clones | | |
| `install`, `uninstall`, `update`, `pin`, `unpin`, `detach`, `merge` | store, links | files, lock | |
| `upload`, `fork`, `adopt` | store, links | files, lock | new version |
| `copy`, `move` | | | new version (and a moved marker) |
| `init`, `namespace` | | | `registry.toml` |
| `space new`, `space adopt`, `space upgrade`, `fix` | | files, `ctmgr.toml` | |
| `search`, `suggest`, `compare`, `list`, `show`, `versions`, `guide`, `status`, `check` | (fetches) | | |

Registry writes are commits and tags made with your own git identity and
signing, pushed atomically; if someone else pushed first, ctmgr fetches,
decides again and retries.

## `--json` and exit codes

Every command takes `--json` and then prints one JSON document on stdout;
progress and notes go to stderr. Errors become `{"error": "..."}`. Exit codes:
`0` success, `1` an error (or, for `status` and `check`, something to attend
to), `2` a usage error.

A CI check that fails only when the project's items are behind, and names
them (local edits do not fail it; the runner needs read access to the
registry):

```sh
ctmgr setup --url "$REGISTRY_URL" -y
st=$(ctmgr status --project --refresh --json || true)   # status exits 1 on any attention item
behind=$(echo "$st" | jq -r '.items[]
  | select(.state == "outdated" or .state == "edited-outdated" or .state == "missing")
  | "\(.name) \(.version) -> \(.latest) (\(.state))"')
if [ -n "$behind" ]; then echo "$behind"; exit 1; fi
```

Plain `ctmgr status --project` is the stricter gate: it also fails on local
edits, an unlinked `CLAUDE.md` and a pending space upgrade.
