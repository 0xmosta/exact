//! Bounded in-memory cache of parsed Contract ASTs, keyed by content digest,
//! source id, and view-range mode. Reuses unchanged files across repeated loads
//! in the same process (such as `exact-web-js compile-serve` and multi-entry
//! builds). Only clean parses are cached so error diagnostics stay fresh.

use contract_syntax::{File, Partial};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

const MAX_ENTRIES: usize = 512;

#[derive(Hash, PartialEq, Eq)]
struct Key {
    digest: String,
    source_id: u32,
    view_ranges: bool,
}

#[derive(Default)]
struct Cache {
    tick: u64,
    entries: HashMap<Key, (u64, Arc<File>)>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

/// Whether `EXACT_NO_CACHE` disables caching for this process.
pub(crate) fn disabled() -> bool {
    std::env::var_os("EXACT_NO_CACHE").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Parse `src` with `source_id`, reusing a cached AST when `digest` matches.
pub(crate) fn parse(
    src: &str,
    digest: &str,
    source_id: u32,
    view_ranges: bool,
) -> Result<File, Partial> {
    if !disabled() {
        let key = Key {
            digest: digest.to_owned(),
            source_id,
            view_ranges,
        };
        if let Ok(mut guard) = cache().lock() {
            let next_tick = guard.tick.wrapping_add(1);
            if let Some((used, file)) = guard.entries.get_mut(&key) {
                *used = next_tick;
                let cloned = (**file).clone();
                guard.tick = next_tick;
                return Ok(cloned);
            }
        }
    }

    let parsed = if view_ranges {
        contract_syntax::parse_source_with_view_ranges(src, source_id)
    } else {
        contract_syntax::parse_source_partial(src, source_id)
    };

    if let Ok(ref file) = parsed {
        if !disabled() {
            let key = Key {
                digest: digest.to_owned(),
                source_id,
                view_ranges,
            };
            if let Ok(mut guard) = cache().lock() {
                guard.tick = guard.tick.wrapping_add(1);
                let tick = guard.tick;
                if guard.entries.len() >= MAX_ENTRIES && !guard.entries.contains_key(&key) {
                    if let Some(oldest) =
                        guard
                            .entries
                            .iter()
                            .min_by_key(|(_, (t, _))| *t)
                            .map(|(k, _)| Key {
                                digest: k.digest.clone(),
                                source_id: k.source_id,
                                view_ranges: k.view_ranges,
                            })
                    {
                        guard.entries.remove(&oldest);
                    }
                }
                guard.entries.insert(key, (tick, Arc::new(file.clone())));
            }
        }
    }

    parsed
}

#[cfg(test)]
pub(crate) fn len() -> usize {
    cache().lock().map(|g| g.entries.len()).unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn clear() {
    if let Ok(mut guard) = cache().lock() {
        guard.entries.clear();
        guard.tick = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_clean_ast_isolates_key_fields_and_skips_syntax_errors() {
        clear();
        let valid = "component App\n  view\n    text \"hello\"\n";
        let first = parse(valid, "digest-a", 1, false).expect("clean parse");
        let second = parse(valid, "digest-a", 1, false).expect("cached parse");
        assert_eq!(first, second);
        assert!(len() >= 1);

        // Distinct source_id and view_ranges must not collide on the same digest.
        let other_id = parse(valid, "digest-a", 2, false).expect("source 2 parse");
        assert_eq!(other_id.components[0].span.source_id, 2);
        assert_eq!(first.components[0].span.source_id, 1);

        let with_ranges = parse(valid, "digest-a", 1, true).expect("view ranges parse");
        assert!(!with_ranges.names.view_ranges.is_empty());
        assert!(first.names.view_ranges.is_empty());

        // Syntax errors are never cached so fresh diagnostics are always computed.
        let before = len();
        let bad = "component App\n  view\n    text (\n";
        assert!(parse(bad, "digest-bad", 1, false).is_err());
        assert_eq!(len(), before);
    }
}
