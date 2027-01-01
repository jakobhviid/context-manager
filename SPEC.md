# SPEC.md

The file formats and rules every command follows. This is the parser of record:
where it and the code disagree, the code wins and this file is the bug.
[ARCHITECTURE.md](ARCHITECTURE.md) explains why things are this way.

## 1. Names and versions

### Names

| Part | Rule |
|---|---|
| namespace, item name | lowercase `a-z`, digits and `-`; no leading, trailing or double `-`; 1 to 64 characters |
| full name | `<namespace>/<name>`, for example `energy/dso` |
| qualified name | `<registry>:<namespace>/<name>`, where `<registry>` is a configured registry's local name |
| reference | a qualified or full name, or a bare `<name>`, optionally followed by `@<selector>` |

A bare or full name resolves when exactly one item across the configured
registries matches. Otherwise the command refuses and lists the matches.

Names are unique within a namespace across all kinds.

### Versions and selectors

An item's versions are a counter: `1`, `2`, `3`. Every upload is the next
whole number; there is no patch, minor or major, because nothing compiles
against a skill, and an item that would start doing something else becomes a
new item (`fork`). A leading `v` is accepted on input and never stored.

Versions published before counters (`1.1.0`, by ctmgr 1.x) are read as they
are and sort among the counters (`1` < `1.1.0` < `2`); `1.0.0` reads as `1`.
The next upload after `1.1.0` is `2`.

| Selector | Matches |
|---|---|
| none | the highest version (follows updates) |
| `3` | exactly `3` (a pin) |

### Tags

A published version is an annotated git tag in its registry:

```
<namespace>/<name>@<version>        e.g. energy/dso@3
```

The tag message is the upload message. The tag is the authority on which
versions exist; the version in the item's manifest mirrors it.

## 2. The registry

```
registry.toml
GUIDE.md                               # optional: the team's authoring rules
skills/<namespace>/<name>/SKILL.md     # plus any other files of the skill
personas/<namespace>/<name>/PERSONA.md # plus any other files of the persona
spaces/<namespace>/<name>/SPACE.toml   # plus files/ and migrations/
```

Anything else in the repository is ignored.

### `registry.toml`

```toml
format = 1                    # registry layout version
id = "r-5d1f0c7a9b3e"         # stable identity; written by `ctmgr init`, never changed
name = "acme"                 # suggested local name when someone adds the registry
min_ctmgr = "0.1.0"           # lowest ctmgr that can read this registry; written by ctmgr
recommended_ctmgr = "0.1.0"   # optional; older apps print a daily note

[categories]                  # the allowed categories, with a description each
general = "Shared for general use"
space = "Required by space templates"

[namespaces.acme]
owners = ["*"]                # "*" lets anyone with push access publish

[namespaces.alice]
owners = ["alice@example.com"]

[moved]                       # items moved to another registry
"alice/pr-review" = "r-0a9e44c1d2f7:alice/pr-review"
```

- An owner is a git `user.email`.
- `general` is the category of an item that names none. A registry must declare
  it.

## 3. Manifests

### `SKILL.md` and `PERSONA.md`

Markdown with YAML frontmatter, in the [Agent Skills](https://agentskills.io)
shape:

```markdown
---
name: dso
description: Distribution System Operator. Reviews from a local-grid, infrastructure-first view.
metadata:
  version: 3
  category: general
  use_when: Reviewing anything that touches grid capacity, connections or tariffs.
  not_for: Transmission-level questions; use energy/tso.
  language: en
  derived_from: r-5d1f0c7a9b3e:energy/dso@2
  requires: energy/grid-glossary, energy/tso@2
---
```

| Field | Required | Meaning |
|---|---|---|
| `name` | yes | the item name; equals its folder name |
| `description` | yes | what it is and when to use it; at most 1024 characters |
| `metadata.version` | written by `upload` | mirrors the tag |
| `metadata.category` | no | one of the registry's categories; default `general` |
| `metadata.use_when` | no | one line: when to pick this item |
| `metadata.not_for` | no | one line: when not to, and what to use instead |
| `metadata.language` | no | `en` (default) or another language code; personas |
| `metadata.derived_from` | written by `fork` and `copy` | `<registry-id>:<ns>/<name>@<version>` |
| `metadata.requires` | no | items installed beside this one; see below |

Other frontmatter fields (`license`, `allowed-tools`, and so on) are kept as
they are.

### `requires`

`metadata.requires` is one string of entries separated by commas or spaces,
because the Agent Skills spec keeps metadata values strings. A YAML list of
strings is read too.

| Rule | |
|---|---|
| entry | `<namespace>/<name>` follows the latest version; `<namespace>/<name>@3` pins 3 |
| registry | the item's own; a `registry:` prefix is refused |
| kinds | a skill or a persona; names are unique across kinds, so the entry does not say which |
| scope | a requirement installs into the scope of the item that needs it, requirements of requirements too |
| one version | one version per name per scope; an unpinned entry is met by any installed version; two different pins, or a pin against the user's own pin, are refused, naming both items |
| local edits | an edited requirement counts as present; a pin that would replace it is refused |
| record | `reason = "required"` and `required_by` in the state file; asking for the item by name makes it `requested` (on the machine, no reason) |
| `uninstall` | refused while an installed item requires it; removing an item removes what only it required, unless that has local edits (then it stays, as the scope's own) |
| `update` | installs what new versions, or local edits, add; removes what nothing requires any more; a version whose requirements clash is reported as `blocked` and not installed |
| `unpin` | refused while a requirement pins the item |
| `detach` | what only the detached item required becomes the scope's own |

A requirement is not a link: the item's text still says when to use what it
requires. `check` warns when the text never names a requirement.

### `SPACE.toml`

```toml
name = "report-space"
description = "A report built from meetings and documents"
version = "1"                           # mirrors the tag; written by `upload`
category = "space"                      # optional
extends = "acme/basic-space"           # optional; a space template in the same registry
requires = ["acme/persona-review"]      # items installed into every new space; `@3` pins
managed = ["SPACE.md", "tools/**"]      # paths ctmgr keeps owning after creation

[[variables]]
name = "project"
prompt = "Project name"

[[variables]]
name = "people"
prompt = "People on the team, comma separated"
list = true
default = ""
```

- `files/` holds the tree written into a new space. Symlinks are kept as
  symlinks.
- In file contents and path segments, `{{name}}` is replaced by the variable's
  value. A list variable is joined with `, ` in contents. A path segment that is
  exactly `{{name}}` of a list variable expands to one copy per value, so
  `temp/{{people}}/README.md` becomes one folder per person.
- Files that are not UTF-8 are copied without replacement.
- `migrations/<version>.md` (`3.md`) describes what changed in that version and
  what a space must do. It is optional; without one the upgrade brief has only
  the template diff for that version, and `upload` says so.
- With `extends`, the base is rendered first and this template's `files/` are
  written on top. `requires`, `managed` and `variables` are the union of both.

## 4. Machine state

| Path | Holds |
|---|---|
| `$XDG_CONFIG_HOME/ctmgr/config.toml` | settings and registries |
| `$XDG_DATA_HOME/ctmgr/registries/<name>/` | the managed clone of each registry |
| `$XDG_DATA_HOME/ctmgr/store/<registry-id>/<ns>/<name>/<version>/` | installed versions |
| `$XDG_STATE_HOME/ctmgr/installed.toml` | what is installed at machine scope |
| `$XDG_STATE_HOME/ctmgr/discarded/` | copies kept by `install --discard` |
| `~/.agents/skills/<name>`, `~/.agents/personas/<name>` | links into the store |

Defaults when unset: `~/.config`, `~/.local/share`, `~/.local/state`. A relative
or empty XDG variable is ignored.

### `config.toml`

```toml
default_registry = "mine"     # local name of the registry new items go to
agents = "auto"               # "auto" or a comma list of agent ids
link = "symlink"              # machine scope: "symlink" or "copy"
fetch_interval = "10m"        # how stale a clone may be before a read fetches; "0" always fetches
update_auto = false           # upgrade without asking when the app is too old for a registry

[[registry]]
name = "mine"
url = "git@github.com:alice/context-registry.git"
namespace = "alice"           # your namespace in this registry
id = "r-0a9e44c1d2f7"         # learned on first fetch

[ignore]                      # local items `status` stops listing
skills = ["scratch"]
personas = []
```

Scalars are managed with `ctmgr configure`; `[[registry]]` with
`ctmgr registry`; `[ignore]` with `ctmgr ignore`.

### `installed.toml`

```toml
format = 1

[[item]]
kind = "skill"
registry = "r-5d1f0c7a9b3e"
name = "acme/pr-review"         # full name
version = "4"
commit = "9c1e0b7…"             # commit of the tag
hash = "sha256:6f2c…"           # content hash at install
selector = ""                   # "" follows the latest; "3" is pinned at 3
pinned = false
path = "~/.agents/skills/pr-review"
links = ["~/.claude/skills/pr-review"]
rendered = []                   # subagent files rendered from a persona
category = "general"
reason = "required"             # only for an item installed because another requires it
required_by = ["acme/panel"]    # the installed items whose `requires` name this one
```

## 5. Projects

A project is the nearest ancestor of the current directory holding `ctmgr.toml`.

### `ctmgr.toml`

```toml
format = 1

[space]                                  # present when made or adopted from a template
template = "r-5d1f0c7a9b3e:acme/report-space"
version = "1"
pending = ""                             # target version while an upgrade is in progress

[space.variables]
project = "Grid study"
people = ["alice", "bob"]

[registries]                             # registries this project uses: id = URL hint
"r-5d1f0c7a9b3e" = "git@github.com:acme/context-registry.git"

[upload]
registry = "r-5d1f0c7a9b3e"              # standing rule for new items made here; optional

[install]                                # items asked for by hand
"r-5d1f0c7a9b3e:energy/dso" = ""         # "" follows the latest; "3" pins version 3
```

### `ctmgr.lock`

The same `[[item]]` shape as `installed.toml`, with paths relative to the project
root and one more field:

```toml
reason = "space"     # "space" (the template requires it), "required" (an item requires it) or "requested"
```

It also records the hashes of a space's managed files as rendered, so
`space upgrade` can tell edited ones from untouched ones:

```toml
[[managed]]
path = "internal/WORKFLOW.md"
hash = "sha256:91be…"
```

Project items are real files in `.agents/skills/<name>/` and
`.agents/personas/<name>/`, committed with the project. Tool folders that do not
read `.agents/` get relative symlinks; subagent files are rendered.

## 6. Content hash

`sha256:` followed by the hex SHA-256 over every regular file and symlink in the
item folder, sorted by relative path (`/`-separated), each contributing:

```
<relative path> NUL <"f" or "l"> NUL <byte length> NUL <bytes, or the link target>
```

`.git` is skipped. `metadata.version` is part of the content, which is why the
hash is taken after `upload` writes it.

## 7. Agent table

Built in, converted from vercel-labs/skills (MIT). Each agent has an id, a
detection marker, its project and user skill folders, and, where it supports
subagents, where rendered persona files go and in which format:

| id | detected by | skills (project / user) | subagents (project / user, format) |
|---|---|---|---|
| `claude-code` | `~/.claude` | `.claude/skills` / `~/.claude/skills` | `.claude/agents` / `~/.claude/agents`, markdown |
| `codex` | `~/.codex` | `.agents/skills` / `~/.agents/skills` | `.codex/agents` / `~/.codex/agents`, toml |
| `opencode` | `~/.config/opencode` | `.agents/skills` / `~/.agents/skills` | `.opencode/agents` / `~/.config/opencode/agents`, markdown with `mode: subagent` |
| `github-copilot` | `~/.copilot` | `.agents/skills` / `~/.agents/skills` | `.github/agents` / `~/.copilot/agents`, `.agent.md` |
| `cursor`, `gemini-cli`, `amp`, `goose`, `cline`, and the other tools that read `.agents/skills` | their own folder | `.agents/skills` / `~/.agents/skills` | none |

An agent whose skill folder is `.agents/skills` needs no link, nor does one
whose skill folder is the same folder by another path (a link to it, or it a
link to that one); paths are compared after resolving links. The rest get one.
`adopt` resolves every copy before removing any, so a folder reachable from two
agent folders is replaced once.

## 8. Uploads

1. Resolve the source: a path, or an installed item by name. A path that
   leads to an installed item's files, such as its install folder, is that
   installed item. A bare name that is both an installed item and a folder in
   the current directory is refused: `./<name>` names the folder,
   `<namespace>/<name>` the installed item.
2. Validate: manifest present, `name` equals the folder (the item's name for an
   installed item), `description` present, category declared by the registry,
   size under 10 MiB, and every `requires` entry of a skill or persona
   published in the target registry (checked in step 5, after the fetch).
3. Resolve the target registry: `--to`; else the item's origin for an installed
   item; else the registry whose checkout holds the folder
   (`<checkout>/<kind>/<ns>/<name>`); else the project's `[upload] registry`;
   else `default_registry`; else the only registry. With several registries and
   none of these, refuse.
4. Resolve the namespace: `--namespace`; else the installed item's own; else
   the checkout folder's; else the registry's `namespace` setting; else the
   local part of `git config user.email`, lowercased, with `.`, `_` and `+` as
   `-`. Refuse unless that email is an owner, or the owners include `*`.
5. Fetch the registry. Decide the version:

| Situation | Result |
|---|---|
| new item | `1` (`copy` and `move` keep the source's version) |
| content equals the latest version | nothing to do |
| changed, installed from a version older than the latest | refuse; `merge` first |
| changed | the next whole number after the latest |
| `--overwrite` | replace the latest version and move its tag |
| space template without `migrations/<version>.md` | publish, and say the brief will have only the diff |

   The first counter tag in a registry raises its `min_ctmgr` to `2.0.0`,
   because ctmgr 1.x cannot read `name@3` and would miss those versions. The
   first skill or persona with `requires` raises it to `2.1.0`, because older
   apps would install the item without what it requires.

6. Copy the item into the clone, write its version into the manifest, commit
   `<ns>/<name>@<version>: <message>` with the user's own git identity and
   signing, tag, and `git push --atomic origin HEAD <tag>`.
7. If the push is rejected, reset to the remote and repeat from step 5, up to
   three times.
8. Record the new version as installed, so the local copy is current.

## 9. Setup and detection

`ctmgr setup [<url-or-path>]` adds a registry and, when it is the first, makes
it the default.

- With an argument: use it.
- Without, detect, in order: `$CTMGR_REGISTRY`; repositories under the usual dev
  folders (`developer`, `dev`, `src`, `code`, `projects`, `work`, `repos`, `git`,
  `sources`, `workspace`, any case, up to three levels, a repository is a leaf,
  hidden folders skipped) whose root holds `registry.toml` with an `id`, using
  their `origin` URL; then, for the most common `host/owner` among those
  repositories' remotes, `git ls-remote` on `context-registry`, `skills` and
  `agent-skills`, accepted only once a shallow fetch shows a `registry.toml`.
- Probing runs with `GIT_TERMINAL_PROMPT=0`, SSH in batch mode, and a timeout.
- In a terminal: a picker, with "enter a URL" last. Otherwise: exactly one
  candidate is used; none or several fail with the list.

Setup also offers the `context-manager` shell alias and completions.

## 10. `AGENTS.md` and `CLAUDE.md`

In a project, any command that writes to it, and `ctmgr fix`, apply:

| Found | Done |
|---|---|
| `CLAUDE.md`, no `AGENTS.md` | rename to `AGENTS.md`, link `CLAUDE.md -> AGENTS.md` |
| both, same content | replace `CLAUDE.md` with the link |
| both, different content | leave both; write a merge brief; `status` reports it |
| `CLAUDE.md` already a link to `AGENTS.md` | nothing |

## 11. Exit codes

`0` success, `1` an error, `2` a usage error. `status` and `check` exit `1` when
they report a problem, so they can gate CI.
