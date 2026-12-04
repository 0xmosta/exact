# Exact Security Philosophy

Exact is an all-platform application framework that compiles declarative UI ([Contract](docs/contract-for-humans.md)) and typed data logic to native platform hosts (AppKit on macOS, UIKit on iOS, Material 3 and Android Canvas on Android, painted hosts on Linux and Windows) and to a ~20 KB ES module over the browser DOM on the web.

This document states the principles behind Exact's security design, defines its threat model and trust boundaries, and details the mechanisms enforced in the codebase today. For vulnerability reporting, see [SECURITY.md](SECURITY.md).

## Principles

1. **Delete attack surface rather than hardening around it.**
   The strongest control is code that is never linked. Native Exact apps ship no browser engine, no JavaScript JIT, no Node.js runtime, and—when over-the-air updates or webviews are unused—no updater and no WebKit.

2. **Separate presentation from authority.**
   Views are pure, statically typed declarations with no I/O, no arbitrary script execution, and no raw HTML sinks. State mutations, network calls, storage, and secrets sit behind a single typed, schema-validated data seam.

3. **Declare authority once; enforce it below application code.**
   Every capability an app can reach—network origins, filesystem subtrees, SQLite databases, secrets, device sensors—is default-deny and declared in one `grants` manifest. That single declaration drives runtime checks in Rust below JavaScript, OS entitlements and usage strings, web `Content-Security-Policy` and `Permissions-Policy` headers, and a build-time reach summary.

4. **Rely on the platform's own boundary, never bypass it.**
   Shipped Apple hosts call only public SDK APIs, run under macOS Hardened Runtime and App Sandbox, use the OS Keychain and out-of-process pickers, and bake an immutable grant ceiling into every signed binary so an over-the-air update can never widen an app's privileges.

5. **Strip development apparatus from shipped binaries, and state every boundary honestly.**
   Agent drivers, inspection hooks, and dev reload channels are compiled out of production builds. Where an app drops into custom native code or executes in a browser realm, the OS sandbox or browser origin policy—not Exact's runtime—is the real boundary, and the architecture says so plainly.

---

## How Exact thinks about security

Most cross-platform application frameworks accumulate security debt through layering. An Electron app bundles Chromium, V8, and Node.js, then relies on every application team to configure `contextIsolation`, `sandbox`, preload scripts, IPC validation, Content Security Policy, and auto-updaters without a single slip—while inheriting Chromium's C++ vulnerability stream forever. A web app built on React gives every component access to the DOM, raw HTML escapes (`dangerouslySetInnerHTML`), third-party script ecosystems, and manually maintained headers that routinely drift from what the app actually fetches. Native mobile cross-platform frameworks spread permissions across native manifests, config plugins, and third-party native modules with no unified inventory of what the app can touch.

Exact starts from a different premise: **the same structural choices that buy cold-start speed and native fidelity also shrink the security perimeter.**

Because Contract compiles ahead of time into a static plan with no JavaScript in the view layer, a large class of UI injection bugs cannot be expressed. Because native hosts render with AppKit, UIKit, and a Rust layout kernel rather than an embedded browser, desktop and mobile apps do not carry tens of millions of lines of C++ rendering and JIT code. Because optional capabilities—TypeScript execution, `WKWebView`, GPU shaders, and the over-the-air updater—are separate artifacts linked only when declared, a simpler app carries a strictly smaller binary and attack surface. And because Exact requires every I/O capability to be declared up front in `grants`, security review moves from auditing scattered calls across a codebase to inspecting a short, enforced manifest whose rules are compiled directly into runtime guards and OS entitlements.

Just as important is what Exact does **not** claim. Exact's grant system is a **trusted-app capability boundary and defense-in-depth layer**, not a multi-tenant sandbox for hostile native code. It tightly constrains what Contract views, TypeScript data modules, and pure-JS dependencies can reach at runtime, and it eliminates entire classes of accidental vulnerability—redirect-laundered SSRF, symlink escapes, SQLite filesystem escapes, view-layer XSS, forgotten CSP headers, privilege-escalating OTA updates, and leaked dev hooks. When an application author deliberately writes custom Rust data crates, Swift/Kotlin native modules, or native view escape hatches (`hatch`), that code executes in-process with the same privileges as code in a native Swift or Kotlin app, and the operating system's sandbox is the enforcing boundary.

---

## Threat model and trust boundaries

| Asset or boundary | What Exact protects against | Real enforcer |
|---|---|---|
| **View layer (Contract)** | XSS, template/HTML injection, unsafe URL schemes (`javascript:`), unvalidated data shapes reaching UI | Contract compiler (`contract/`), schema validation at the data seam, DOM/native host emitters |
| **TypeScript app logic & pure-JS dependencies** | Ungranted network egress, redirect-based SSRF, cloud metadata access, path traversal and symlink escapes, SQLite filesystem escapes, dynamic code evaluation (`eval`/`Function`), ambient OS/Node access | Rust admission layer below Hermes (`grants/`, `filesystem/`, `vendor/ibex/`) on native; browser sandbox + derived CSP/`Permissions-Policy` + wrapper checks on web |
| **App process on native OS** | Compromised app code reaching user files, hardware, or other apps outside declared scope | OS sandbox (macOS App Sandbox / iOS sandbox / Android sandbox) + macOS Hardened Runtime, derived from `grants` |
| **Secrets and sessions** | Token leakage to view code, cross-origin credential leakage on redirects, JS-readable session tokens on the web | OS Keychain (`secret.keep`, optional biometric user-presence) + `{secret:name}` below the seam on native; `HttpOnly; Secure` `__Host-` cookies recommended on web |
| **Over-the-air updates (when enabled)** | Tampered bundles, downgrade/rollback attacks, cross-channel replay, equivocation, crash-loop bricking, privilege escalation via update | Ed25519 `verify_strict` over canonical envelopes (`update/`), monotonic sequence floor, baked compatibility ID and grant ceiling (or `deploy.store = "0"` to omit OTA entirely) |
| **Custom native code (Rust crates, Swift/Kotlin modules, hatches)** | *Out of scope for Exact's grant checker* — treated as first-party native code | OS sandbox, code signing, and code review |

---

## Execution surface and memory safety

### Native hosts vs. Electron and React Native

On macOS and iOS, Exact builds a native Swift executable (`AppKit` on macOS, `UIKit` on iOS, `CoreText` for text) statically linked to Exact's Rust core.

- **No Chromium, no V8, no Node.js.** Native apps do not bundle a browser engine or Node runtime. Apps that render web content opt into an `iframe` node, which lazy-loads `WKWebView` as an on-demand module wrapped inside an isolated inner `<iframe>` with explicit HTML `sandbox` attributes ([`host/apple/Sources/ExactWebViews/WebModule.swift`](host/apple/Sources/ExactWebViews/WebModule.swift)). Apps without `iframe` never link or initialize WebKit.
- **Compiler-enforced memory safety in the core.** The entire Contract compiler (`contract/*`), plan format ([`plan/src/lib.rs`](plan/src/lib.rs)), layout kernel ([`kernel/src/lib.rs`](kernel/src/lib.rs)), motion evaluator ([`motion/src/lib.rs`](motion/src/lib.rs)), router ([`route/src/lib.rs`](route/src/lib.rs)), bake pipeline ([`bake/src/lib.rs`](bake/src/lib.rs)), and non-test runner VM ([`runner/src/lib.rs`](runner/src/lib.rs)) compile with `#![forbid(unsafe_code)]`. `unsafe` Rust is restricted to thin OS/FFI boundaries (the Apple C ABI, the Hermes C++ shim, POSIX `*at` filesystem syscalls, and file locking in the update store).
- **Public Apple SDK APIs only.** Shipped Apple binaries use only documented public Apple APIs per [App Review Guideline 2.5.1](https://developer.apple.com/app-store/review/guidelines/#software-requirements), verified in CI ([`host/apple/inspect-gate.test.mjs`](host/apple/inspect-gate.test.mjs)).

### Optional, bytecode-only JavaScript execution

- **Zero JS when unused.** Apps whose data comes from declarative HTTP/GraphQL `source` blocks in Contract or from Rust data crates link no JavaScript engine at all.
- **No JIT compiler.** When an app uses TypeScript data sources (`app.ts`), build-time baking bundles the module with Rolldown and compiles it ahead of time via `hermesc` to Hermes bytecode (`.hbc`). Native hosts link `hermesvmlean`—the bytecode-only interpreter build of Hermes with no JIT—from SHA-256-pinned bundles authenticated against build receipts ([`vendor/ibex/crates/hermes-lean-sys/src/lib.rs`](vendor/ibex/crates/hermes-lean-sys/src/lib.rs)).
- **No runtime code generation or Node APIs.** On native hosts, `hermesvmlean` links no JavaScript parser or compiler, so `eval()` and `new Function()` fail natively; on the web, [`host/web-js/ts-fetch.js`](host/web-js/ts-fetch.js) shadows them for parity while the derived CSP (which omits `'unsafe-eval'`) is the hard browser enforcer. `setTimeout` refuses string callbacks on every host. There is no ambient `fs`, `child_process`, `net`, or host `process.env` in JS—only a minimal frozen `process` shim (`{ env: { NODE_ENV }, versions: {}, release: {} }`) for isomorphic npm libraries. The bundler hard-refuses `.node` native addons, surviving unresolved `node:*` imports, and dynamic `require`/`import`.

---

## Presentation/logic separation and web security

### Contract views vs. React/DOM rendering

- **Pure views, no HTML sinks.** Contract expressions are pure, non-recursive, and have no I/O or DOM access. There is no `innerHTML`, `outerHTML`, `insertAdjacentHTML`, or `dangerouslySetInnerHTML` in the authoring language or the web runtime (`host/web-js/`).
- **Closed schema boundary.** Data crosses from `app.ts` or Rust into the UI only as values conforming to declared closed `shape` types (`Value::conforms`), preventing unexpected fields or untyped objects from reaching view logic.
- **URL scheme filtering.** Navigation, links, `openURL`, and partitioned frames reject `javascript:` and other disallowed URL schemes.

### Web build, CSP, and session handling

- **Minimal client payload.** The default web target (`host/web-js/`) compiles Contract ahead of time into one ES module over a ~20 KB runtime driving the browser DOM directly, eliminating large framework dependency trees from the client.
- **Auto-derived security headers.** Exact's render server ([`host/render/src/csp.rs`](host/render/src/csp.rs), [`host/render/src/serve.rs`](host/render/src/serve.rs)) automatically derives:
  - `Content-Security-Policy` with `default-src 'self'`, `object-src 'none'`, `base-uri 'self'`, `frame-ancestors 'self'`, `script-src` admitting `'self'`, `'wasm-unsafe-eval'` (for optional WebAssembly modules, without `'unsafe-eval'` or `'unsafe-inline'`), and SHA-256 hashes for Exact's baked scripts, plus `connect-src` narrowed strictly to `'self'` and the origins declared in `net.fetch` and `net.websocket` grants (per [W3C CSP3](https://www.w3.org/TR/CSP3/)).
  - `Permissions-Policy` denying hardware features (`camera`, `microphone`, `geolocation`, `bluetooth`, `midi`, `serial`, `hid`, `usb`, sensors) unless the corresponding `device.*` grant is declared.
- **Credentials and secrets.** On native hosts, `secret.keep <name>` stores credentials in the OS Keychain (supporting optional biometric/user-presence locks via `user-presence`), and declarative sources can interpolate `{secret:name}` directly into request headers below the UI seam. On the web, because any browser-stored secret is origin-readable, Exact's session model recommends server-set `HttpOnly; Secure` `__Host-` cookies ([`docs/recipes/web-sessions.md`](docs/recipes/web-sessions.md), [RFC 6265](https://www.rfc-editor.org/rfc/rfc6265)).

---

## Capability-based grants and runtime enforcement

An Exact app has no ambient authority. Any capability beyond pure UI rendering must be declared in its `grants` specification (for example, `net.fetch https://api.example.com`, `fs.read app:/data`, `sqlite.open app:/data/app.db`, `secret.keep token`, `device.camera purpose.camera`).

### Runtime enforcement below JavaScript

On native hosts, every I/O operation passes through Rust admission checks ([`grants/src/lib.rs`](grants/src/lib.rs), [`vendor/ibex/crates/ibex2/src/boundary.rs`](vendor/ibex/crates/ibex2/src/boundary.rs)) before reaching any OS or network API:

- **Network (`net.fetch`, `net.websocket`):**
  - Exact origin tuple matching (`scheme`, normalized `host`, `port`), explicit subdomain wildcards (`https://*.example.com`), or explicit scheme grants (`https:`).
  - **Hop-by-hop redirect validation:** Native HTTP transports disable automatic platform redirects (for example, `NSURLSession` returns `nil` on redirect in [`vendor/ibex/crates/ibex2/src/transport/darwin_http.mm`](vendor/ibex/crates/ibex2/src/transport/darwin_http.mm)) so Rust validates every `3xx` hop against the grant set (`admit_hop` in [`vendor/ibex/crates/ibex2/src/stdlib/fetch.rs`](vendor/ibex/crates/ibex2/src/stdlib/fetch.rs)), blocking redirect-laundered SSRF.
  - **Cross-origin credential stripping:** Redirects across origins strip `Authorization`, `Cookie`, and `Proxy-Authorization` headers per the [WHATWG Fetch Standard](https://fetch.spec.whatwg.org/).
  - **Cloud metadata and local-network isolation:** `net.fetch local-network` explicitly refuses cloud instance metadata endpoints (`169.254.169.254`, its IPv4-mapped IPv6 form, and `[fd00:ec2::254]`; [`grants/src/local.rs`](grants/src/local.rs)). Development-only grants (`local-network development`) are refused in production bakes.
- **Filesystem (`fs.read`, `fs.write`):**
  - Scoped to virtual namespaces (`app:/data`, `app:/cache`, `app:/tmp`, read-only `bundle:/`, user-picked `doc:/`).
  - Paths are matched by whole path components and reject `.`, `..`, backslashes, and NUL bytes ([`grants/src/lib.rs`](grants/src/lib.rs)).
  - Native file access walks from owned directory file descriptors using `openat`, `mkdirat`, and `unlinkat` with `O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK`, rejecting symlinks and non-regular files (such as FIFOs or device nodes) to prevent symlink and TOCTOU escapes ([`filesystem/src/directory.rs`](filesystem/src/directory.rs)).
- **SQLite (`sqlite.open`):**
  - Enforced through SQLite's native authorizer callback ([`vendor/ibex/crates/ibex2-sqlite/`](vendor/ibex/crates/ibex2-sqlite/src/tests.rs)), refusing `ATTACH`, `DETACH`, `load_extension`, `writable_schema`, `temp_store_directory`, and any `PRAGMA` outside a narrow allow-list so SQL queries cannot escape the granted database file.

### Single source of truth for OS entitlements and auditability

Exact does not allow arbitrary free-form Apple entitlements or arbitrary Apple-namespace `Info.plist` keys ([`host/apple/plist.mjs`](host/apple/plist.mjs)). Instead, the build derives platform security metadata directly from `grants` and typed manifest fields:

- **macOS Developer ID (`exact release`):** Signs inside-out with Apple's [Hardened Runtime](https://developer.apple.com/documentation/security/hardened-runtime) (`--options runtime`), notarizes, staples, and adds only the entitlements required by declared grants (such as `com.apple.security.device.audio-input` for `device.microphone`).
- **macOS App Sandbox (`exact appstore`, `mac --sandbox`):** Derives exact [App Sandbox](https://developer.apple.com/documentation/security/app-sandbox) entitlements from `grants` and host capabilities ([`bake/src/sandbox.rs`](bake/src/sandbox.rs), [`host/apple/appstore.mjs`](host/apple/appstore.mjs)). Grants that cannot be expressed without temporary exceptions—such as `home:` paths, absolute filesystem paths, or `process.spawn` outside the bundle—are refused by name at build time.
- **iOS/macOS usage strings & privacy manifests:** Generates localized `InfoPlist.strings` usage descriptions from `device.*` grants and derives `PrivacyInfo.xcprivacy` required-reason declarations from retained binary imports and Objective-C selector references.
- **Reach table:** `deploy` dry runs print a single table summarizing every origin, filesystem scope, secret, and device capability the app can reach ([`bake/src/reach.rs`](bake/src/reach.rs)).

---

## Over-the-air updates and delivery

Over-the-air (OTA) updates are **strictly opt-in**:

- **Zero-OTA builds (`deploy.store.<platform> = "0"`):** Setting a platform's store level to `"0"` omits `exact-update` from the binary completely—no updater code is linked, no signing keys are embedded, and no update endpoint is contacted at runtime. Mac App Store builds (`exact appstore`) enforce `"0"` unconditionally to comply with [App Review Guideline 2.4.5(vii)](https://developer.apple.com/app-store/review/guidelines/#apps-for-mac).
- **Signed OTA builds (`deploy.store.<platform> = "A"`):**
  - **Strict cryptographic verification:** Update envelopes are verified with Ed25519 `verify_strict` ([RFC 8032](https://www.rfc-editor.org/rfc/rfc8032), `ed25519-dalek`) over deterministic canonical JSON (sorted UTF-8 keys, no whitespace, integers only; [`update/src/envelope.rs`](update/src/envelope.rs)). The signature binds the app ID, channel, compatibility ID, monotonic sequence number (`seq`), and SHA-256 digests of the plan, asset index, and module bytecode.
  - **Anti-rollback, equivocation, and crash recovery:** The update store enforces a monotonic `seq` floor (refusing downgrades), rejects conflicting digests for the same sequence, verifies every downloaded artifact's SHA-256 before activation, and automatically falls back to the last-known-good bundle or embedded entry zero on crash loops ([`update/src/store.rs`](update/src/store.rs)).
  - **Immutable grant ceiling:** The app's `grantCeiling`, host metadata, runtime ABI, and native module roster are hashed into the binary's `compatibilityId` ([`bake/src/compat.rs`](bake/src/compat.rs)). A downloaded update cannot add a grant, open a new network origin, request a new device permission, or deliver native code; any privilege expansion requires shipping a new signed native binary.
  - **Production trust separation:** `EXACT_UPDATE_TRUST=production` enforces authenticated receipts and embedded verification keys and refuses development origins.

---

## Development and agent surfaces excluded from production

Exact ships a deterministic 10-operation agent driver (`scripts/agent.mjs`), visual inspection mode, and live dev reload. None of this apparatus belongs in shipped binaries:

- **Compiled out on Apple:** [`host/apple/Package.swift`](host/apple/Package.swift) defines `EXACT_AGENT`, `EXACT_INSPECT`, and `EXACT_ATTACH` only for non-production builds (`EXACT_UPDATE_TRUST != "production"`). All inspection types, attach transports, and dev-only hooks sit behind `#if` guards, verified automatically by [`host/apple/inspect-gate.test.mjs`](host/apple/inspect-gate.test.mjs), which checks both source gating and production build artifacts.
- **Dev server DNS-rebinding guard:** [`host/web/dev.mjs`](host/web/dev.mjs) rejects unrecognized `Host` headers with HTTP `421` (`cache-control: no-store`) to prevent local DNS-rebinding attacks against the dev loop.

---

## Comparison with other application stacks

| Dimension | Electron (macOS) | React (Web) | React Native | Native Swift (macOS) | **Exact** |
|---|---|---|---|---|---|
| **Rendering / JIT surface** | Bundled Chromium + V8 JIT + Node.js | User's browser | Native views + Hermes (no JIT) + JSI bridge | Native AppKit / SwiftUI | **AppKit/UIKit + Rust core (`#![forbid(unsafe_code)]`)** + optional lean Hermes (no JIT); ~20 KB DOM ES module on web |
| **Ambient JS OS authority** | Full Node APIs unless sandbox + `contextIsolation` + preload are all hardened | Browser origin sandbox | Exposed via linked native modules | Full OS access (bounded by App Sandbox) | **Default-deny `grants` enforced in Rust**; no Node APIs, no `eval`/`Function` |
| **View injection / XSS** | DOM + `innerHTML` / `dangerouslySetInnerHTML` | DOM + `dangerouslySetInnerHTML` | Native views driven by JS | Native views | **Pure static Contract views**, no JS/HTML sinks, closed `shape` validation |
| **Permissions & CSP hygiene** | Manual plist, entitlements, and CSP | Manual CSP and `Permissions-Policy` | Manual plist / config plugins | Manual plist and entitlements | **Single `grants` manifest** derives entitlements, plist, privacy manifests, CSP, `Permissions-Policy`, reach table |
| **Dev tooling in production** | Must strip devtools / inspect flags | Must strip dev builds | Must strip Metro / dev menu | `#if DEBUG` | **`EXACT_AGENT` / `EXACT_INSPECT` / `EXACT_ATTACH` compiled out** and CI-checked |
| **OTA updates** | Full binary / ASAR auto-updaters | Redeploy origin | JS bundle updates (CodePush / EAS) | Sparkle or App Store | **Opt-in (`"0"` omits updater)**; `"A"` Ed25519-signed + **immutable grant ceiling** |
| **Ecosystem maturity & audits** | Mature, high Chromium CVE volume | Mature | Mature | Platform gold standard | **Pre-1.0, no third-party audit yet** (open-source MIT; small, auditable core) |

---

## Known boundaries, caveats, and current maturity

Security evaluation depends on knowing where guarantees end:

1. **Native escape hatches are bounded by the OS, not by Exact.** Custom Rust data crates (`data/`), Swift/Kotlin native modules, and native view access hatches (`hatch`) run as native code in the app's process. They declare grants so OS entitlements and the reach table stay accurate, but Exact's grant checker cannot intercept direct OS calls made by native code. For apps that use custom native code, treat them with the same review bar as a native Swift or Kotlin app and enable the OS sandbox.
2. **Web runtime boundary.** On the web, `app.ts` executes in the browser's JavaScript realm rather than behind a separate Rust host process. Exact's web wrappers enforce grant checks on `fetch` and storage and derive strict CSP and `Permissions-Policy` headers, but the hard containment boundary on the web is the browser sandbox, CSP, and Same-Origin Policy—the same boundary as a React app, with tighter defaults and fewer sinks.
3. **JavaScript package supply chain.** `app.ts` may import pure-JS npm packages. Standard dependency hygiene (pinned `bun.lock`, package review) still applies. On native hosts, Exact reduces the blast radius of a compromised pure-JS dependency by denying Node APIs, `eval`/`Function`, and ungranted network/file/secret access.
4. **Pre-1.0 maturity and audits.** Exact is MIT-licensed and open source, but it is pre-1.0, changes daily, and has **not yet undergone an external third-party security audit**. There is no versioned LTS or backported CVE release stream yet; fixes land on `main` (see [SECURITY.md](SECURITY.md) and [`issues/`](issues/)).
5. **OTA key rotation.** When `deploy.store = "A"` is enabled today, verification keys are flat Ed25519 public keys baked into the binary, so rotating or revoking a signing key requires shipping a new binary. A root-signed, expiring trust-document design for key retirement and revocation is designed but not yet shipped. Organizations that do not want an OTA surface should build with `deploy.store.<platform> = "0"`.
6. **Platform maturity.** Web, macOS, iOS, Linux, and Android are the primary working hosts. Windows is early and does not yet ship an update store.

---

## Reporting vulnerabilities

Do not open a public issue for a security vulnerability. Follow the disclosure process in [SECURITY.md](SECURITY.md).
