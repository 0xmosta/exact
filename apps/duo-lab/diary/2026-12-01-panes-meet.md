surfaces: web, ios
agent: Claude Code (Claude Opus 5.5)
task: Put a bar's buttons at its end, and draw a line where Panes' panes meet folded.

### Rough

A box `-exact-hairline` wide with a background, placed at the band's middle (x 475.5 on the Duo), was laid out right but drew nothing on iOS; Safari draws the same box as nothing. The guide's separator is a border, which draws at least a device pixel thick; `docs/agent-pitfalls.md` now says so.

Folded in Authored mode on iOS, the panes are placed by the segments, but the route cleared its insets, so they sat 82 points low folded like a laptop and ended short of the display's bottom either way; a route whose panes anchor to segments clears no edge, and the panes pad their content by `var(--exact-safe-area-inset-*)`.

Contract has no logical padding or border sides, so panes that grow to meet in the middle of the band would have to know the reading direction; a line placed at the band's middle, with each pane on its segment, needs none.

### Lean in

`flex-grow` on a bar's title for buttons at the bar's end, as Arrange already did.

### Needed

Nothing new.

### Checkpoints

- Duo Lab's web and iOS tests, `duo-panes.test.mjs`, the fold tests and the Duo smoke's lab and arrangement legs: smooth
