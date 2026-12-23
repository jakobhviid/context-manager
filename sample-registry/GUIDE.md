# Authoring guide

How we write items in this registry. Edit this file to fit the team.

## Skills

- One skill, one job. If the description needs "and", consider two skills.
- `description` says what the skill does and when to use it, in one or two
  sentences. Agents choose skills from it, so name the triggers.
- Set `metadata.use_when` and `metadata.not_for` when a skill sits close to
  another one. `ctmgr compare` shows them side by side.
- Keep `SKILL.md` short. Put long reference material in other files of the
  skill and point to them.

## Personas

- A persona is a point of view, not a task: who they are, what they care about,
  what they push back on, and how they give feedback.
- Write in English unless the persona is only used in another language; set
  `metadata.language` then.
- Do not name real people or clients.

## Space templates

- `files/` is what a new space starts with. Keep it small.
- List in `managed` only files the template keeps owning, such as shared tools.
  Everything else belongs to the project after creation.
- Every minor or major version needs `migrations/<version>.md`: what changed,
  and what an existing space must do. An LLM reads it during `ctmgr space upgrade`.

## Namespaces

- `team/` is open to everyone. Personal namespaces are for drafts and personal
  items; promote with `ctmgr copy` when something is ready to share.
