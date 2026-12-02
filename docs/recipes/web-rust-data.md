# Async work in a Rust data source on the web

`Request::continuation` runs only in linked native hosts (`exact_runner::HostWork`). Across the Rust Wasm module seam (web JS and native `wasmi` live updates, LLP 1029.000 §3), closures cannot cross the bytes ABI or survive replacement, so `Answer::Later(Request::continuation::<Self>(...))` is refused. `wasm_bindgen_futures::spawn_local` is likewise unsupported because it bypasses grants, `fail fetch`, cancellation, the agent clock, baking, and reload.

Chain Exact's portable host requests instead. They work on every host and remain testable with `fail fetch` and `clock settle`.

## Multi-step requests (`answer` → `parse`)

`parse` returns `Result<Answer, DataError>`, so it can return `Answer::Later(next_request)` to continue a workflow:

```rust
impl DataSource for MyApp {
    fn answer(&mut self, store: &mut Store, source: &str, _: &[Value]) -> Result<Answer, DataError> {
        match source {
            "sync" => {
                let cursor = store.get("sync.cursor").unwrap_or_default();
                Ok(Answer::Later(Request::get(&format!("https://api.example.com/items?cursor={cursor}"))))
            }
            _ => Err(DataError::UnknownSource(source.into())),
        }
    }

    fn parse(&mut self, store: &mut Store, source: &str, outcome: Outcome) -> Result<Answer, DataError> {
        match (source, outcome) {
            ("sync", Outcome::Response(res)) if res.status == 200 => {
                let page = decode_page(&res.body)?;
                if let Some(next) = page.next_cursor {
                    store.set("sync.cursor", &next);
                    return Ok(Answer::Later(Request::get(&format!("https://api.example.com/items?cursor={next}"))));
                }
                store.set("sync.revision", &page.revision);
                Ok(Answer::Now(page.into_value()))
            }
            _ => Err(DataError::Unavailable("unexpected outcome".into())),
        }
    }
}
```

## Patterns and pitfalls

- **Re-asking dependents:** write shared state with `store.set(...)` or `exact_data::storage`. Mutating a Rust field inside the module does **not** notify the session.
- **Parallel items (e.g. encrypted thumbnails):** declare one resource per item (`Request::get` + decrypt in `parse`); Exact overlaps resource reads on every host.
- **Sign-in & push:** use `Request::auth` for interactive OAuth (`docs/recipes/oauth.md`), and `Answer::stream(Request::get("wss://..."))` (or SSE/long-poll) for server push whose `parse` updates the value or `Store`.
- **Randomness and time (no `wasm-bindgen`):** Exact links `getrandom` 0.3/0.4 through its custom backend (`exact_data.{random, agent_seed}` with deterministic `--seed` support) and provides `exact_data::time::{monotonic_ms, unix_ms}` over `exact_clock.{now, epoch}`. Drop `wasm_js` / `js` / `wasmbind` features and `web-time`; `__wbindgen_*` imports are refused at build and load time.
- **Native-only continuations:** gate native-only branches with `#[cfg(not(target_arch = "wasm32"))]`.
