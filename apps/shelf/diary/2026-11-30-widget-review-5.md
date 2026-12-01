surfaces: ios
agent: Codex, GPT-6 Astra
task: verify the fifth widget review fixes with Shelf on the iOS 27.2 simulator

### Rough
The fifth review found that different extension processes could overwrite each
other's placement records, an unreadable content-index mirror could become an
empty one, and two kind/id pairs could share a Spotlight identifier. Regression
tests reproduced these failures before the fixes. The mirror recovery also
needed to check acknowledgement stamps after loading, since that load can
start newer cleanup.

The widget editor's accessibility snapshot omitted the picker sheet. Agent
Device screenshots supplied the positions for those taps; ordinary app
controls and the widget context menu had usable references.

### Lean in
Installing the new build over Shelf preserved all six mirror entries and
completed the pending Spotlight reset. The two widget kinds wrote separate
files. Changing Reading Progress from Reading to Want to Read cleared its Book
row, and the picker offered only The Dispossessed. Stats then showed that
choice and retained Your Shelf's choice.

Removing Reading Progress left its last choice in Stats. Both footers now
explain that these are the last reported choices and removed widgets may still
appear.

### Needed
- widgets: provided
- system search: reset confirmed by the mirror; search results not inspected

### Checkpoints
- iOS simulator build and upgrade: passed, ad-hoc signing only
- focused Swift tests: passed on macOS and iOS
- production read tests: failed when the own configuration was omitted or the
  order was assigned in the callback, then passed after restoring the fixes
- broad checks: five Contract failures also fail on the merged baseline. The
  gate initially exceeded the LLP working-set cap and the compiler source-file
  cap; the follow-up archives a built design from the active list and removes
  an unnecessary path copy to fit the source limit.
