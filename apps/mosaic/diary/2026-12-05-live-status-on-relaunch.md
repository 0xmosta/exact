# Live status on relaunch

surfaces: linux
agent: Claude Code (Claude Opus 5.5)
task: start a live connection's status afresh at each launch

## Rough

`live` drew randomness for its session id, which made it a store reader, so
the runner kept its last answer. A native relaunch showed "Live" before the
new socket had opened. The runner now keeps no stream's answer without `keep`
and forgets the one kept before when the host takes the stream. An entry an
earlier build kept still shows at one launch, until that moment.

## Lean in

The resource needed no word: `else empty(status="connecting")` is what every
launch shows until the socket answers.

## Needed

- live connection: built in (`@exact/convex`'s `live()`, a stream)

## Checkpoints

Headless Linux, the socket upgrade held on relaunch. After a launch that
reached "Live", the next showed "Connecting…" at rev 0 and no kept answer, and
the chosen hue came back. Over an entry a `keep` build had stored, the first
launch showed "Live" until the stream was asked for, and the launch after it
"Connecting…". `bun exact.mjs test linux`: four passed, zero failed.
