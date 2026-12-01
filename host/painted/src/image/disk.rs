//! Remote image responses kept across launches (LLP 1011 §2, "The disk
//! cache"), as Apple's `URLCache` keeps them: a 200 its cache headers let a
//! cache store (RFC 9111, the executor's [`exact_executor::freshness_of`]),
//! shown from here while fresh or within its `stale-while-revalidate` window,
//! and validated with its `ETag` or `Last-Modified` once stale.
//!
//! One file per URL, named by the SHA-256 of the URL: a short text head (the
//! URL, when it was received, how long it took, the body's length, an entry
//! token and the headers freshness reads), a blank line, then the body. It is written to a
//! temporary file and renamed over the old one, so a process killed midway
//! leaves the previous entry or none. Least recently used first out, to a byte
//! cap; a file's modification time is its last use, so the order outlives the
//! process. Every error here is a miss: the network answers instead.
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Apple's `URLCache` disk capacity for images (`RasterInput.swift`).
pub(super) const DISK_BYTES: u64 = 64 << 20;

/// The headers kept with a body: what freshness and validation read, and
/// nothing else (no `Set-Cookie` reaches the disk).
const KEPT: [&str; 7] = [
    "date",
    "age",
    "cache-control",
    "expires",
    "etag",
    "last-modified",
    "vary",
];

const VERSION: &str = "exact-image-cache 3";
/// The longest head read back; a longer one is never written.
const MAX_HEAD: usize = 16 << 10;

/// A stored response's head: its kept headers, when it was received (since
/// the epoch) and how long after it was asked for. The request's values of
/// the headers its `Vary` names are kept among them, as `>name`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Head {
    pub headers: Vec<(String, String)>,
    pub received: Duration,
    pub delay: Duration,
}
impl Head {
    /// `headers` answering a request that sent `sent`.
    pub fn of(
        headers: &[(String, String)],
        sent: &[(&str, &str)],
        received: SystemTime,
        delay: Duration,
    ) -> Self {
        let mut head = Self {
            headers: (headers.iter())
                .filter(|(name, _)| KEPT.iter().any(|k| name.eq_ignore_ascii_case(k)))
                .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
                .collect(),
            received: received.duration_since(UNIX_EPOCH).unwrap_or_default(),
            delay,
        };
        let mut selecting: Vec<(String, String)> = Vec::new();
        for name in head.varied() {
            let key = format!(">{name}");
            if selecting.iter().any(|(k, _)| k == &key) {
                continue;
            }
            if let Some(value) = sent_value(sent, &name) {
                selecting.push((key, value.to_owned()));
            }
        }
        head.headers.extend(selecting);
        head
    }
    /// This head freshened by a 304's headers (RFC 9111 §4.3.4): each kept
    /// header it carries replaces the stored ones. The stored `Date` and `Age`
    /// go either way, as they describe the old exchange's timing. None when
    /// the 304 names another representation: an `ETag`, or with none a
    /// `Last-Modified`, other than the stored one.
    pub fn refreshed(
        &self,
        headers: &[(String, String)],
        sent: &[(&str, &str)],
        received: SystemTime,
        delay: Duration,
    ) -> Option<Self> {
        let fresh = Head::of(headers, sent, received, delay);
        let same = match (fresh.get("etag"), fresh.get("last-modified")) {
            (Some(etag), _) => self.get("etag") == Some(etag),
            (None, Some(date)) => self.get("last-modified") == Some(date),
            // Neither: only one stored with none either (never validated).
            (None, None) => self.validators().is_empty(),
        };
        if !same {
            return None;
        }
        let replaces_vary = fresh.headers.iter().any(|(n, _)| n == "vary");
        let mut kept: Vec<_> = (self.headers.iter())
            .filter(|(name, _)| {
                !matches!(name.as_str(), "date" | "age")
                    && !(replaces_vary && name.starts_with('>'))
                    && !fresh.headers.iter().any(|(n, _)| n == name)
            })
            .cloned()
            .collect();
        kept.extend(fresh.headers);
        Some(Self {
            headers: kept,
            ..fresh
        })
    }
    /// The headers its `Vary` names (RFC 9111 §4.1).
    fn varied(&self) -> impl Iterator<Item = String> + '_ {
        (self.headers.iter())
            .filter(|(n, _)| n == "vary")
            .flat_map(|(_, value)| value.split(','))
            .map(|name| name.trim().to_ascii_lowercase())
            .filter(|name| !name.is_empty())
    }
    /// Whether it answers a request that sends `sent` (RFC 9111 §4.1): the
    /// request it answered sent the same value of each header its `Vary`
    /// names. A header this cache does not send itself, such as the
    /// `User-Agent` a transport adds, is one it cannot compare, so a response
    /// that varies on one is never used (`Vary: *` included).
    pub fn selects(&self, sent: &[(&str, &str)]) -> bool {
        self.varied().all(|name| {
            sent_value(sent, &name)
                .is_some_and(|value| self.get(&format!(">{name}")) == Some(value))
        })
    }
    fn get(&self, name: &str) -> Option<&str> {
        (self.headers.iter())
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    /// The conditional request's headers.
    pub fn validators(&self) -> Vec<(&'static str, &str)> {
        let etag = self.get("etag").map(|v| ("if-none-match", v));
        let date = self.get("last-modified").map(|v| ("if-modified-since", v));
        etag.into_iter().chain(date).collect()
    }
    /// What a load may do with it at `now`.
    pub fn usable(&self, now: SystemTime) -> Use {
        let Some(f) = exact_executor::freshness_of(&self.headers, self.delay, self.received) else {
            return Use::Refetch;
        };
        let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
        let age = f.age.saturating_add(since.saturating_sub(self.received));
        if !f.validate && age < f.lifetime {
            Use::Fresh
        } else if !f.validate && age < f.lifetime.saturating_add(f.stale_while_revalidate) {
            Use::StaleWhileRevalidate
        } else if self.validators().is_empty() {
            Use::Refetch
        } else {
            Use::Validate
        }
    }
}

fn sent_value<'a>(sent: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    (sent.iter())
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, value)| *value)
}

#[derive(Debug, PartialEq)]
pub(super) enum Use {
    Fresh,
    /// Shown now and refreshed behind (RFC 5861).
    StaleWhileRevalidate,
    /// Asked for with its validators first.
    Validate,
    Refetch,
}

/// The unique token written into one stored entry's head, so a 304 only
/// freshens or removes the entry it validated.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct EntryId(String);

/// Why copying a stored body to a spool file failed: either the stored entry
/// itself could not be read (or was cut short), or writing the spool failed.
#[derive(Debug)]
pub(super) enum CopyError {
    Entry,
    Spool(std::io::Error),
}

/// A stored entry, its file open at the body.
pub(super) struct Entry {
    pub id: EntryId,
    pub head: Head,
    pub len: u64,
    file: File,
}
impl Entry {
    /// Its body copied to `out`, keeping a read failure of this entry apart
    /// from a write failure of `out`.
    pub fn copy_to(&mut self, out: &mut impl Write) -> Result<(), CopyError> {
        let mut remaining = self.len;
        let mut buf = vec![0u8; remaining.min(64 * 1024) as usize];
        while remaining > 0 {
            let want = remaining.min(buf.len() as u64) as usize;
            let n = match self.file.read(&mut buf[..want]) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(CopyError::Entry),
            };
            if n == 0 {
                return Err(CopyError::Entry);
            }
            out.write_all(&buf[..n]).map_err(CopyError::Spool)?;
            remaining -= n as u64;
        }
        Ok(())
    }
}

/// The file an entry is kept in, by its URL.
fn key(url: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(url.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) struct Disk {
    dir: PathBuf,
    cap: u64,
    /// The entries' sizes and last uses, read from the directory at the first
    /// store: no lookup waits for it. Mutations to cache files in `dir`
    /// (`rename`, `remove_file`) hold this lock so accounting never drifts.
    index: Mutex<Option<Index>>,
}
#[derive(Default)]
struct Index {
    entries: HashMap<String, (u64, SystemTime)>,
    bytes: u64,
}
impl Index {
    fn forget(&mut self, name: &str) {
        if let Some((size, _)) = self.entries.remove(name) {
            self.bytes -= size;
        }
    }
}
impl Disk {
    /// Touches nothing on disk until it is first used.
    pub fn new(dir: PathBuf, cap: u64) -> Self {
        Self {
            dir,
            cap,
            index: Mutex::new(None),
        }
    }
    /// `url`'s entry, if one is stored and reads whole; marked as used.
    pub fn get(&self, url: &str) -> Option<Entry> {
        let name = key(url);
        let path = self.dir.join(&name);
        // Written too, for its modification time (Windows asks for write access).
        let mut file = File::options().read(true).write(true).open(&path).ok()?;
        let Some((head, token, len)) = read_checked(&mut file, url) else {
            drop(file);
            self.remove_unreadable(url);
            return None;
        };
        let now = SystemTime::now();
        let _ = file.set_modified(now);
        if let Some(index) = self.index.lock().unwrap().as_mut() {
            if let Some((_, used)) = index.entries.get_mut(&name) {
                *used = (*used).max(now);
            }
        }
        Some(Entry {
            id: EntryId(token),
            head,
            len,
            file,
        })
    }
    /// Whether `url`'s entry on disk is still `expected`.
    pub(super) fn is_current(&self, url: &str, expected: &EntryId) -> bool {
        let path = self.dir.join(key(url));
        let _guard = self.index.lock().unwrap();
        current_token(&path, url).as_deref() == Some(expected.0.as_str())
    }
    /// Keep `body` (`len` bytes at the start of the file) as `url`'s answer,
    /// if its head lets it be stored and it is at most 1/20 of the cap, as
    /// `URLCache` keeps none larger (else the old answer goes); then the least
    /// recently used go to the cap.
    pub fn put(&self, url: &str, head: &Head, body: &Path, len: u64) {
        self.put_inner(url, None, head, body, len);
    }
    /// Replace `url`'s entry with `body` and `head` only if it is still
    /// `expected`. Returns whether `expected` was replaced with the new entry.
    pub(super) fn put_if(
        &self,
        url: &str,
        expected: &EntryId,
        head: &Head,
        body: &Path,
        len: u64,
    ) -> bool {
        self.put_inner(url, Some(expected), head, body, len)
    }
    fn put_inner(
        &self,
        url: &str,
        expected: Option<&EntryId>,
        head: &Head,
        body: &Path,
        len: u64,
    ) -> bool {
        let remove_target = || match expected {
            Some(id) => {
                self.remove_if(url, id);
            }
            None => self.remove(url),
        };
        let storable = exact_executor::freshness_of(&head.headers, head.delay, head.received);
        let bad_headers = head
            .headers
            .iter()
            .any(|(n, v)| n.contains(['\n', '\r']) || v.contains(['\n', '\r']));
        if storable.is_none() || len > self.cap / 20 || url.contains(['\n', '\r']) || bad_headers {
            remove_target();
            return false;
        }
        let Ok(token) = super::spool_name() else {
            if expected.is_none() {
                self.remove(url);
            }
            return false;
        };
        let mut text = format!(
            "{VERSION}\n{url}\n{} {} {len} {token}\n",
            head.received.as_millis(),
            head.delay.as_millis()
        );
        for (name, value) in &head.headers {
            text.push_str(&format!("{name}: {value}\n"));
        }
        text.push('\n');
        let Some(size) = (text.len() as u64).checked_add(len) else {
            remove_target();
            return false;
        };
        if text.len() > MAX_HEAD || size > self.cap {
            remove_target();
            return false;
        }
        if let Some(id) = expected {
            if !self.is_current(url, id) {
                return false;
            }
        }
        let name = key(url);
        let path = self.dir.join(&name);
        let tmp = self.dir.join(format!("{name}.{token}.tmp"));
        let written = std::fs::create_dir_all(&self.dir).and_then(|()| {
            let mut out = super::spool_file(&tmp)?;
            out.write_all(text.as_bytes())?;
            let copied = std::io::copy(&mut File::open(body)?.take(len), &mut out)?;
            if copied != len {
                return Err(std::io::Error::other("a short body"));
            }
            Ok(())
        });
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
            if expected.is_none() {
                self.remove(url);
            }
            return false;
        }
        let mut guard = self.index.lock().unwrap();
        if let Some(id) = expected {
            if current_token(&path, url).as_deref() != Some(id.0.as_str()) {
                drop(guard);
                let _ = std::fs::remove_file(&tmp);
                return false;
            }
        }
        let index = guard.get_or_insert_with(|| scan(&self.dir));
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            if expected.is_none() {
                remove_locked(&self.dir, index, &name);
            }
            return false;
        }
        let now = SystemTime::now();
        if let Some((old, _)) = index.entries.insert(name.clone(), (size, now)) {
            index.bytes -= old;
        }
        index.bytes += size;
        self.evict(index, &name);
        true
    }
    /// Forget `url`'s entry: its body is not one this host decodes, or a final
    /// answer replaced it.
    pub fn remove(&self, url: &str) {
        let name = key(url);
        let mut guard = self.index.lock().unwrap();
        if unlink(&self.dir.join(&name)) {
            if let Some(index) = guard.as_mut() {
                index.forget(&name);
            }
        }
    }
    /// Forget `url`'s entry only if it is still `expected` (or unreadable on
    /// disk). Leaves a newer valid entry untouched; returns whether an entry
    /// was removed.
    pub(super) fn remove_if(&self, url: &str, expected: &EntryId) -> bool {
        self.remove_unless(url, |token| token != expected.0)
    }
    /// Remove `url`'s file only if it is still unreadable under the lock, so a
    /// racing `put` of a valid entry is never deleted.
    fn remove_unreadable(&self, url: &str) {
        self.remove_unless(url, |_| true);
    }
    fn remove_unless(&self, url: &str, keep_valid: impl FnOnce(&str) -> bool) -> bool {
        let name = key(url);
        let path = self.dir.join(&name);
        let mut guard = self.index.lock().unwrap();
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(index) = guard.as_mut() {
                    index.forget(&name);
                }
                return false;
            }
            Err(_) => return false,
        };
        let keep = read_checked(&mut file, url).is_some_and(|(_, token, _)| keep_valid(&token));
        drop(file);
        if keep {
            return false;
        }
        if unlink(&path) {
            if let Some(index) = guard.as_mut() {
                index.forget(&name);
            }
            return true;
        }
        false
    }
    fn evict(&self, index: &mut Index, keep: &str) {
        if index.bytes <= self.cap {
            return;
        }
        let mut candidates: Vec<(SystemTime, String)> = index
            .entries
            .iter()
            .filter(|(name, _)| name.as_str() != keep)
            .map(|(name, &(_, used))| (used, name.clone()))
            .collect();
        candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (_, name) in candidates {
            if index.bytes <= self.cap {
                break;
            }
            remove_locked(&self.dir, index, &name);
        }
    }
}

/// Remove `path`; whether it is now absent from disk (`Ok` or `NotFound`).
fn unlink(path: &Path) -> bool {
    match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

fn remove_locked(dir: &Path, index: &mut Index, name: &str) -> bool {
    if !unlink(&dir.join(name)) {
        return false;
    }
    index.forget(name);
    true
}

/// The token of the valid entry currently at `path` for `url`, if any.
fn current_token(path: &Path, url: &str) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let (_, token, _) = read_checked(&mut file, url)?;
    Some(token)
}

/// Read `file` as `url`'s entry, verify its stored body length matches the file,
/// and position `file` at the start of the body.
fn read_checked(file: &mut File, url: &str) -> Option<(Head, String, u64)> {
    let (head, token, at, len) = read(file, url)?;
    let whole = Some(file.metadata().ok()?.len()) == at.checked_add(len);
    if !whole {
        return None;
    }
    file.seek(SeekFrom::Start(at)).ok()?;
    Some((head, token, len))
}

/// An entry's head, token, where its body starts and its length, if it is `url`'s.
fn read(file: &mut File, url: &str) -> Option<(Head, String, u64, u64)> {
    let mut start = Vec::new();
    file.take(MAX_HEAD as u64).read_to_end(&mut start).ok()?;
    let at = start.windows(2).position(|w| w == b"\n\n")? + 2;
    let text = std::str::from_utf8(&start[..at - 1]).ok()?;
    let mut lines = text.lines();
    if lines.next()? != VERSION || lines.next()? != url {
        return None;
    }
    let mut meta = lines.next()?.split(' ');
    let received = meta.next()?.parse::<u64>().ok()?;
    let delay = meta.next()?.parse::<u64>().ok()?;
    let len = meta.next()?.parse::<u64>().ok()?;
    let token = meta.next()?;
    if token.is_empty() || meta.next().is_some() {
        return None;
    }
    let headers = lines
        .map(|line| {
            let (name, value) = line.split_once(": ")?;
            Some((name.to_owned(), value.to_owned()))
        })
        .collect::<Option<_>>()?;
    let head = Head {
        headers,
        received: Duration::from_millis(received),
        delay: Duration::from_millis(delay),
    };
    Some((head, token.to_owned(), at as u64, len))
}

/// The entries in `dir`, and the temporary files a killed process left
/// removed (one younger than a minute may be another process's, writing).
fn scan(dir: &Path) -> Index {
    let mut index = Index::default();
    let stale = SystemTime::now()
        .checked_sub(Duration::from_secs(60))
        .unwrap_or(UNIX_EPOCH);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (Ok(meta), Some(name)) = (entry.metadata(), entry.file_name().into_string().ok())
        else {
            continue;
        };
        let used = meta.modified().unwrap_or(UNIX_EPOCH);
        if name.ends_with(".tmp") {
            if used < stale {
                let _ = std::fs::remove_file(entry.path());
            }
        } else if name.len() == 64 && meta.is_file() {
            index.bytes += meta.len();
            index.entries.insert(name, (meta.len(), used));
        }
    }
    index
}

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
