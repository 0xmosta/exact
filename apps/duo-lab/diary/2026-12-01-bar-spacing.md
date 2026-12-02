surfaces: web, ios
agent: Claude Code (Claude Opus 5.5)
task: Space a bar's title from its buttons, drop Pushed panes' second Back, and divide the authored panes with a line.

### Rough

Pushed panes' second Back looked redundant beside its bar's, but in Authored mode folded the screen hides its bar and draws its chrome as a row in the first pane, so that row must still draw a Back on a pushed screen.

A line drawn as one pane's `border-left` lands on the window's edge right to left, since the row reverses and Contract has no logical border side; a hairline box between the panes follows the row in either direction.

### Lean in

`-exact-hairline` and `-exact-separator` as a box's size and ground.

### Needed

- nothing new

### Checkpoints

- Duo Lab's web and iOS tests, the fold tests and the Duo smoke's lab and arrangement legs: smooth
