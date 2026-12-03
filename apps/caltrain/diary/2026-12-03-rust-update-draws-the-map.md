surfaces: macos, web
agent: Claude Code, Claude Fable 5.2
task: make a canvas drawn in Rust keep drawing after a Rust update

### Rough
Seeing the app run a Rust module that differs from its binary took about an
hour, and no documented path got there.

The dev loop built the module after an edit to `data/src/lib.rs` and then said
"macos aarch64-apple-darwin: the installed build will not take this generation
until it is rebuilt and relaunched (crate:caltrain-data@0.1.0/src/lib.rs
changed since it was built)". The reference's "Rust live replacement" says a
save needs no rebuild. Rebuilding compiles the edit into the binary, which then
runs its own crate and loads no module.

`deploy.mjs` and `push.mjs` publish to a release build, which ignores
`EXACT_AGENT`, so a drive cannot read `state` or take a screenshot of an app
that took a pushed update. `deploy.mjs` also stops on a Mac with no signing
identity ("macOS production Rust modules require EXACT_RUST_SIGN_IDENTITY").

What worked: build the module from an edit the plan does not carry (the train's
colour in `data/src/map.rs`), put the source back, and bake the module into a
development build with `EXACT_RUST_BUNDLE`. `bun scripts/rust.mjs caltrain`
bakes its plan against the web build's compat, which the macOS bake refuses
("Rust bundle plan does not match its exact baked bytes"), so the module came
from a few lines calling `buildRust` with the macOS build's compat. A drive of
that binary (`EXACT_MAC_BIN`) shows `state logic` with `rustExecutor "native"`
and the map drawn by the module. A flag on `rust.mjs` for the platform, or a
drive that launches a build with a module beside it, would have made this
minutes.

A drive that reads `state` at once can see `ready false` and a canvas with no
draw: the module loads after the first pixel, on real time, and `clock settle`
does not wait for it. `clock data` does.

### Lean in
`state canvas` names the surface, its draw count, its operations and its error
on one line, so the defect and the fix each read in one drive. Changing only
what the module draws made the screenshot say which code drew the map.

### Needed
- none

### Checkpoints
- editing the data crate: smooth
- dev loop with a Rust edit on macOS: rough (the loop refuses the generation)
- driving a Rust update on macOS: rough (no drive reaches a pushed update)
- web build and drive: smooth
