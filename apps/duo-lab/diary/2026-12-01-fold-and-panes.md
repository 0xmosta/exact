surfaces: web, ios
agent: Claude Code (Claude Opus 5.5)
task: Line Fold's header up with the bars, meet Fold's panes at a line with their scrollers reaching the display's edges, and say on Panes what each layout does.

### Rough

On the closed Duo the agent's own drawing lays out the tab bar UIKit replaces past the window, so Duo Lab's tests that tap the Keyboard tab pass only with `--chrome platform` or the Duo open (queued). A new simulator boots closed, which hid this until the simulator was replaced.

Flat, `exactViewport()` reports one segment, the whole display, so a length made from two segments' edges is right only where there are two; the first try put the panes' meeting line three quarters across.

A button's style is a prop, so a conditional `buttonStyle` cannot give `none` as a style's conditional can; the chosen layout's buttons say `plain` where iOS's unsaid button is plain.

### Lean in

`env(viewport-segment-*)` with the last segments `exactViewport()` gave as fallbacks, and the tests' `fold <degrees>` step, which turns the simulator's hinge.

### Needed

- the agent's drawing of a tab bar that UIKit replaces, inside the closed Duo's window: not yet (queued)

### Checkpoints

- Duo Lab's tests on a new iPhone Duo simulator, closed with UIKit's bars, and its fold tests: smooth
