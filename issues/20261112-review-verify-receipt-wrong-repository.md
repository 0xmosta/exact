# Standalone difftest receipts read the Exact revision from the caller's repository

**Status:** Open
**Systems:** semantics/difftest
**Author:** Codex
**Date:** 2026-11-12
**Severity:** P3

`difftest verify` reports the caller's Git revision as `exact2` in its
reproducing receipt. This can identify the app's revision when called from an
external app's repository. Outside Git, the receipt prints `exact2 unknown`.

`Identity::new` in `semantics/difftest/src/receipt.rs` runs
`git rev-parse HEAD` in the working directory. The public `contract verify`
wrapper now starts the verifier from the SDK root (`a4baeeb99`).

## Reproduction

Build `cargo build -p contract-difftest --bin difftest` in Exact's checkout.
Create `app.contract` in a directory outside any Git repository.

```contract
component App
  state count = 0
  view
    text `${count}` testId="count"

test "starts at zero"
  expect state count == 0
```

```sh
/path/to/exact/target/debug/difftest verify app.contract --runner-only --walks 0 --steps 0 --confirm 0
```

At `87343e7b9`, the fixture passed and the standalone receipt printed
`exact2 unknown`. Running `contract verify` with the same fixture and flags
from that directory printed the SDK revision.

Resolve the revision against the Exact checkout explicitly, or embed its revision in the executable. Keep any app revision separately identified.
