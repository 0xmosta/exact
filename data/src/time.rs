//! Portable monotonic and wall-clock time for Rust data sources
//! (LLP 1069.005 D5, LLP 1195.000 D2).
//!
//! On native hosts, [`monotonic_ms`] and [`unix_ms`] read the runner's
//! deterministic clock on [`Store`] and mark the call as clock-tainted so bake
//! and static renders never freeze time-dependent answers. On `wasm32`, they
//! read the host's closed `exact_clock.{now, epoch}` imports, which carry the
//! same clock and host-side tainting across web JS, web `--wasm`, SSR, and
//! `wasmi`.

use exact_runner::Store;

/// Elapsed milliseconds since launch on the runner's clock, marking this answer
/// as clock-tainted (LLP 1195.000 D2).
pub fn monotonic_ms(store: &Store) -> f64 {
    store.observe_clock();
    #[cfg(target_arch = "wasm32")]
    {
        platform::now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        store.clock_ms()
    }
}

/// Wall-clock Unix milliseconds (`epoch_at_zero + clock_ms`) on the runner's
/// clock, marking this answer as clock-tainted (LLP 1195.000 D2).
pub fn unix_ms(store: &Store) -> f64 {
    store.observe_clock();
    #[cfg(target_arch = "wasm32")]
    {
        platform::epoch() + platform::now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        store.epoch_at_zero() + store.clock_ms()
    }
}

/// Ambient elapsed milliseconds since launch without a [`Store`] handle (for
/// helper crates that replace `web-time` on `wasm32`). On `wasm32`, reads
/// `exact_clock.now` and triggers host-side clock tainting.
pub fn ambient_monotonic_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        platform::now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::OnceLock;
        use std::time::Instant;
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        ORIGIN.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
    }
}

/// Ambient wall-clock Unix milliseconds without a [`Store`] handle (for helper
/// crates that replace `web-time` or `chrono/wasmbind` on `wasm32`). On
/// `wasm32`, reads `exact_clock.{epoch, now}` and triggers host-side clock
/// tainting.
pub fn ambient_unix_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        platform::epoch() + platform::now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
    }
}

#[cfg(target_arch = "wasm32")]
mod platform {
    #[link(wasm_import_module = "exact_clock")]
    extern "C" {
        #[link_name = "now"]
        fn host_now() -> f64;
        #[link_name = "epoch"]
        fn host_epoch() -> f64;
    }

    pub(super) fn now() -> f64 {
        // SAFETY: host import returning elapsed runner milliseconds.
        unsafe { host_now() }
    }

    pub(super) fn epoch() -> f64 {
        // SAFETY: host import returning launch Unix epoch at clock 0.
        unsafe { host_epoch() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_clock_reads_mark_taint_and_return_runner_clock() {
        let mut store = Store::default();
        store.set_clock_ms(250.5);
        store.set_epoch_at_zero(1_767_225_600_000.0);
        assert_eq!(monotonic_ms(&store), 250.5);
        assert_eq!(unix_ms(&store), 1_767_225_600_250.5);
        assert_eq!(store.clock_reads(), 2);
    }
}
