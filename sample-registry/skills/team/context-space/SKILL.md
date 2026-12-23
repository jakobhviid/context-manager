---
name: context-space
description: Work inside a context space, a project repository that collects sources, notes and derived context for one piece of work. Use when the repository has sources/, context/ and temp/ folders, or the user asks where material belongs in the space.
metadata:
  version: 1.0.0
  category: space
  use_when: Placing, reading or deriving material inside a context space.
  not_for: Creating a new space; use `ctmgr space new`.
---

# Working in a context space

A context space keeps everything for one piece of work in one repository, so
every agent and every person starts from the same material.

| Folder | Holds | Rule |
|---|---|---|
| `sources/` | original material: documents, transcripts, exports | never edit; add new files with a date prefix |
| `context/` | distilled knowledge derived from sources | each file names the sources it came from |
| `temp/<person>/` | personal scratch space | not shared knowledge; others do not rely on it |
| `internal/` | the team's own process notes | not for the final result |

## Working rules

- Read `AGENTS.md` first. It names the space's purpose and its people.
- Cite sources by path when you state something from them.
- When a source contradicts `context/`, update `context/` and say what changed.
- Large files stay out of git unless the space says otherwise.
- Ask before deleting anything outside `temp/`.
