# Async work in a Rust data source on the web

`Request::continuation` runs only in linked native hosts (`exact_runner::HostWork`). Across the Rust Wasm seam (web JS and native `wasmi` live updates, LLP 1029.000 §3), closures cannot cross the bytes ABI or survive replacement, so `Answer::Later(Request::continuation::<Self>(...))` is refused. `wasm_bindgen_futures::spawn_local` is refused because it bypasses grants, `fail fetch`, cancellation, the agent clock, baking and reload.

Chain Exact's portable host requests instead; they work on every host and stay testable with `fail fetch` and `clock settle`.

## Multi-step requests (`answer` → `parse`)

`parse` returns `Result<Answer, DataError>` and can return `Answer::Later(next_request)` to continue:

```rust
impl DataSource for MyApp {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }

    fn answer(&mut self, store: &mut Store, source: &str, _: &[Value]) -> Result<Answer, DataError> {
        match source {
            "sync" => {
                let cursor = store.get("sync.cursor").unwrap_or_default();
                Ok(Answer::Later(Request::get(&format!("https://api.example.com/items?cursor={cursor}"))))
            }
            _ => Err(DataError::UnknownSource(source.into())),
        }
    }

    fn parse(&mut self, store: &mut Store, source: &str, _: &[Value], outcome: Outcome) -> Result<Answer, DataError> {
        match (source, outcome) {
            ("sync", Outcome::Response(res)) if res.status == 200 => {
                let page = decode_page(&res.body)?;
                if let Some(next) = page.next_cursor {
                    store.set("sync.cursor", &next)?;
                    return Ok(Answer::Later(Request::get(&format!("https://api.example.com/items?cursor={next}"))));
                }
                store.set("sync.revision", &page.revision)?;
                Ok(Answer::Now(page.into_value()))
            }
            _ => Err(DataError::Unavailable("unexpected outcome".into())),
        }
    }
}
```

## Patterns and pitfalls

- **Re-asking dependents:** write shared state via `store.set(...)` or `exact_data::storage`; mutating a Rust field does not notify the session.
- **Parallel items (e.g. encrypted thumbnails):** declare one resource per item (`Request::get` + decrypt in `parse`); Exact overlaps resource reads on every host.
- **Sign-in & push:** use `Request::auth` for OAuth (`docs/recipes/oauth.md`), and `Answer::stream(Request::get("wss://..."))` (or SSE/long-poll) for push whose `parse` updates the value or `Store`.
- **Randomness & time (no `wasm-bindgen`):** Exact links `getrandom` 0.3/0.4 via its custom backend (`exact_data.{random, agent_seed}`, deterministic under `--seed`) and provides `exact_data::time::{monotonic_ms, unix_ms}` over `exact_clock.{now, epoch}`. Drop `wasm_js`/`js`/`wasmbind` features and `web-time`; `__wbindgen_*` imports are refused.
- **Native-only continuations:** gate with `#[cfg(not(target_arch = "wasm32"))]`.
