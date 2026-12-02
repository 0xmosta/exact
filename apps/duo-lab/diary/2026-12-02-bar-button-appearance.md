surfaces: ios
agent: Claude Code (Claude Fable 5.2)
task: Make the source sweep pass over the Panes bar's three layout buttons.

### Rough

`cargo test -p contract --test it button_migration` failed on the Split, Overlay and Authored buttons of `ChromeItems` (`arrangement.contract`): "styled default button needs appearance=\"none\"". Each writes `buttonStyle` and a `color` and says no `appearance`, which the sweep takes for a button written before buttons were the platform's by default. The message named only `"none"`, and `"none"` would refuse the `buttonStyle` these buttons need; `appearance="auto"` is the answer for a button that means the platform's, so the sweep's message names both. The buttons say `appearance="auto"`. The compiled buttons are the platform's as before, so nothing on screen changes; no simulator was run.

The failure was on main from #2602 until now because the app's own tests and its web build do not run the sweep.

### Lean in

Nothing new.

### Needed

none

### Checkpoints

- finding which of `"auto"` and `"none"` the buttons wanted: rough (read `contract/lower/src/buttons.rs`)
- the sweep after the edit: smooth
