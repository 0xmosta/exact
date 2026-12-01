surfaces: ios
agent: Claude Code, Claude Opus 5.5
task: opening a book showed the Status control's selected segment too short at first, then resizing

### Rough
Through the push into a book's screen, the selected segment's thumb sat at the top of the large Status control's track, then dropped to the middle as the push ended. Exact first laid the control out at 37 points, the hidden tabs' height, because the runtime had not yet taken the control's own height (48 points at `large`). UIKit kept the thumb where that first layout put it until the push ended (folded iPhone Duo simulator, iOS 27.1).

### Lean in
Exact now draws a segmented control at its own height in any box, as it draws a switch or a progress bar, so the control is laid out once, at the height it keeps.
