//! Cryptographically verified delivered OTA cohorts and handle-confined asset
//! reads for widget rendering and timeline refresh (LLP 1126.003 D8).

use super::Module;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Maximum bytes read from a confined widget asset or `app:/` raster file.
pub const MAX_CONFINED_BYTES: u64 = 8 * 1024 * 1024;

/// Authenticated update policy baked into the binary (`compat.json` + embedded
/// `app.plan`), used by `:widgets` to cryptographically verify delivered OTA
/// envelopes before loading widget plans, TypeScript modules, or assets.
pub struct BakedUpdates {
    baked: exact_update::Baked,
    fingerprint: String,
}

impl BakedUpdates {
    /// Parse and validate `compat.json` against the baked `app.plan`.
    pub fn from_compat(compat: &str, plan: &[u8]) -> Option<Self> {
        use sha2::{Digest, Sha256};
        let baked = exact_update::Baked::from_compat(compat, plan).ok()?;
        let mut h = Sha256::new();
        h.update(compat.as_bytes());
        h.update([0u8]);
        h.update(plan);
        let mut fingerprint = String::with_capacity(64);
        for b in h.finalize() {
            use std::fmt::Write;
            let _ = write!(&mut fingerprint, "{b:02x}");
        }
        Some(Self { baked, fingerprint })
    }
}

fn valid_rel_parts(rel: &str) -> Option<Vec<&str>> {
    // Allow internal host prefixes (e.g. `data/exact/<appId>/data/`) on top of an
    // authored `app:/` URI that already satisfied `MAX_APP_PATH_BYTES`.
    if rel.is_empty()
        || rel.len() > exact_runner::storage::MAX_APP_PATH_BYTES + 512
        || rel.contains('\0')
        || rel.contains('\\')
    {
        return None;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|p| exact_runner::storage::validate_component(p).is_err())
    {
        return None;
    }
    Some(parts)
}

#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    len: i64,
    mtime_sec: i64,
    mtime_nsec: i64,
    ctime_sec: i64,
    ctime_nsec: i64,
}

#[cfg(unix)]
fn file_stamp(st: &libc::stat) -> FileStamp {
    FileStamp {
        dev: st.st_dev as u64,
        ino: st.st_ino as u64,
        len: st.st_size as i64,
        mtime_sec: st.st_mtime as i64,
        mtime_nsec: st.st_mtime_nsec as i64,
        ctime_sec: st.st_ctime as i64,
        ctime_nsec: st.st_ctime_nsec as i64,
    }
}

#[cfg(unix)]
struct DirHandle {
    fd: std::os::fd::OwnedFd,
}

#[cfg(not(unix))]
struct DirHandle {
    path: PathBuf,
}

#[cfg(unix)]
#[allow(unsafe_code)]
impl DirHandle {
    fn open_confined(base: &Path, segs: &[&str]) -> Option<Self> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;

        let c_base = CString::new(base.as_os_str().as_bytes()).ok()?;
        let base_fd = unsafe {
            libc::open(
                c_base.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if base_fd < 0 {
            return None;
        }
        let mut dir = unsafe { OwnedFd::from_raw_fd(base_fd) };
        for seg in segs {
            let c_seg = CString::new(*seg).ok()?;
            let next = unsafe {
                libc::openat(
                    dir.as_raw_fd(),
                    c_seg.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if next < 0 {
                return None;
            }
            dir = unsafe { OwnedFd::from_raw_fd(next) };
        }
        Some(Self { fd: dir })
    }

    fn open_sub_dir(&self, seg: &str) -> Option<Self> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let c_seg = CString::new(seg).ok()?;
        let next = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                c_seg.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if next < 0 {
            return None;
        }
        Some(Self {
            fd: unsafe { OwnedFd::from_raw_fd(next) },
        })
    }

    fn open_file(&self, parts: &[&str], max_bytes: u64) -> Option<(std::fs::File, u64)> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        if parts.is_empty() {
            return None;
        }
        let (dirs, leaf) = parts.split_at(parts.len() - 1);
        let mut owned: Option<OwnedFd> = None;
        for seg in dirs {
            let parent_fd = owned
                .as_ref()
                .map_or_else(|| self.fd.as_raw_fd(), AsRawFd::as_raw_fd);
            let c_seg = CString::new(*seg).ok()?;
            let next = unsafe {
                libc::openat(
                    parent_fd,
                    c_seg.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if next < 0 {
                return None;
            }
            owned = Some(unsafe { OwnedFd::from_raw_fd(next) });
        }
        let parent_fd = owned
            .as_ref()
            .map_or_else(|| self.fd.as_raw_fd(), AsRawFd::as_raw_fd);
        let c_leaf = CString::new(leaf[0]).ok()?;
        let file_fd = unsafe {
            libc::openat(
                parent_fd,
                c_leaf.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if file_fd < 0 {
            return None;
        }
        let file = unsafe { std::fs::File::from_raw_fd(file_fd) };
        let meta = file.metadata().ok()?;
        if !meta.file_type().is_file() || meta.len() > max_bytes {
            return None;
        }
        Some((file, meta.len()))
    }

    fn has_entry_nofollow(&self, name: &str) -> bool {
        use std::ffi::CString;
        use std::os::fd::AsRawFd;
        let Ok(c_name) = CString::new(name) else {
            return true;
        };
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        unsafe {
            libc::fstatat(
                self.fd.as_raw_fd(),
                c_name.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            ) == 0
        }
    }

    fn stat_self(&self) -> Option<(u64, u64)> {
        use std::os::fd::AsRawFd;
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(self.fd.as_raw_fd(), &mut st) } != 0 {
            return None;
        }
        Some((st.st_dev as u64, st.st_ino as u64))
    }

    fn stat_regular(&self, name: &str) -> Option<FileStamp> {
        use std::ffi::CString;
        use std::os::fd::AsRawFd;
        let c_name = CString::new(name).ok()?;
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe {
            libc::fstatat(
                self.fd.as_raw_fd(),
                c_name.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return None;
        }
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return None;
        }
        Some(file_stamp(&st))
    }
}

#[cfg(not(unix))]
impl DirHandle {
    fn open_confined(base: &Path, segs: &[&str]) -> Option<Self> {
        let base_meta = std::fs::symlink_metadata(base).ok()?;
        if !base_meta.file_type().is_dir() {
            return None;
        }
        let mut current = base.to_path_buf();
        for seg in segs {
            current.push(seg);
            if !std::fs::symlink_metadata(&current)
                .ok()?
                .file_type()
                .is_dir()
            {
                return None;
            }
        }
        Some(Self { path: current })
    }

    fn open_sub_dir(&self, seg: &str) -> Option<Self> {
        Self::open_confined(&self.path, &[seg])
    }

    fn open_file(&self, parts: &[&str], max_bytes: u64) -> Option<(std::fs::File, u64)> {
        if parts.is_empty() {
            return None;
        }
        let mut current = self.path.clone();
        for seg in parts {
            current.push(seg);
            if std::fs::symlink_metadata(&current)
                .ok()?
                .file_type()
                .is_symlink()
            {
                return None;
            }
        }
        let file = std::fs::File::open(&current).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.file_type().is_file() || meta.len() > max_bytes {
            return None;
        }
        Some((file, meta.len()))
    }

    fn has_entry_nofollow(&self, name: &str) -> bool {
        std::fs::symlink_metadata(self.path.join(name)).is_ok()
    }
}

enum OtaOpenError {
    Unavailable,
    TimedOut,
}

impl DirHandle {
    fn read_file(&self, parts: &[&str], max_bytes: u64) -> Option<Vec<u8>> {
        self.read_file_with_deadline(parts, max_bytes, None).ok()
    }

    fn read_file_with_deadline(
        &self,
        parts: &[&str],
        max_bytes: u64,
        deadline: Option<Instant>,
    ) -> Result<Vec<u8>, OtaOpenError> {
        use std::io::Read;
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(OtaOpenError::TimedOut);
        }
        let (mut file, len) = self
            .open_file(parts, max_bytes)
            .ok_or(OtaOpenError::Unavailable)?;
        let mut out = Vec::with_capacity(len.min(max_bytes) as usize);
        let mut buf = [0u8; 65_536];
        loop {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(OtaOpenError::TimedOut);
            }
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if (out.len() as u64).saturating_add(n as u64) > max_bytes {
                        return Err(OtaOpenError::Unavailable);
                    }
                    out.extend_from_slice(&buf[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(OtaOpenError::Unavailable),
            }
        }
        Ok(out)
    }
}

/// Read a regular file at relative path `rel` strictly beneath `base`,
/// refusing symlinks at `base` and every traversed component via handle-based
/// `openat(..., O_NOFOLLOW)`, and refusing files larger than `max_bytes`.
pub fn read_confined(base: &Path, rel: &str, max_bytes: u64) -> Option<Vec<u8>> {
    let parts = valid_rel_parts(rel)?;
    DirHandle::open_confined(base, &[])?.read_file(&parts, max_bytes)
}

/// One verified delivered generation's widget files, loaded together so a
/// partial generation never mixes with embedded bytes (LLP 1126.003 D8).
pub struct DeliveredCohort {
    /// `plans/<kind>.plan`.
    pub plan: Vec<u8>,
    /// `typescript/app.module.json` when the entry pairs a TypeScript module.
    pub receipt: Option<String>,
    /// `typescript/app.hbc` when the entry pairs a TypeScript module.
    pub bytecode: Option<Vec<u8>>,
}

impl DeliveredCohort {
    /// The cohort's paired TypeScript module, when both halves were loaded.
    pub fn module(&self) -> Option<Module<'_>> {
        Some(Module {
            receipt: self.receipt.as_deref()?,
            bytecode: self.bytecode.as_deref()?,
        })
    }
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

struct VerifiedOta {
    assets_dir: DirHandle,
    roster: std::collections::BTreeMap<String, (String, u64)>,
}

#[cfg(unix)]
#[derive(PartialEq, Eq)]
struct CachedOtaKey {
    store_root: PathBuf,
    rel_gen_dir: String,
    baked_fingerprint: String,
    entry_dir: (u64, u64),
    assets_dir: (u64, u64),
    exact_json: FileStamp,
    assets_json: FileStamp,
}

#[cfg(unix)]
struct CachedOta {
    key: CachedOtaKey,
    ota: Arc<VerifiedOta>,
}

#[cfg(unix)]
static VERIFIED_OTA_CACHE: Mutex<Option<CachedOta>> = Mutex::new(None);

/// Walk from `store_root` (`noBackupFilesDir`) along `rel_gen_dir`
/// (`.../entries/<entry_sha>/assets`) using `openat(..., O_NOFOLLOW)` on every
/// component, then cryptographically authenticate `exact.json` (Ed25519
/// signature, stream identity, seq floor, and canonical envelope digest) and
/// `assets.json` against the binary's baked update policy (`baked`).
///
/// Reuses the most recently verified `Arc<VerifiedOta>` on Unix when the
/// confined `entry_dir`, `assets_dir`, `exact.json`, `assets.json` stamps and
/// baked fingerprint all match, avoiding repeated Ed25519 and manifest parsing
/// across raster lookups while still verifying every asset's SHA-256 on read.
fn open_verified_ota(
    store_root: &Path,
    rel_gen_dir: &str,
    baked: &BakedUpdates,
    deadline: Option<Instant>,
) -> Result<Arc<VerifiedOta>, OtaOpenError> {
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return Err(OtaOpenError::TimedOut);
    }
    if !baked.baked.store_linked {
        return Err(OtaOpenError::Unavailable);
    }
    let segs = valid_rel_parts(rel_gen_dir).ok_or(OtaOpenError::Unavailable)?;
    if segs.len() < 3 {
        return Err(OtaOpenError::Unavailable);
    }
    let n = segs.len();
    if segs[n - 3] != "entries" || !is_sha256_hex(segs[n - 2]) || segs[n - 1] != "assets" {
        return Err(OtaOpenError::Unavailable);
    }
    let entry_sha = segs[n - 2];
    let entry_dir =
        DirHandle::open_confined(store_root, &segs[..n - 1]).ok_or(OtaOpenError::Unavailable)?;
    let assets_dir = entry_dir
        .open_sub_dir("assets")
        .ok_or(OtaOpenError::Unavailable)?;

    #[cfg(unix)]
    let cache_key = (|| -> Option<CachedOtaKey> {
        Some(CachedOtaKey {
            store_root: store_root.to_path_buf(),
            rel_gen_dir: rel_gen_dir.to_string(),
            baked_fingerprint: baked.fingerprint.clone(),
            entry_dir: entry_dir.stat_self()?,
            assets_dir: assets_dir.stat_self()?,
            exact_json: entry_dir.stat_regular("exact.json")?,
            assets_json: entry_dir.stat_regular("assets.json")?,
        })
    })();

    #[cfg(unix)]
    if let Some(ref key) = cache_key {
        let guard = VERIFIED_OTA_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.as_ref() {
            if cached.key == *key {
                return Ok(Arc::clone(&cached.ota));
            }
        }
    }

    let env_raw = entry_dir.read_file_with_deadline(
        &["exact.json"],
        exact_update::MAX_ENVELOPE_BYTES as u64,
        deadline,
    )?;
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return Err(OtaOpenError::TimedOut);
    }
    let mut envelope =
        exact_update::Envelope::parse(&env_raw).map_err(|_| OtaOpenError::Unavailable)?;
    if envelope.digest != entry_sha
        || envelope.app_id != baked.baked.embedded.app_id
        || envelope.stream.compatibility_id != baked.baked.embedded.compatibility_id
        || envelope.stream.channel != baked.baked.embedded.channel
        || envelope
            .stream
            .app
            .as_ref()
            .is_some_and(|app| *app != baked.baked.embedded.app_id)
        || envelope.stream.seq < baked.baked.embedded.seq
    {
        return Err(OtaOpenError::Unavailable);
    }
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return Err(OtaOpenError::TimedOut);
    }
    baked
        .baked
        .embedded
        .verify(&envelope)
        .map_err(|_| OtaOpenError::Unavailable)?;

    let index = envelope.index.as_ref().ok_or(OtaOpenError::Unavailable)?;
    if index.card.bytes > exact_update::MAX_ASSET_INDEX_BYTES as u64 {
        return Err(OtaOpenError::Unavailable);
    }
    let index_raw =
        entry_dir.read_file_with_deadline(&["assets.json"], index.card.bytes, deadline)?;
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return Err(OtaOpenError::TimedOut);
    }
    envelope
        .read_index(&index_raw)
        .map_err(|_| OtaOpenError::Unavailable)?;

    let mut roster = std::collections::BTreeMap::new();
    for (i, card) in envelope
        .assets()
        .map_err(|_| OtaOpenError::Unavailable)?
        .into_iter()
        .enumerate()
    {
        if (i & 63) == 0 && deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(OtaOpenError::TimedOut);
        }
        if roster
            .insert(card.name.clone(), (card.sha256.clone(), card.bytes))
            .is_some()
        {
            return Err(OtaOpenError::Unavailable);
        }
    }
    let ota = Arc::new(VerifiedOta { assets_dir, roster });
    #[cfg(unix)]
    if let Some(key) = cache_key {
        let mut guard = VERIFIED_OTA_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(CachedOta {
            key,
            ota: Arc::clone(&ota),
        });
    }
    Ok(ota)
}

impl VerifiedOta {
    /// Read one asset from the verified roster, checking `deadline` between chunks
    /// so slow storage cannot overrun widget refresh/render budgets.
    /// - `Ok(Some(bytes))`: asset is listed and passed handle-confined size + SHA-256 verification.
    /// - `Ok(None)`: asset is absent from the signed roster (intentional tombstone).
    /// - `Err(msg)`: roster-listed asset is missing, oversized, symlinked, digest-mismatched, or timed out.
    fn read_asset_with_deadline(
        &self,
        name: &str,
        max_bytes: u64,
        deadline: Option<Instant>,
    ) -> Result<Option<Vec<u8>>, String> {
        use sha2::{Digest, Sha256};
        use std::io::Read;

        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(format!("delivered asset `{name}` timed out"));
        }
        let Some((expected_sha, expected_bytes)) = self.roster.get(name) else {
            return Ok(None);
        };
        if *expected_bytes > max_bytes {
            return Err(format!("delivered asset `{name}` exceeds size limit"));
        }
        let parts = valid_rel_parts(name)
            .ok_or_else(|| format!("invalid delivered asset name `{name}`"))?;
        let (mut file, len) = self
            .assets_dir
            .open_file(&parts, *expected_bytes)
            .ok_or_else(|| format!("delivered asset `{name}` could not be read"))?;
        if len != *expected_bytes {
            return Err(format!("delivered asset `{name}` size mismatch"));
        }
        let mut out = Vec::with_capacity(*expected_bytes as usize);
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 65_536];
        loop {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(format!("delivered asset `{name}` timed out"));
            }
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if (out.len() as u64).saturating_add(n as u64) > *expected_bytes {
                        return Err(format!("delivered asset `{name}` exceeds declared size"));
                    }
                    hasher.update(&buf[..n]);
                    out.extend_from_slice(&buf[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(format!("delivered asset `{name}` read failed")),
            }
        }
        if out.len() as u64 != *expected_bytes {
            return Err(format!("delivered asset `{name}` truncated"));
        }
        let mut hex = String::with_capacity(64);
        for b in hasher.finalize() {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        if hex != *expected_sha {
            return Err(format!("delivered asset `{name}` digest mismatch"));
        }
        Ok(Some(out))
    }

    fn verify_asset_streaming(
        &self,
        name: &str,
        max_bytes: u64,
        deadline: Option<Instant>,
    ) -> bool {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return false;
        }
        let Some((expected_sha, expected_bytes)) = self.roster.get(name) else {
            return false;
        };
        if *expected_bytes > max_bytes {
            return false;
        }
        let Some(parts) = valid_rel_parts(name) else {
            return false;
        };
        let Some((mut file, len)) = self.assets_dir.open_file(&parts, *expected_bytes) else {
            return false;
        };
        if len != *expected_bytes {
            return false;
        }
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 65_536];
        let mut total = 0u64;
        loop {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return false;
            }
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    total = total.saturating_add(n as u64);
                    if total > *expected_bytes {
                        return false;
                    }
                    hasher.update(&buf[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return false,
            }
        }
        if total != *expected_bytes {
            return false;
        }
        let mut hex = String::with_capacity(64);
        for b in hasher.finalize() {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        hex == *expected_sha
    }
}

/// Read one asset `rel` from a delivered OTA generation beneath `store_root` at
/// `rel_gen_dir`, authenticating the envelope against `baked`, verifying roster
/// membership and SHA-256 digest via handle-confined `openat(..., O_NOFOLLOW)`.
///
/// Returns `Ok(None)` for intentional tombstones (absent from the signed roster),
/// `Ok(Some(bytes))` for verified files, and `Err(...)` when the cohort or a
/// roster-listed file fails integrity verification so callers can fall back cleanly.
/// Like [`read_verified_ota_asset`], bounding envelope verification and chunked
/// asset reading against `deadline` so slow storage cannot overrun widget budgets.
pub fn read_verified_ota_asset_with_deadline(
    store_root: &Path,
    rel_gen_dir: &str,
    rel: &str,
    max_bytes: u64,
    baked: &BakedUpdates,
    deadline: Option<Instant>,
) -> Result<Option<Vec<u8>>, String> {
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return Err(format!("delivered asset `{rel}` timed out"));
    }
    let ota = match open_verified_ota(store_root, rel_gen_dir, baked, deadline) {
        Ok(ota) => ota,
        Err(OtaOpenError::TimedOut) => return Err(format!("delivered asset `{rel}` timed out")),
        Err(OtaOpenError::Unavailable) if deadline.is_some_and(|d| Instant::now() >= d) => {
            return Err(format!("delivered asset `{rel}` timed out"));
        }
        Err(OtaOpenError::Unavailable) => return Err("delivered cohort unavailable".to_string()),
    };
    ota.read_asset_with_deadline(rel, max_bytes, deadline)
}

/// Read one asset `rel` from a delivered OTA generation beneath `store_root` at
/// `rel_gen_dir`, authenticating the envelope against `baked` and verifying roster
/// membership and SHA-256 digest via handle-confined `openat(..., O_NOFOLLOW)`.
pub fn read_verified_ota_asset(
    store_root: &Path,
    rel_gen_dir: &str,
    rel: &str,
    max_bytes: u64,
    baked: &BakedUpdates,
) -> Result<Option<Vec<u8>>, String> {
    read_verified_ota_asset_with_deadline(store_root, rel_gen_dir, rel, max_bytes, baked, None)
}

/// One verified delivered generation's widget plan paired with its
/// authenticated asset handle, so layout resolves declared fonts from the same
/// signed cohort rather than embedded assets.
pub struct DeliveredPlan {
    /// `plans/<kind>.plan`.
    pub plan: Vec<u8>,
    ota: Arc<VerifiedOta>,
}

impl DeliveredPlan {
    /// Build a selected-generation asset resolver backed by this cohort's
    /// signed roster and handle-confined `openat(..., O_NOFOLLOW)` directory
    /// descriptor. Absent names are tombstones (`Ok(None)`) and never fall
    /// through to `embedded_root`; corrupt or tampered roster entries refuse
    /// the cohort.
    pub fn assets(&self, embedded_root: &Path) -> crate::image::Assets {
        self.assets_with_deadline(embedded_root, None)
    }

    /// Like [`DeliveredPlan::assets`], bounding each authenticated asset/font
    /// read against `deadline` so slow storage cannot overrun widget render budgets.
    pub fn assets_with_deadline(
        &self,
        embedded_root: &Path,
        deadline: Option<std::time::Instant>,
    ) -> crate::image::Assets {
        let ota = Arc::clone(&self.ota);
        let cache: Mutex<std::collections::BTreeMap<String, Result<Arc<[u8]>, String>>> =
            Mutex::new(std::collections::BTreeMap::new());
        let resolver: crate::image::AssetResolver = Arc::new(move |name: &str| {
            let mut resolved = cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = resolved.get(name) {
                return hit.clone().map(Some);
            }
            match ota.read_asset_with_deadline(name, exact_update::MAX_FILE_BYTES as u64, deadline)
            {
                Ok(None) => Ok(None),
                Ok(Some(bytes)) => {
                    let arc: Arc<[u8]> = Arc::from(bytes);
                    resolved.insert(name.to_string(), Ok(Arc::clone(&arc)));
                    Ok(Some(arc))
                }
                Err(e) => {
                    if !e.ends_with(" timed out") {
                        resolved.insert(name.to_string(), Err(e.clone()));
                    }
                    Err(e)
                }
            }
        });
        crate::image::Assets::selected(embedded_root.to_path_buf(), resolver)
    }
}

/// Load a widget's plan from a cryptographically verified delivered generation
/// beneath `store_root` at `rel_gen_dir` for rendering, authenticating the
/// envelope, plan, and any paired TypeScript module without retaining 32 MiB of
/// bytecode in RAM.
pub fn load_delivered_plan(
    store_root: &Path,
    rel_gen_dir: &str,
    kind: &str,
    needs_module: bool,
    baked: &BakedUpdates,
) -> Option<DeliveredPlan> {
    load_delivered_plan_with_deadline(store_root, rel_gen_dir, kind, needs_module, baked, None)
}

/// Like [`load_delivered_plan`], bounding envelope, plan, and paired-module
/// verification against `deadline` so slow storage never starves the widget worker.
pub fn load_delivered_plan_with_deadline(
    store_root: &Path,
    rel_gen_dir: &str,
    kind: &str,
    needs_module: bool,
    baked: &BakedUpdates,
    deadline: Option<Instant>,
) -> Option<DeliveredPlan> {
    if deadline.is_some_and(|d| Instant::now() >= d) || !exact_plan::entry_identifier(kind) {
        return None;
    }
    let ota = open_verified_ota(store_root, rel_gen_dir, baked, deadline).ok()?;
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return None;
    }
    // Never pair a delivered plan with the embedded Rust `$data` when the update carries a Rust module.
    if !needs_module
        && (ota.roster.keys().any(|k| k.starts_with("rust/"))
            || ota.assets_dir.has_entry_nofollow("rust"))
    {
        return None;
    }
    let plan = ota
        .read_asset_with_deadline(&format!("plans/{kind}.plan"), 32 << 20, deadline)
        .ok()??;
    if needs_module
        && (!ota.verify_asset_streaming("typescript/app.module.json", 1 << 20, deadline)
            || !ota.verify_asset_streaming("typescript/app.hbc", 32 << 20, deadline))
    {
        return None;
    }
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return None;
    }
    Some(DeliveredPlan { plan, ota })
}

/// Load a widget's plan (and paired TypeScript module when `needs_module`) from
/// a cryptographically verified delivered generation beneath `store_root` at
/// `rel_gen_dir`. Returns `None` if the signed envelope, asset roster, or any
/// required file is missing, unsigned, unlisted, oversized, digest-mismatched,
/// or traverses a symlink.
pub fn load_delivered_cohort(
    store_root: &Path,
    rel_gen_dir: &str,
    kind: &str,
    needs_module: bool,
    baked: &BakedUpdates,
) -> Option<DeliveredCohort> {
    load_delivered_cohort_with_deadline(store_root, rel_gen_dir, kind, needs_module, baked, None)
}

/// Like [`load_delivered_cohort`], stopping early if `deadline` is reached.
pub fn load_delivered_cohort_with_deadline(
    store_root: &Path,
    rel_gen_dir: &str,
    kind: &str,
    needs_module: bool,
    baked: &BakedUpdates,
    deadline: Option<Instant>,
) -> Option<DeliveredCohort> {
    if deadline.is_some_and(|d| Instant::now() >= d) || !exact_plan::entry_identifier(kind) {
        return None;
    }
    let ota = open_verified_ota(store_root, rel_gen_dir, baked, deadline).ok()?;
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return None;
    }
    if !needs_module
        && (ota.roster.keys().any(|k| k.starts_with("rust/"))
            || ota.assets_dir.has_entry_nofollow("rust"))
    {
        return None;
    }
    let plan = ota
        .read_asset_with_deadline(&format!("plans/{kind}.plan"), 32 << 20, deadline)
        .ok()??;
    if !needs_module {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return None;
        }
        return Some(DeliveredCohort {
            plan,
            receipt: None,
            bytecode: None,
        });
    }
    let receipt_bytes = ota
        .read_asset_with_deadline("typescript/app.module.json", 1 << 20, deadline)
        .ok()??;
    let receipt = String::from_utf8(receipt_bytes).ok()?;
    let bytecode = ota
        .read_asset_with_deadline("typescript/app.hbc", 32 << 20, deadline)
        .ok()??;
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return None;
    }
    Some(DeliveredCohort {
        plan,
        receipt: Some(receipt),
        bytecode: Some(bytecode),
    })
}
