surfaces: web (Chromium; iOS Safari on an iPhone Duo)
agent: Claude (Opus 5.5)
task: On the web, the list's "UI Gallery" bar grew when a section was chosen beside it.

### Rough

The section's header wrote its own padding (12 px) and a 34-point title, where the list's left both to the platform (6 px and the 27-point level-1 bar title). The web leveled a split's two bars to the taller, so the list's bar grew by 12 points with each section chosen.

### Lean in

The web no longer levels the bars (LLP 1127 D17): each is its own header's height. On the web the gallery writes the section's header as the list's is, its padding and its title's type unsaid, so both bars are 53 points, split or pushed.

### Needed

- level column bars: the app's to write (both headers alike), not the platform's

### Checkpoints

- measuring the bars: smooth (Chromium at 1100 and 390: each bar's height and its title's computed size and weight)
