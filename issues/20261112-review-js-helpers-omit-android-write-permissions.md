# Native calls in JavaScript helpers omit derived Android permissions

**Status:** Open
**Systems:** contract/cli/src/native.rs, Android build permission generation
**Severity:** P2
**Author:** Codex, from the 2026-11-12 project review
**Date:** 2026-11-12

A TypeScript app can put a calendar write in an imported JavaScript helper. The
compiler includes the calendar module, but Android permission generation omits
`android.permission.WRITE_CALENDAR`. Moving the identical helper to a `.ts` file
adds the permission. An APK built from the JavaScript form therefore lacks the
permission needed by the calendar write.

At `87343e7b9`, `android_required_permissions` in
`contract/cli/src/native.rs` passes `app_text(app_root)` to the permission
derivation. That derivation looks for the names of writing modules, and
`app_text` reads only `.contract`, `.ts` and `.rs` files.

## Reproduction

Create an app with the installed `@exact/calendar` package, an ordinary app
manifest, and a strings entry `calendarPurpose: "Manage your calendar."`.

```contract
// app.contract
component App
  mutation removed as shape bool
  action remove
    send removed = removeSample()
  view
    button press=remove
      text "Remove event"
```

```ts
// app.ts
export { answer } from "./actions.js";
export const grants = "device.calendar calendarPurpose";
```

```js
// actions.js
import { removeEvent } from "@exact/calendar";
export const answer = () => removeEvent({ id: "event-123" }).then(() => true);
```

Call the build helper from a Rust executable linked to `contract`.

```rust
let app = std::path::Path::new("/absolute/path/to/app");
let (plan, _) = contract::compile_path_all(&app.join("app.contract"), false).unwrap();
let (permissions, _) = contract::native::android_required_permissions(
    app, &plan, Some("device.calendar calendarPurpose"),
).unwrap();
println!("{permissions:?}");
```

The plan had seven calendar module rows and the helper returned `[]`. With
`actions.ts` and the corresponding import, the plan still had seven module rows
and the helper returned `["android.permission.WRITE_CALENDAR"]`.

Derive permissions from the resolved data sources, including JavaScript
helpers. Verify that equivalent `.ts` and `.js` helpers produce the same
permission list.
