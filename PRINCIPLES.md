# PRINCIPLES.md

1. **Git is the only backend.** Anything git can do, ctmgr uses; anything that
   needs a host API, ctmgr does not do. Changing host is changing a URL.
2. **No server.** Correctness under concurrent use comes from atomic pushes and
   re-checking after every fetch, not from a service.
3. **Nobody loses work to someone else's upload.** Names are namespaced, uploads
   to a namespace you do not own are refused, and changing a published skill
   needs an explicit version or `--overwrite`.
4. **Agent-neutral.** Skills are plain Agent Skills. No feature may depend on one
   agent.
5. **The registry is the team's, not the world's.** No catalogue, no telemetry,
   nothing leaves the machine except git traffic to your own registry.
6. **Installed means stable.** A fetch never changes what an agent sees. Only an
   explicit install, update or uninstall does.
6b. **A local edit is an improvement until someone says otherwise.** ctmgr never
   overwrites one silently, and never publishes one without someone choosing
   to. It makes the choice easy: publish, fork, merge, keep, detach or discard.
7. **Detect, then confirm.** Setup finds what it can and asks; outside a terminal
   it acts only on a single unambiguous answer and never prompts.
8. **Agents are first-class users.** Every verb has `--json`, and `--llm` teaches
   an agent to run the tool and to write skills for it.
9. **The app is the engine; the registry is the data.** `ctmgr` ships no skills,
   personas or templates. A change of method is a registry change.
10. **Real spaces are the acceptance test.** The team's existing spaces must all
    be adoptable. Where the design cannot handle one,
    the design is wrong.
11. **`AGENTS.md` is the one instruction file.** `CLAUDE.md` and its kind are
    symlinks to it, and ctmgr makes them so.
