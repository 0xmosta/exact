surfaces: web, ios
agent: Claude Code (Claude Opus 5.5)
task: Make Panes' Next look like a button on the web, and a bar's words look centred beside its title in every app.

### Rough

On the web a word button in a route's bar is a bare word in the title's ink, as the web look clears the outline it gives every other unsaid button there; Duo Lab's Next says `buttonStyle="gray"` now, which iOS's bar leaves to UIKit.

A bar centred its title and a button's word by their boxes, which kept their capitals' middles level but put the word's baseline 4 points above the 27-point title's, so the word read as sitting high. The title now rises in a bar that holds a word, until the two x-heights share a middle. The rise is painted only, so it has no place in the kernel's layout, which Linux and Windows paint from.

### Lean in

Registered custom properties (`@property`, `syntax: "<length>"`) set on the header carry the bar text's `1cap` and `1ex`, in its own font and size, to the title.

### Needed

- the title's rise on Linux and Windows, which paint from the kernel's layout and know no cap or x-height: not yet (queued)

### Checkpoints

- measuring the words' ink and x-heights in Chromium and WebKit: smooth
- the web look's tests: the bar's pass; four others fail on main too (queued)
