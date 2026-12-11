surfaces: iOS, web
agent: Codex
task: Refine the safe-area examples and their foldable layouts.

### Rough

The fitted sheet needed a scroll view inside its measured content and inset strips outside the scroll view. Measuring the sheet with its inset strips inside the scroll content left the strips with no height.

### Lean in

The adaptive popover can fill the allocation UIKit gives it and let the native bar and scroller clear the system insets. The panes can draw the hinge from the native division region in window coordinates.

### Needed

- native sheet sizing and scroll: provided
- display hinge and pane safe areas: provided
- keyboard avoidance and translucent scroll edges: provided

### Checkpoints

- editing the safe-area examples: rough (fitted sheet sizing)
- iOS build: smooth
- driving the app: smooth on the iPhone Duo simulator
- web build and Safe Areas scenarios: smooth
