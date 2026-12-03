surfaces: web, macos
agent: Claude Code (Fable 5.2)
task: Make the app's authored tests pass on the web.

### Rough

Two of the three tests in `app.test.contract` failed on the web. Each tapped a control in
the New Conversation sheet as the step after the tap that opens it. Under the driver the
sheet's 400 ms slide runs on the drive's clock, so the control was still below the
viewport and the tap was refused. Each test now runs `clock settle` after `tap "new"`, as
`headers.test.contract` does. It cost about 15 minutes, most of them spent confirming
that the driver means to refuse the tap: the test steps and the slide are both in the
first public release.

The third test passed without the step: a `type` into the sheet's search field is not
refused while the sheet is below the viewport. It settles too, so it types into a field
that is on screen.

### Lean in

The refusal named the transition, the time it had left and the step to add (`clock +400`
or `clock settle`).

### Needed

- navigation: provided

### Checkpoints

- Editing app.test.contract: smooth; one `clock settle` in each test.
- Web build: smooth.
- macOS build: smooth; the driver named the command (`bun host/apple/build.mjs agents-apple`).
- Driving the app: smooth; three of three pass on the web, twice, and on macOS, and
  `headers.test.contract` still passes on the web.
