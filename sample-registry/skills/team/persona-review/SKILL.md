---
name: persona-review
description: Run a review of a document or change through one or more installed personas and collect their feedback. Use when the user asks for a persona by name to review, comment on or critique work, such as "have the security reviewer look at section 3".
metadata:
  version: 1.0.0
  category: space
  use_when: Asking one or more personas for feedback on a piece of work.
  not_for: Finding which personas exist; use `ctmgr suggest`.
---

# Persona review

Personas live in `.agents/personas/<name>/PERSONA.md` and, where the agent tool
supports it, as subagents with the same name.

1. Identify the personas asked for. If none are named, run
   `ctmgr suggest "<the review topic>" --json` and propose two or three.
2. For each persona, review the work from its point of view only. Use the
   subagent when there is one, so the persona keeps its own context.
3. Collect the feedback per persona: what holds up, what does not, and what
   they would ask for. Keep their voice and their priorities.
4. End with a short synthesis: where they agree, where they disagree, and what
   the user should decide.

Do not merge personas into one opinion. Disagreement is the useful part.
