//! Custom `getrandom` 0.3/0.4 backend for `wasm32-unknown-unknown` Rust data
//! modules (LLP 1069.005 D5, expo/exact#2840).
//!
//! When built with `--cfg getrandom_backend="custom"`, any transitive crate
//! calling `getrandom 0.3` or `0.4` resolves `__getrandom_v03_custom` here.
//! Under `--seed`, draws come from an isolated `"rust-ambient"` ChaCha20
//! substream so crate RNG never shifts explicit `exact_data::crypto` (`"rust"`)
//! draws. Outside agent mode, draws fill via the host's `exact_data.random`
//! import in chunks of at most 65,536 bytes.

use std::sync::{Mutex, OnceLock};

const MAX_CHUNK: usize = 65_536;

#[link(wasm_import_module = "exact_data")]
extern "C" {
    fn random(ptr: *mut u8, len: usize);
    fn agent_seed() -> f64;
}

/// RFC 8439 ChaCha20 keystream matching `exact_data::crypto::AgentStream`,
/// keyed with `seed` and nonce `"rust-ambient"` (12 bytes) so ambient crate
/// draws are deterministic under `--seed` without colliding with `"rust"`.
struct AmbientStream {
    state: [u32; 16],
    block: [u8; 64],
    used: usize,
}

impl AmbientStream {
    fn new(seed: u64) -> Self {
        let mut key = [0u8; 32];
        key[..8].copy_from_slice(&seed.to_le_bytes());
        let nonce = *b"rust-ambient";
        let word = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let mut state = [0u32; 16];
        state[..4].copy_from_slice(&[0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);
        for i in 0..8 {
            state[4 + i] = word(&key[i * 4..]);
        }
        state[12] = 0;
        for i in 0..3 {
            state[13 + i] = word(&nonce[i * 4..]);
        }
        Self {
            state,
            block: [0; 64],
            used: 64,
        }
    }

    fn next_block(&mut self) {
        let mut x = self.state;
        fn quarter(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
            x[a] = x[a].wrapping_add(x[b]);
            x[d] = (x[d] ^ x[a]).rotate_left(16);
            x[c] = x[c].wrapping_add(x[d]);
            x[b] = (x[b] ^ x[c]).rotate_left(12);
            x[a] = x[a].wrapping_add(x[b]);
            x[d] = (x[d] ^ x[a]).rotate_left(8);
            x[c] = x[c].wrapping_add(x[d]);
            x[b] = (x[b] ^ x[c]).rotate_left(7);
        }
        for _ in 0..10 {
            quarter(&mut x, 0, 4, 8, 12);
            quarter(&mut x, 1, 5, 9, 13);
            quarter(&mut x, 2, 6, 10, 14);
            quarter(&mut x, 3, 7, 11, 15);
            quarter(&mut x, 0, 5, 10, 15);
            quarter(&mut x, 1, 6, 11, 12);
            quarter(&mut x, 2, 7, 8, 13);
            quarter(&mut x, 3, 4, 9, 14);
        }
        for (i, word) in x.iter().enumerate() {
            let out = word.wrapping_add(self.state[i]).to_le_bytes();
            self.block[i * 4..i * 4 + 4].copy_from_slice(&out);
        }
        self.state[12] = self.state[12].wrapping_add(1);
        self.used = 0;
    }

    fn fill(&mut self, out: &mut [u8]) {
        for byte in out {
            if self.used == 64 {
                self.next_block();
            }
            *byte = self.block[self.used];
            self.used += 1;
        }
    }
}

static AMBIENT: OnceLock<Option<Mutex<AmbientStream>>> = OnceLock::new();

fn ambient_stream() -> &'static Option<Mutex<AmbientStream>> {
    AMBIENT.get_or_init(|| {
        // SAFETY: pure host import querying the drive's seed (-1 if none).
        let seed = unsafe { agent_seed() };
        (seed >= 0.0).then(|| Mutex::new(AmbientStream::new(seed as u64)))
    })
}

/// Custom backend hook invoked by `getrandom` 0.3 and 0.4 on `wasm32` when
/// `--cfg getrandom_backend="custom"` is active.
///
/// # Safety
/// `dest` must be valid for writes of `len` bytes, as guaranteed by `getrandom`.
#[no_mangle]
unsafe extern "Rust" fn __getrandom_v03_custom(
    dest: *mut u8,
    len: usize,
) -> Result<(), core::num::NonZeroI32> {
    if len == 0 {
        return Ok(());
    }
    // Zero-initialize before forming a `&mut [u8]` slice (`dest` may be uninit).
    core::ptr::write_bytes(dest, 0, len);
    let buf = core::slice::from_raw_parts_mut(dest, len);
    if let Some(stream) = ambient_stream() {
        stream.lock().unwrap_or_else(|e| e.into_inner()).fill(buf);
        return Ok(());
    }
    for chunk in buf.chunks_mut(MAX_CHUNK) {
        random(chunk.as_mut_ptr(), chunk.len());
    }
    Ok(())
}
