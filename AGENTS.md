# Agent guidelines

Instructions for any AI coding agent working in this repository. The fleet-wide
rules live in [rust-cli-guidelines](https://github.com/jakobhviid/rust-cli-guidelines);
this file restates the ones that bite. `CLAUDE.md` is a symlink to this file, so
every agent reads the same rules; keep it a symlink.

## Attribution

Never add AI attribution to commits or pull requests: no `Co-Authored-By` trailer
for an assistant, no "Generated with" line. AI assistance is disclosed once, in
the README's "AI disclosure" section.

## Writing

No em-dashes in docs, code comments or commit messages.

## Docs lead, and are load-bearing

`README.md`, `SPEC.md`, `WORKFLOWS.md`, `PRINCIPLES.md` and `ROADMAP.md` are
compiled into `ctmgr --llm`. A behaviour change edits its doc in the same
commit. Write docs in the present tense, as if the current behaviour were the
only one that ever existed; the before/after belongs in the commit message.
Nothing shipped stays in `ROADMAP.md`.

## Releases

Conventional-Commit subject prefixes decide the version (`feat:` minor, `fix:`
patch, `feat!:` major, `!no-release` for none). Never bump `Cargo.toml` by hand.

Run `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace` before every push. Clippy is the gate.
