surfaces: web, ios
agent: Claude Code (Claude Fable 5.2), with Codex (GPT-6.2 Sol) implementing
task: See whether a lab's headers and reading columns can read their route's own insets, as a warning asks.

### Rough

`lower-env-in-owner` asked `Head`, `ReadingBody` and `Safe` to read `var(--exact-<region>-inset-*)` in place of
`env(-exact-<region>-inset-*)`. Written that way on an iPhone Duo simulator (iOS 27.1), under UIKit's bars and under
the agent's chrome alike, `ReadingBody` lost its side padding (the long document at x 0 and 466 points wide, where
`env()` puts it at x 52 and 314 wide) and `Safe` its top padding (`note-back` at y 12, not 29.33). A box's own region
is unavailable until LLP 1123's owner layout is on, and an unavailable value with no fallback drops the whole
declaration, the 16-point gutter with it. With the Duo folded like a laptop, `var(--exact-viewport-segment-width-0-0,
123px)` in a route computed 123 where `env(viewport-segment-width 0 0, 123px)` computed 669. The web leaves these names
unavailable (LLP 1123 D17; 2026-12-01's entry). The authored tests passed with the padding gone: they measure no
padding.

So the three styles keep `env()`. The warning now names only `var(--exact-safe-area-inset-*)`, which every host
defines, and leaves a route's first `header` alone where the platform's bar is made of it. `contract build` prints no
`lower-env-in-owner` for Duo Lab.

### Lean in

`layout <target>` gives a box's frame in its parent, which showed the dropped padding in one drive, and `fold 130` in
the same drive makes the two segments.

### Needed

- a box's own layout regions and segments in a route: missing (`var(--exact-<region>-inset-*)` and
  `var(--exact-viewport-segment-*)` wait for the owner layout on iOS, and the web leaves them unavailable, LLP 1123
  D17; the styles read the window's `env()`)
- a diagnosis for a row that reads one with no fallback: missing (queued; `docs/agent-pitfalls.md` has the symptom)

### Checkpoints

- building for the web, and the authored tests there: smooth
- the authored tests on the iPhone Duo simulator: smooth
- comparing `env()` with `var()` on the simulator, two builds and three drives: about fifteen minutes
