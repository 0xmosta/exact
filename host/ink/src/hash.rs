//! Fast non-cryptographic hashing: `FxHasher` for small integer/tuple map keys,
//! and runtime-detected hardware Castagnoli CRC32C (`crc32c` / `Crc32cHasher`)
//! for multi-byte keys, shader caches, and paragraph fingerprints.
//!
//! Hardware dispatch uses compile-time ARMv8 CRC32C when `target_feature = "crc"`
//! is enabled (such as macOS and iOS Simulator), runtime
//! `is_aarch64_feature_detected!("crc")` on other ARM64 targets (Android, Linux,
//! and baseline iOS/tvOS), runtime `is_x86_feature_detected!("sse4.2")` on x86-64
//! targets, and a bit-exact slice-by-4 Castagnoli scalar fallback everywhere else.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Fast multiplicative hasher for trusted internal integer/tuple keys.
#[derive(Default)]
pub struct FxHasher(u64);

const FX_K: u64 = 0x517cc1b727220a95;

impl Hasher for FxHasher {
    #[inline(always)]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            let word = u64::from_ne_bytes(bytes[..8].try_into().unwrap());
            self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(FX_K);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let word = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64;
            self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(FX_K);
            bytes = &bytes[4..];
        }
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(FX_K);
        }
    }

    #[inline(always)]
    fn write_u8(&mut self, i: u8) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(i)).wrapping_mul(FX_K);
    }

    #[inline(always)]
    fn write_u16(&mut self, i: u16) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(i)).wrapping_mul(FX_K);
    }

    #[inline(always)]
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(i)).wrapping_mul(FX_K);
    }

    #[inline(always)]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(FX_K);
    }

    #[inline(always)]
    fn write_usize(&mut self, i: usize) {
        self.0 = (self.0.rotate_left(5) ^ (i as u64)).wrapping_mul(FX_K);
    }
}

/// Hash map using [`FxHasher`] for trusted internal keys.
pub type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;
/// Hash set using [`FxHasher`] for trusted internal keys.
pub type FxSet<K> = HashSet<K, BuildHasherDefault<FxHasher>>;

// --- Castagnoli CRC32C (polynomial 0x82F6_3B78) ---
// Targets with compile-time ARMv8 CRC32C never call the scalar fallback; keep
// the scalar table only where runtime/portable fallback is needed and under tests.
#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "crc"))))]
mod scalar {
    const CRC32C_POLY: u32 = 0x82F6_3B78;

    const fn make_crc32c_tables() -> [[u32; 256]; 4] {
        let mut t = [[0u32; 256]; 4];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut bit = 0;
            while bit < 8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ CRC32C_POLY
                } else {
                    c >> 1
                };
                bit += 1;
            }
            t[0][i] = c;
            i += 1;
        }
        let mut i = 0;
        while i < 256 {
            let mut c = t[0][i];
            let mut k = 1;
            while k < 4 {
                c = (c >> 8) ^ t[0][(c & 0xff) as usize];
                t[k][i] = c;
                k += 1;
            }
            i += 1;
        }
        t
    }

    static CRC32C_TABLES: [[u32; 256]; 4] = make_crc32c_tables();

    #[inline(always)]
    pub(super) fn u8_step(crc: u32, b: u8) -> u32 {
        (crc >> 8) ^ CRC32C_TABLES[0][((crc as u8) ^ b) as usize]
    }

    #[inline(always)]
    pub(super) fn u16_step(crc: u32, v: u16) -> u32 {
        let crc = u8_step(crc, v as u8);
        u8_step(crc, (v >> 8) as u8)
    }

    #[inline(always)]
    pub(super) fn u32_step(crc: u32, v: u32) -> u32 {
        let c = crc ^ v;
        CRC32C_TABLES[3][(c & 0xff) as usize]
            ^ CRC32C_TABLES[2][((c >> 8) & 0xff) as usize]
            ^ CRC32C_TABLES[1][((c >> 16) & 0xff) as usize]
            ^ CRC32C_TABLES[0][(c >> 24) as usize]
    }

    #[inline(always)]
    pub(super) fn u64_step(crc: u32, v: u64) -> u32 {
        let crc = u32_step(crc, v as u32);
        u32_step(crc, (v >> 32) as u32)
    }

    pub(super) fn raw(mut crc: u32, mut bytes: &[u8]) -> u32 {
        while bytes.len() >= 8 {
            let w = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            crc = u64_step(crc, w);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let w = u32::from_le_bytes(bytes[..4].try_into().unwrap());
            crc = u32_step(crc, w);
            bytes = &bytes[4..];
        }
        if bytes.len() >= 2 {
            let w = u16::from_le_bytes(bytes[..2].try_into().unwrap());
            crc = u16_step(crc, w);
            bytes = &bytes[2..];
        }
        if let Some(&b) = bytes.first() {
            crc = u8_step(crc, b);
        }
        crc
    }

    pub(super) fn lanes(mut lo: u32, mut hi: u32, mut bytes: &[u8]) -> (u32, u32) {
        let len = bytes.len() as u64;
        while bytes.len() >= 16 {
            let w0 = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            let w1 = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
            lo = u64_step(lo, w0);
            hi = u64_step(hi, w1);
            bytes = &bytes[16..];
        }
        if bytes.len() >= 8 {
            let w = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            lo = u64_step(lo, w);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let w = u32::from_le_bytes(bytes[..4].try_into().unwrap());
            hi = u32_step(hi, w);
            bytes = &bytes[4..];
        }
        if bytes.len() >= 2 {
            let w = u16::from_le_bytes(bytes[..2].try_into().unwrap());
            hi = u16_step(hi, w);
            bytes = &bytes[2..];
        }
        if let Some(&b) = bytes.first() {
            hi = u8_step(hi, b);
        }
        lo = u64_step(lo, len);
        (lo, hi)
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "crc")]
unsafe fn crc32c_raw_arm64(mut crc: u32, mut bytes: &[u8]) -> u32 {
    use core::arch::aarch64::{__crc32cb, __crc32cd, __crc32ch, __crc32cw};
    while bytes.len() >= 8 {
        let w = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        crc = __crc32cd(crc, w);
        bytes = &bytes[8..];
    }
    if bytes.len() >= 4 {
        let w = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        crc = __crc32cw(crc, w);
        bytes = &bytes[4..];
    }
    if bytes.len() >= 2 {
        let w = u16::from_le_bytes(bytes[..2].try_into().unwrap());
        crc = __crc32ch(crc, w);
        bytes = &bytes[2..];
    }
    if let Some(&b) = bytes.first() {
        crc = __crc32cb(crc, b);
    }
    crc
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "crc")]
unsafe fn crc32c_lanes_arm64(mut lo: u32, mut hi: u32, mut bytes: &[u8]) -> (u32, u32) {
    use core::arch::aarch64::{__crc32cb, __crc32cd, __crc32ch, __crc32cw};
    let len = bytes.len() as u64;
    while bytes.len() >= 16 {
        let w0 = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        let w1 = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        lo = __crc32cd(lo, w0);
        hi = __crc32cd(hi, w1);
        bytes = &bytes[16..];
    }
    if bytes.len() >= 8 {
        let w = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        lo = __crc32cd(lo, w);
        bytes = &bytes[8..];
    }
    if bytes.len() >= 4 {
        let w = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        hi = __crc32cw(hi, w);
        bytes = &bytes[4..];
    }
    if bytes.len() >= 2 {
        let w = u16::from_le_bytes(bytes[..2].try_into().unwrap());
        hi = __crc32ch(hi, w);
        bytes = &bytes[2..];
    }
    if let Some(&b) = bytes.first() {
        hi = __crc32cb(hi, b);
    }
    lo = __crc32cd(lo, len);
    (lo, hi)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.2")]
unsafe fn crc32c_raw_sse42(mut crc: u32, mut bytes: &[u8]) -> u32 {
    use core::arch::x86_64::{_mm_crc32_u16, _mm_crc32_u32, _mm_crc32_u64, _mm_crc32_u8};
    while bytes.len() >= 8 {
        let w = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        crc = _mm_crc32_u64(u64::from(crc), w) as u32;
        bytes = &bytes[8..];
    }
    if bytes.len() >= 4 {
        let w = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        crc = _mm_crc32_u32(crc, w);
        bytes = &bytes[4..];
    }
    if bytes.len() >= 2 {
        let w = u16::from_le_bytes(bytes[..2].try_into().unwrap());
        crc = _mm_crc32_u16(crc, w);
        bytes = &bytes[2..];
    }
    if let Some(&b) = bytes.first() {
        crc = _mm_crc32_u8(crc, b);
    }
    crc
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.2")]
unsafe fn crc32c_lanes_sse42(mut lo: u32, mut hi: u32, mut bytes: &[u8]) -> (u32, u32) {
    use core::arch::x86_64::{_mm_crc32_u16, _mm_crc32_u32, _mm_crc32_u64, _mm_crc32_u8};
    let len = bytes.len() as u64;
    while bytes.len() >= 16 {
        let w0 = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        let w1 = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        lo = _mm_crc32_u64(u64::from(lo), w0) as u32;
        hi = _mm_crc32_u64(u64::from(hi), w1) as u32;
        bytes = &bytes[16..];
    }
    if bytes.len() >= 8 {
        let w = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        lo = _mm_crc32_u64(u64::from(lo), w) as u32;
        bytes = &bytes[8..];
    }
    if bytes.len() >= 4 {
        let w = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        hi = _mm_crc32_u32(hi, w);
        bytes = &bytes[4..];
    }
    if bytes.len() >= 2 {
        let w = u16::from_le_bytes(bytes[..2].try_into().unwrap());
        hi = _mm_crc32_u16(hi, w);
        bytes = &bytes[2..];
    }
    if let Some(&b) = bytes.first() {
        hi = _mm_crc32_u8(hi, b);
    }
    lo = _mm_crc32_u64(u64::from(lo), len) as u32;
    (lo, hi)
}

#[cfg(all(target_arch = "aarch64", not(target_feature = "crc")))]
#[inline]
fn has_arm64_crc() -> bool {
    use std::sync::atomic::{AtomicU8, Ordering};
    static DETECTED: AtomicU8 = AtomicU8::new(0);
    match DETECTED.load(Ordering::Relaxed) {
        2 => true,
        1 => false,
        _ => {
            let supported = std::arch::is_aarch64_feature_detected!("crc");
            DETECTED.store(if supported { 2 } else { 1 }, Ordering::Relaxed);
            supported
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn has_x86_sse42() -> bool {
    use std::sync::atomic::{AtomicU8, Ordering};
    static DETECTED: AtomicU8 = AtomicU8::new(0);
    match DETECTED.load(Ordering::Relaxed) {
        2 => true,
        1 => false,
        _ => {
            let supported = std::arch::is_x86_feature_detected!("sse4.2");
            DETECTED.store(if supported { 2 } else { 1 }, Ordering::Relaxed);
            supported
        }
    }
}

/// Update an un-inverted CRC32C accumulator with `bytes` using hardware
/// instructions when supported by the CPU, or a bit-exact scalar fallback.
#[inline]
pub fn crc32c_raw(crc: u32, bytes: &[u8]) -> u32 {
    #[cfg(all(target_arch = "aarch64", target_feature = "crc"))]
    {
        // SAFETY: `target_feature = "crc"` guarantees ARMv8 CRC32C instructions.
        unsafe { crc32c_raw_arm64(crc, bytes) }
    }
    #[cfg(all(target_arch = "aarch64", not(target_feature = "crc")))]
    {
        if has_arm64_crc() {
            // SAFETY: Runtime feature detection verified ARMv8 CRC support.
            unsafe { crc32c_raw_arm64(crc, bytes) }
        } else {
            scalar::raw(crc, bytes)
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if has_x86_sse42() {
            // SAFETY: Runtime feature detection verified SSE4.2 support.
            unsafe { crc32c_raw_sse42(crc, bytes) }
        } else {
            scalar::raw(crc, bytes)
        }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        scalar::raw(crc, bytes)
    }
}

/// Standard RFC 3720 / iSCSI Castagnoli CRC32C checksum.
#[inline]
pub fn crc32c(bytes: &[u8]) -> u32 {
    !crc32c_raw(!0u32, bytes)
}

#[inline]
fn crc32c_lanes(lo: u32, hi: u32, bytes: &[u8]) -> (u32, u32) {
    #[cfg(all(target_arch = "aarch64", target_feature = "crc"))]
    {
        // SAFETY: `target_feature = "crc"` guarantees ARMv8 CRC32C instructions.
        unsafe { crc32c_lanes_arm64(lo, hi, bytes) }
    }
    #[cfg(all(target_arch = "aarch64", not(target_feature = "crc")))]
    {
        if has_arm64_crc() {
            // SAFETY: Runtime feature detection verified ARMv8 CRC support.
            unsafe { crc32c_lanes_arm64(lo, hi, bytes) }
        } else {
            scalar::lanes(lo, hi, bytes)
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if has_x86_sse42() {
            // SAFETY: Runtime feature detection verified SSE4.2 support.
            unsafe { crc32c_lanes_sse42(lo, hi, bytes) }
        } else {
            scalar::lanes(lo, hi, bytes)
        }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        scalar::lanes(lo, hi, bytes)
    }
}

/// Fast 64-bit `Hasher` backed by two interleaved Castagnoli CRC32C lanes.
/// Produces bit-exact identical hashes across hardware CRC32C/SSE4.2 and scalar.
pub struct Crc32cHasher {
    lo: u32,
    hi: u32,
}

impl Default for Crc32cHasher {
    #[inline(always)]
    fn default() -> Self {
        Self::new()
    }
}

impl Crc32cHasher {
    /// Creates a new `Crc32cHasher` with deterministic initial seeds.
    #[inline(always)]
    pub const fn new() -> Self {
        Self {
            lo: 0x9E37_79B9,
            hi: 0x85EB_CA6B,
        }
    }

    #[inline(always)]
    fn mix_u64(&mut self, v: u64) {
        #[cfg(all(target_arch = "aarch64", target_feature = "crc"))]
        {
            // SAFETY: `target_feature = "crc"` guarantees ARMv8 CRC32C instructions.
            unsafe {
                self.lo = core::arch::aarch64::__crc32cd(self.lo, v);
                self.hi = core::arch::aarch64::__crc32cd(self.hi, v.rotate_right(32));
            }
        }
        #[cfg(all(target_arch = "aarch64", not(target_feature = "crc")))]
        {
            if has_arm64_crc() {
                #[target_feature(enable = "crc")]
                unsafe fn step(lo: u32, hi: u32, v: u64) -> (u32, u32) {
                    (
                        core::arch::aarch64::__crc32cd(lo, v),
                        core::arch::aarch64::__crc32cd(hi, v.rotate_right(32)),
                    )
                }
                // SAFETY: Runtime feature detection verified ARMv8 CRC support.
                let (lo, hi) = unsafe { step(self.lo, self.hi, v) };
                self.lo = lo;
                self.hi = hi;
            } else {
                self.lo = scalar::u64_step(self.lo, v);
                self.hi = scalar::u64_step(self.hi, v.rotate_right(32));
            }
        }
        #[cfg(target_arch = "x86_64")]
        {
            if has_x86_sse42() {
                #[target_feature(enable = "sse4.2")]
                unsafe fn step(lo: u32, hi: u32, v: u64) -> (u32, u32) {
                    (
                        core::arch::x86_64::_mm_crc32_u64(u64::from(lo), v) as u32,
                        core::arch::x86_64::_mm_crc32_u64(u64::from(hi), v.rotate_right(32)) as u32,
                    )
                }
                // SAFETY: Runtime feature detection verified SSE4.2 support.
                let (lo, hi) = unsafe { step(self.lo, self.hi, v) };
                self.lo = lo;
                self.hi = hi;
            } else {
                self.lo = scalar::u64_step(self.lo, v);
                self.hi = scalar::u64_step(self.hi, v.rotate_right(32));
            }
        }
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
        {
            self.lo = scalar::u64_step(self.lo, v);
            self.hi = scalar::u64_step(self.hi, v.rotate_right(32));
        }
    }
}

impl Hasher for Crc32cHasher {
    #[inline(always)]
    fn finish(&self) -> u64 {
        let mut x = (u64::from(self.hi) << 32) | u64::from(self.lo);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (lo, hi) = crc32c_lanes(self.lo, self.hi, bytes);
        self.lo = lo;
        self.hi = hi;
    }

    #[inline(always)]
    fn write_u8(&mut self, i: u8) {
        self.mix_u64(u64::from(i));
    }

    #[inline(always)]
    fn write_u16(&mut self, i: u16) {
        self.mix_u64(u64::from(i));
    }

    #[inline(always)]
    fn write_u32(&mut self, i: u32) {
        self.mix_u64(u64::from(i));
    }

    #[inline(always)]
    fn write_u64(&mut self, i: u64) {
        self.mix_u64(i);
    }

    #[inline(always)]
    fn write_usize(&mut self, i: usize) {
        self.mix_u64(i as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_matches_rfc3720_standard_vector() {
        assert_eq!(crc32c(b"123456789"), 0xe306_9283);
        assert_eq!(!scalar::raw(!0u32, b"123456789"), 0xe306_9283);
        assert_eq!(crc32c(b""), 0);
    }

    #[test]
    fn hardware_crc32c_matches_scalar_for_all_lengths_and_alignments() {
        let data: Vec<u8> = (0..192u8)
            .map(|i| i.wrapping_mul(37).wrapping_add(13))
            .collect();
        for start in 0..16 {
            for len in 0..=160 {
                let slice = &data[start..start + len];
                let hw = crc32c_raw(0x1234_5678, slice);
                let sw = scalar::raw(0x1234_5678, slice);
                assert_eq!(hw, sw, "crc32c_raw mismatch at start={start} len={len}");

                let hw_lanes = crc32c_lanes(0x9E37_79B9, 0x85EB_CA6B, slice);
                let sw_lanes = scalar::lanes(0x9E37_79B9, 0x85EB_CA6B, slice);
                assert_eq!(
                    hw_lanes, sw_lanes,
                    "crc32c_lanes mismatch at start={start} len={len}"
                );
            }
        }
        // Verify Crc32cHasher integer mixing matches scalar bit-for-bit.
        let mut h = Crc32cHasher::new();
        let (mut slo, mut shi) = (0x9E37_79B9u32, 0x85EB_CA6Bu32);
        for v in [0u64, 1, 0xdead_beef_cafe_babe, u64::MAX] {
            h.write_u64(v);
            slo = scalar::u64_step(slo, v);
            shi = scalar::u64_step(shi, v.rotate_right(32));
        }
        assert_eq!((h.lo, h.hi), (slo, shi));
    }

    #[test]
    fn crc32c_hasher_distinguishes_split_boundaries() {
        let mut a = Crc32cHasher::new();
        a.write(b"ab");
        a.write(b"c");
        let mut b = Crc32cHasher::new();
        b.write(b"a");
        b.write(b"bc");
        assert_ne!(a.finish(), b.finish());
    }
}
