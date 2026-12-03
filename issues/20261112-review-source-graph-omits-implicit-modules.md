# The source graph omits modules imported only by TypeScript data code

**Status:** Open
**Systems:** contract/cli/src/sources.rs, contract/cli/src/sources/data.rs, contract/cli/src/lib.rs
**Severity:** P2
**Author:** Codex, from the 2026-11-12 project review
**Date:** 2026-11-12

Compilation loads module declarations reached through `app.ts`, but `contract sources`
does not list them. A valid app whose data code imports `@exact/clipboard` compiles
with Clipboard module rows while its source graph reports no packages or
consulted files. Consumers of that graph cannot watch or capture the declaration
that determined those rows.

At `87343e7b9`, `Loader::load_all` calls `load_data_packages` and
`load_view_packages` in `contract/cli/src/sources.rs`. `graph_base` calls
`load_rust_data_packages`, which loads packages declared for Rust data sources.
The reproduction below covers the omitted TypeScript imports.

## Reproduction

Create a temporary app directory with these files:

```contract
// app.contract
component App
  view
    text "Ready"
```

```ts
// app.ts
import { writeText } from "@exact/clipboard";
export const answer = () => writeText("hello");
```

Give the directory a `package.json` declaring `@exact/clipboard` as a `file:`
dependency on this checkout's `packages/clipboard`, and link
`node_modules/@exact/clipboard` to that package. From the checkout, run:

```sh
target/debug/contract sources /absolute/path/to/app.contract
target/debug/contract build /absolute/path/to/app.contract --json -o /tmp/implicit-modules.plan
```

The first command reports the root alone, with `packages: []`, `consulted: []`
and `errors: []`. The build succeeds. Decoding its plan with `exact_plan::Plan::decode`
and printing each module's `extension` and `declared` strings gives:

```text
clipboard.read
clipboard.readText
clipboard.write
clipboard.writeText
```

Add `use ClipboardItem from "@exact/clipboard"` above the component and rerun
`sources`. It now lists the same package's `exact.json`, its package record,
and the resolution paths. The module declaration was already a compilation
input without this otherwise unnecessary Contract import.

Share the implicit loading steps between compilation and source discovery, and
test that a module imported only by data code appears in the graph with its
declaration, package metadata and consulted paths.

`issues/closed/20261030-a-package-only-data-code-calls-is-not-in-the-plan.md`
fixed compilation's implicit loading.
