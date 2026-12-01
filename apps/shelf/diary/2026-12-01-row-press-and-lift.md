surfaces: ios
agent: Claude Code, Claude Opus 5.5
task: a Library row's long press lifted a rectangle cut off at the row's edge, and its press showed no highlight, unlike a hand-built UIKit list on the folded iPhone Duo

### Rough
A book row showed no gray when pressed, tapped or held. Its swipe to remove moves the row's content into a one-row UIKit table while a finger is on it, and Exact's painted rows then could not find the row's press.

A long press lifted the row's own box, which ends short of the side strip, while UIKit's list lifts the whole cell, under the strip too. UIKit's preview stands in for the pressed view from the press's start and draws only what that view holds, so the gray drawn under the row never showed in it.

### Lean in
Exact's painted rows now find a swipe row's press wherever its content is, draw the gray across the list's scroll view, which reaches under the strip, and lift the whole cell, with the gray inside it while the press holds.

The lifted cell keeps square corners, as a `UITableView`'s does. A `UICollectionView` list rounds them, which UIKit does only for a preview whose view is the whole cell.
