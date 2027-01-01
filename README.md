<img src="site/icon.svg" alt="" width="96" align="right">

# Context Manager

Share agent skills and reviewer personas inside a team, and scaffold and upgrade
the context spaces you work in, all through a plain git repository. The binary
is `ctmgr`; the installers add `context-manager` as an alias.

You write a skill, it turns out to be good, and you run `ctmgr upload pr-review`.
Your colleagues run `ctmgr install pr-review` and get it in whatever agent
they use. Later they run `ctmgr update`, or pin a version with
`ctmgr install pr-review@5`. Versions are a counter: every upload is the next
number.

- **Any agent.** Skills follow the [Agent Skills](https://agentskills.io) format
  and install into Claude Code, Codex, OpenCode, Cursor, Copilot, Gemini CLI and
  the other agents that read `SKILL.md`. Local models included.
- **Any git host.** The registry is a git repository and nothing more. GitHub,
  Forgejo, GitLab or a bare repo over SSH all work the same, because ctmgr
  only speaks git and uses your own git credentials.
- **No server.** Every machine keeps a managed clone of the registry and
  refreshes it as needed. There is nothing to host.
- **Namespaces and versions.** Skills live as `namespace/name`, every upload is a
  version, and nobody overwrites a skill they do not own.
- **Requirements come along.** A skill that needs another skill or a persona
  says so in `metadata.requires`; installing it installs them, and they leave
  with it.
- **Your own registry, not a public catalogue.** You only see what your team
  published.

## Status

Released for macOS and Linux, x86_64 and arm64; the project page is
[jakob.hviid.phd/context-manager](https://jakob.hviid.phd/context-manager/).
Every command in [WORKFLOWS.md](WORKFLOWS.md) is built and covered by
end-to-end tests against local git repositories.
[ARCHITECTURE.md](ARCHITECTURE.md) maps the model (skills, personas, context
spaces, scopes, upgrades), [SPEC.md](SPEC.md) details the formats, and
[ROADMAP.md](ROADMAP.md) lists what is not built.

## Install

```sh
brew trust --tap jakobhviid/tap   # once: Homebrew 6 and later load a third-party tap only when trusted
brew install jakobhviid/tap/context-manager
# or, without Homebrew:
curl -fsSL https://raw.githubusercontent.com/jakobhviid/context-manager/main/install.sh | sh
```

## Quick look

```sh
ctmgr setup                       # finds your team's registry, or: ctmgr setup --url <git-url>
ctmgr suggest "review a design"   # what fits, for you or your agent
ctmgr show team/security-reviewer # description, versions, text
ctmgr install context-manager     # into every agent on this machine
ctmgr install security-reviewer   # personas go into the current project
ctmgr install pr-review@5         # pin version 5
ctmgr update                      # bring everything up to date (pins respected)

ctmgr new skill my-skill          # scaffold a skill
ctmgr upload ./my-skill           # publish it to your namespace as version 1
ctmgr upload my-skill -m "clearer steps"   # after editing: version 2

ctmgr space new report-space ./acme-report   # a new context space from a template
```

Agents learn the tool from `ctmgr --llm`.

## Credits

The agent table, skill discovery and install logic are converted from
[vercel-labs/skills](https://github.com/vercel-labs/skills) (MIT). Its catalogue,
telemetry, npm and other source types are deliberately left out.

## AI disclosure

Parts of this project were written with the assistance of AI coding agents. All changes
are reviewed by the maintainer. This is the single place that fact is disclosed; it is
deliberately kept out of the commit history.

## License

MIT
