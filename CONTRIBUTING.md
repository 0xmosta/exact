# Contributing

Issues and pull requests are both welcome. Most of Exact is written by coding agents under
the maintainers' direction, and a pull request will usually be written by yours: the brief
below is meant to be handed to it.

**Report what you hit.** Open an issue; the feedback template asks for what matters. A
bug, a confusing or wrong doc, something an agent could not get Exact to do, a missing
capability, and a platform tell (a screen that someone who knows the platform would
notice is not native) are all wanted. Say what you did, what you expected, what
happened, and on which host. The most useful thing to include is the smallest
`app.contract` that shows the problem, or the prompt you gave an agent.

It is 100% fine and encouraged to have automatic feedback submitted by your agents. 
You can also write stuff by hand too, but don't feel like you have to.

**Send a fix.** Keep a pull request to one change. A maintainer reviews it, usually with
agents from more than one model family, then merges it as a squash, sends it back with the
reasons, or finishes it on your branch and merges it. Every pull request is held to the
bar in the brief below, whoever wrote it.

**Agree on a large change before writing it.** Open an issue and agree on its scope and
API first when the change would add more than about a thousand lines, add public API, or
build something `rules/DEFERRED.md` defers. A change of that size written first usually
comes back for its scope, not its code.

**A vulnerability** goes to the contact in [SECURITY.md](SECURITY.md), not to an issue.

## A brief for your agent

Paste this to the agent that will write the change.

```text
You are preparing a pull request to github.com/expo/exact.

Before you start
- Read AGENTS.md (it binds, including its Writing section), rules/RULES.md and
  rules/DEFERRED.md. Code cites design documents as "LLP <number>". That corpus is
  private; where a change depends on what one decides, ask in an issue.
- Look for the same fix on origin/main and in open pull requests first.
- Keep the pull request to one change. If it will add more than about a thousand lines,
  add public API, or build something rules/DEFERRED.md defers, stop and open an issue
  to agree on scope and API before writing it.

What the change must do
- Fix the behaviour everywhere it lives: on every host (web, iOS, macOS, Android, Linux,
  Windows) and in every reader of the same value, not only where you saw it.
- Where CSS or a web API defines the behaviour, match the specification and Chrome, and
  quote the clause you rely on. Where the platform owns it (controls, colour, type,
  motion, gestures), match a hand-built native screen on the same OS version.
- Use only Apple's public API on Apple platforms.
- Add no public API that nothing in the repository uses, and no new tool, cache, command,
  flag or environment variable unless an issue agreed to it.
- Keep anything shown outside the app (widgets, notifications, the lock screen) or kept
  across a sign-out free of the previous account's data.
- For a performance change, give readings before and after, with the device, and show
  that the pixels are unchanged. A win that holds by construction can be shown instead
  by a test that counts the work.
- Keep every source file at or under 1,500 lines.

How to check it
- Write tests as docs/testing.md says. Revert the fix and confirm each new test fails.
- Stage your changes (git add -A) and run bun scripts/gate.mjs until it passes. Run the
  suites bun scripts/affected.mjs lists for your branch.
- To see the behaviour, drive an app with bun scripts/agent.mjs, as AGENTS.md describes.

The description
- Say what changed and why, what you ran with its results, and what you could not run.
  Every sentence must be true of the final diff.
- Answer each review point on the same branch, by fixing it or by saying why not.
```
