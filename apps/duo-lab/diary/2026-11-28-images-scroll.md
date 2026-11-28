surfaces: ios
agent: Claude Code (Claude Opus 5.5)
task: Find why Images' scroll misses frames on the iPhone Duo at 120 Hz.

### Rough

- On the phone, the card's report showed about two late UI updates a fling, each spending 11 to 13 ms in Exact's host phases with 12 nodes laid out. It has no per-phase split, and neither has the agent under real timing: the frame sampler's late frames are refused there (`use-bounded-frame-reader`), so `scripts/fling.mjs` stops at its first read. The simulator draws at 60 Hz, where an 11 ms update is not late, so its trace showed none.
- Instruments found part of it: UIKit's `UpdateSequence` signposts carry each update's main-thread instruction count, which a loaded Mac does not change as it changes times. Over eight flings that build about 150 rows, Images' updates take a median of 2 million instructions, and the ones that place new rows 21 million, where a build from 2026-11-22, which ran the same navigation sync, took 19 million. Time Profiler's samples in those updates showed the navigation host projecting its routes for each row batch, because the iOS presenter did not count a padded row's `fieldContent` op (the content box layout sends every box with padding or a border) as a list row's. Exact now counts it, and those updates take 16 million instructions, still eight times the others; the phone has not measured it yet.

### Lean in

- `xcrun xctrace record --attach <pid> --template 'Time Profiler' --instrument os_signpost` during the agent's real-touch flings, joined by time with the `UpdateSequence` intervals, gives what each heavy update spends by function.

### Needed

- frame timing by phase on a device: missing

### Checkpoints

- driving real flings under platform timing: smooth once UIKit's own tab bar (`chrome: 'platform'`) took the tab tap
