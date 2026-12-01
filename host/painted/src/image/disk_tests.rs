//! The disk cache over a directory of its own, and its freshness decision.
use super::*;

fn dir() -> PathBuf {
    std::env::temp_dir().join(format!(
        "exact-disk-test-{}",
        super::super::spool_name().unwrap()
    ))
}

fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A body file of `len` bytes of `byte`.
fn body(dir: &Path, byte: u8, len: usize) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("body-{byte}"));
    std::fs::write(&path, vec![byte; len]).unwrap();
    path
}

fn read_body(entry: &mut Entry, dir: &Path) -> Vec<u8> {
    let path = dir.join("copy");
    let mut out = File::create(&path).unwrap();
    entry.copy_to(&mut out).unwrap();
    std::fs::read(path).unwrap()
}

#[test]
fn freshness_decides_what_a_load_does() {
    let now = SystemTime::now();
    let at = |ago: u64, pairs: &[(&str, &str)]| {
        Head::of(
            &headers(pairs),
            &[],
            now - Duration::from_secs(ago),
            Duration::ZERO,
        )
        .usable(now)
    };
    assert_eq!(at(10, &[("Cache-Control", "max-age=60")]), Use::Fresh);
    assert_eq!(at(100, &[("cache-control", "max-age=60")]), Use::Refetch);
    assert_eq!(
        at(100, &[("cache-control", "max-age=60"), ("etag", "\"a\"")]),
        Use::Validate
    );
    let window = ("cache-control", "max-age=60, stale-while-revalidate=60");
    assert_eq!(at(100, &[window]), Use::StaleWhileRevalidate);
    assert_eq!(
        at(
            200,
            &[window, ("last-modified", "Sun, 06 Nov 1994 08:49:37 GMT")]
        ),
        Use::Validate
    );
    let must = (
        "cache-control",
        "max-age=60, stale-while-revalidate=60, must-revalidate",
    );
    assert_eq!(at(100, &[must, ("etag", "\"a\"")]), Use::Validate);
    assert_eq!(
        at(0, &[("cache-control", "no-cache"), ("etag", "\"a\"")]),
        Use::Validate
    );
    // Nothing to go by: never stored, and never used if it were.
    assert_eq!(at(0, &[]), Use::Refetch);
    // An unreadable `Age` is as old as can be; a huge lifetime does not overflow.
    assert_eq!(
        at(
            10,
            &[
                ("cache-control", "max-age=60"),
                ("age", "x"),
                ("etag", "\"a\"")
            ]
        ),
        Use::Validate
    );
    let huge = (
        "cache-control",
        "max-age=99999999999999999999, stale-while-revalidate=60",
    );
    assert_eq!(at(10, &[huge]), Use::Fresh);
    // Only `Last-Modified`, 1,000 s before its `Date`: fresh for 100 s.
    let received = UNIX_EPOCH + Duration::from_secs(784_111_777);
    let modified = Head::of(
        &headers(&[
            ("date", "Sun, 06 Nov 1994 08:49:37 GMT"),
            ("last-modified", "Sun, 06 Nov 1994 08:32:57 GMT"),
        ]),
        &[],
        received,
        Duration::ZERO,
    );
    assert_eq!(
        modified.usable(received + Duration::from_secs(99)),
        Use::Fresh
    );
    assert_eq!(
        modified.usable(received + Duration::from_secs(101)),
        Use::Validate
    );
}

#[test]
fn an_entry_outlives_its_process_under_its_own_url_and_a_304_freshens_it() {
    let dir = dir();
    let url = "https://cdn.example/a.jpg?v=1";
    let stored = Head::of(
        &headers(&[
            ("Cache-Control", "max-age=60"),
            ("ETag", "\"v1\""),
            ("Set-Cookie", "secret"),
            ("Date", "Sun, 06 Nov 1994 08:49:37 GMT"),
        ]),
        &[],
        SystemTime::now(),
        Duration::from_millis(40),
    );
    // Only what freshness and validation read is kept.
    assert!(stored.headers.iter().all(|(name, _)| name != "set-cookie"));
    Disk::new(dir.clone(), DISK_BYTES).put(url, &stored, &body(&dir, 7, 100), 100);

    // Another process over the same directory.
    let disk = Disk::new(dir.clone(), DISK_BYTES);
    assert!(disk.get("https://cdn.example/a.jpg?v=2").is_none());
    let mut entry = disk.get(url).expect("stored");
    assert_eq!(entry.head.headers, stored.headers);
    assert_eq!(entry.head.delay, Duration::from_millis(40));
    assert_eq!(read_body(&mut entry, &dir), vec![7; 100]);
    assert_eq!(entry.head.validators(), [("if-none-match", "\"v1\"")]);
    drop(entry);

    // An answer it may not keep takes the stored one with it.
    let no_store = Head::of(
        &headers(&[("cache-control", "no-store")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    disk.put(
        "https://cdn.example/b.jpg",
        &stored,
        &body(&dir, 8, 100),
        100,
    );
    disk.put(
        "https://cdn.example/b.jpg",
        &no_store,
        &body(&dir, 8, 100),
        100,
    );
    assert!(disk.get("https://cdn.example/b.jpg").is_none());
    // So does one whose head is too long to keep.
    let long = Head::of(
        &headers(&[
            ("cache-control", "max-age=60"),
            ("etag", &"x".repeat(MAX_HEAD)),
        ]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    disk.put(
        "https://cdn.example/b.jpg",
        &stored,
        &body(&dir, 8, 100),
        100,
    );
    disk.put("https://cdn.example/b.jpg", &long, &body(&dir, 8, 100), 100);
    assert!(disk.get("https://cdn.example/b.jpg").is_none());
    // And one that cannot be written.
    disk.put(
        "https://cdn.example/b.jpg",
        &stored,
        &body(&dir, 8, 100),
        100,
    );
    disk.put("https://cdn.example/b.jpg", &stored, &dir.join("gone"), 100);
    assert!(disk.get("https://cdn.example/b.jpg").is_none());
    let entry = disk.get(url).expect("stored");

    // A 304's headers replace the stored ones; the old exchange's `Date` goes.
    let refreshed = |pairs: &[(&str, &str)]| {
        (entry.head).refreshed(&headers(pairs), &[], SystemTime::now(), Duration::ZERO)
    };
    let freshened = refreshed(&[("etag", "\"v1\""), ("cache-control", "max-age=3600")]).unwrap();
    assert_eq!(
        freshened.headers,
        headers(&[("etag", "\"v1\""), ("cache-control", "max-age=3600")])
    );
    // A 304 that names another representation, or none, freshens nothing.
    assert!(refreshed(&[("cache-control", "max-age=3600")]).is_none());
    assert!(refreshed(&[("etag", "\"v1\"")]).is_some());
    assert!(refreshed(&[("etag", "\"v2\"")]).is_none());
    // With no `ETag`, its `Last-Modified` names it.
    let dated = Head::of(
        &headers(&[("last-modified", "Sun, 06 Nov 1994 08:49:37 GMT")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    let refreshed = |date| {
        dated.refreshed(
            &headers(&[("last-modified", date)]),
            &[],
            SystemTime::now(),
            Duration::ZERO,
        )
    };
    assert!(refreshed("Sun, 06 Nov 1994 08:49:37 GMT").is_some());
    assert!(refreshed("Sat, 05 Nov 1994 08:49:37 GMT").is_none());

    // A torn entry reads as none, and is gone.
    let file = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().len() == 64)
        .unwrap()
        .path();
    let len = std::fs::metadata(&file).unwrap().len();
    File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(len - 1)
        .unwrap();
    assert!(disk.get(url).is_none());
    assert!(!file.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_least_recently_used_go_first_to_the_cap() {
    let dir = dir();
    let head = Head::of(
        &headers(&[("cache-control", "max-age=60")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    let url = |n: u8| format!("https://cdn.example/{n}.jpg");
    // Bodies at the largest a 2,000-byte cap keeps, each with its head.
    let disk = Disk::new(dir.clone(), 2000);
    disk.put(&url(0), &head, &body(&dir, 0, 100), 100);
    let fit = (2000 / std::fs::metadata(dir.join(key(&url(0)))).unwrap().len()) as u8;
    for n in 1..fit {
        disk.put(&url(n), &head, &body(&dir, n, 100), 100);
    }
    // Used: 0 is now the most recent.
    assert!(disk.get(&url(0)).is_some());
    for n in fit..fit + 2 {
        disk.put(&url(n), &head, &body(&dir, n, 100), 100);
    }
    // Two over: 1 and 2 have gone, and a new process sees the same.
    let disk = Disk::new(dir.clone(), 2000);
    let held: Vec<u8> = (0..fit + 2)
        .filter(|&n| disk.get(&url(n)).is_some())
        .collect();
    let expected: Vec<u8> = [0].into_iter().chain(3..fit + 2).collect();
    assert_eq!(held, expected);
    // Over 1/20 of the cap is never kept.
    disk.put(&url(99), &head, &body(&dir, 99, 101), 101);
    assert!(disk.get(&url(99)).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_entry_answers_only_the_request_its_vary_names() {
    let head = |vary: &str, sent: &[(&str, &str)]| {
        Head::of(
            &headers(&[("cache-control", "max-age=60"), ("vary", vary)]),
            sent,
            SystemTime::now(),
            Duration::ZERO,
        )
    };
    let png = [("accept", "image/png")];
    let rustls = [("accept", "image/png"), ("accept-encoding", "gzip, br")];
    let http_engine = [
        ("accept", "image/png"),
        ("accept-encoding", "gzip, deflate, br"),
    ];
    assert!(head("Accept", &png).selects(&png));
    assert!(!head("Accept", &[("accept", "image/webp")]).selects(&png));
    // `Accept-Encoding` selects like any other header (rustls vs HttpEngine).
    let encoded = head("accept-encoding, accept", &rustls);
    assert!(encoded.selects(&rustls));
    assert!(!encoded.selects(&http_engine));
    assert!(!encoded.selects(&png));
    // Multiple `Vary` header lines are all checked.
    let split = Head::of(
        &headers(&[
            ("cache-control", "max-age=60"),
            ("vary", "Accept"),
            ("vary", "Accept-Encoding"),
        ]),
        &rustls,
        SystemTime::now(),
        Duration::ZERO,
    );
    assert!(split.selects(&rustls));
    assert!(!split.selects(&http_engine));
    // A header this cache does not send itself, or `*`, never matches.
    assert!(!head("User-Agent", &png).selects(&png));
    assert!(!head("*", &png).selects(&png));
    // What it was selected by outlives the process.
    let dir = dir();
    let url = "https://cdn.example/v.jpg";
    let disk = Disk::new(dir.clone(), DISK_BYTES);
    disk.put(
        url,
        &head("Accept", &[("accept", "image/webp")]),
        &body(&dir, 1, 10),
        10,
    );
    assert!(!disk.get(url).unwrap().head.selects(&png));
    let ae_url = "https://cdn.example/ae.jpg";
    disk.put(ae_url, &encoded, &body(&dir, 2, 10), 10);
    let reopened = Disk::new(dir.clone(), DISK_BYTES).get(ae_url).unwrap();
    assert!(reopened.head.selects(&rustls));
    assert!(!reopened.head.selects(&http_engine));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_conditional_replace_or_remove_ignores_a_newer_entry() {
    let dir = dir();
    let disk = Disk::new(dir.clone(), DISK_BYTES);
    let url = "https://cdn.example/cas.jpg";
    let v1_head = Head::of(
        &headers(&[("cache-control", "no-cache"), ("etag", "\"v1\"")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    let v1_fresh = Head::of(
        &headers(&[("cache-control", "max-age=3600"), ("etag", "\"v1\"")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    let v2_head = Head::of(
        &headers(&[("cache-control", "max-age=3600"), ("etag", "\"v2\"")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    let b1 = body(&dir, 1, 64);
    let b2 = body(&dir, 2, 64);

    disk.put(url, &v1_head, &b1, 64);
    let e1 = disk.get(url).expect("v1 stored");
    let id1 = e1.id.clone();
    drop(e1);

    // Happy path: matching token freshens and assigns a new token.
    assert!(disk.put_if(url, &id1, &v1_fresh, &b1, 64));
    assert!(!disk.is_current(url, &id1));
    let e1b = disk.get(url).expect("freshened v1 stored");
    let id1b = e1b.id.clone();
    drop(e1b);

    // Replace with v2: conditional replace and remove using v1's token do nothing.
    disk.put(url, &v2_head, &b2, 64);
    assert!(!disk.put_if(url, &id1b, &v1_fresh, &b1, 64));
    assert!(!disk.remove_if(url, &id1b));
    let mut current = disk.get(url).expect("v2 preserved");
    assert_eq!(current.head.validators(), [("if-none-match", "\"v2\"")]);
    assert_eq!(read_body(&mut current, &dir), vec![2; 64]);
    let id2 = current.id.clone();
    drop(current);

    // Removed entry: conditional replace must not resurrect it.
    assert!(disk.remove_if(url, &id2));
    assert!(disk.get(url).is_none());
    assert!(!disk.put_if(url, &id2, &v2_head, &b2, 64));
    assert!(disk.get(url).is_none());

    // A truncated entry on disk is removed by `remove_if`.
    disk.put(url, &v1_head, &b1, 64);
    let e3 = disk.get(url).expect("v1 stored again");
    let id3 = e3.id.clone();
    drop(e3);
    File::options()
        .write(true)
        .open(dir.join(key(url)))
        .unwrap()
        .set_len(10)
        .unwrap();
    assert!(disk.remove_if(url, &id3));
    assert!(!dir.join(key(url)).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn copy_to_keeps_a_spool_write_failure_apart_from_a_short_entry() {
    struct FailWrite;
    impl Write for FailWrite {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "spool full",
            ))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let dir = dir();
    let disk = Disk::new(dir.clone(), DISK_BYTES);
    let url = "https://cdn.example/copy.jpg";
    let head = Head::of(
        &headers(&[("cache-control", "max-age=60")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    disk.put(url, &head, &body(&dir, 5, 64), 64);

    let mut entry = disk.get(url).expect("stored");
    assert!(matches!(
        entry.copy_to(&mut FailWrite),
        Err(CopyError::Spool(_))
    ));
    drop(entry);

    let mut entry = disk.get(url).expect("still stored after spool failure");
    File::options()
        .write(true)
        .open(dir.join(key(url)))
        .unwrap()
        .set_len(10)
        .unwrap();
    assert!(matches!(
        entry.copy_to(&mut Vec::new()),
        Err(CopyError::Entry)
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn eviction_keeps_the_bytes_of_an_entry_that_cannot_be_unlinked() {
    let dir = dir();
    let head = Head::of(
        &headers(&[("cache-control", "max-age=60")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    let url = |n: u8| format!("https://cdn.example/evict-{n}.jpg");
    // Measure one entry's size on disk so three entries fit and a fourth triggers eviction.
    let probe = Disk::new(dir.clone(), DISK_BYTES);
    probe.put(&url(0), &head, &body(&dir, 0, 100), 100);
    let entry_size = std::fs::metadata(dir.join(key(&url(0)))).unwrap().len();
    std::fs::remove_dir_all(&dir).unwrap();

    let cap = (entry_size * 3).max(2000);
    let fit = (cap / entry_size) as u8;
    let disk = Disk::new(dir.clone(), cap);
    for n in 0..fit {
        disk.put(&url(n), &head, &body(&dir, n, 100), 100);
    }
    // Replace the oldest entry's file with a directory so `remove_file` fails (not NotFound).
    let blocked_name = key(&url(0));
    let blocked_path = dir.join(&blocked_name);
    std::fs::remove_file(&blocked_path).unwrap();
    std::fs::create_dir(&blocked_path).unwrap();

    // Storing one more entry must not subtract the blocked entry's bytes, and must evict the next oldest instead.
    disk.put(&url(fit), &head, &body(&dir, fit, 100), 100);
    {
        let guard = disk.index.lock().unwrap();
        let index = guard.as_ref().unwrap();
        assert!(
            index.entries.contains_key(&blocked_name),
            "a failed unlink keeps its entry in the index"
        );
        let sum: u64 = index.entries.values().map(|(size, _)| *size).sum();
        assert_eq!(index.bytes, sum);
        assert!(
            !index.entries.contains_key(&key(&url(1))),
            "eviction skips past the blocked entry to the next oldest"
        );
    }
    // `remove` must also leave an un-unlinkable entry accounted for until it is actually gone.
    disk.remove(&url(0));
    assert!(disk
        .index
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .entries
        .contains_key(&blocked_name));

    std::fs::remove_dir(&blocked_path).unwrap();
    disk.remove(&url(0));
    assert!(!disk
        .index
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .entries
        .contains_key(&blocked_name));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn concurrent_puts_and_removes_never_drift_the_byte_count() {
    use std::sync::{Arc, Barrier};
    let dir = dir();
    let head = Head::of(
        &headers(&[("cache-control", "max-age=60")]),
        &[],
        SystemTime::now(),
        Duration::ZERO,
    );
    let small = body(&dir, 1, 100);
    let large = body(&dir, 2, 500);
    let disk = Arc::new(Disk::new(dir.clone(), DISK_BYTES));
    let urls = ["https://cdn.example/c0.jpg", "https://cdn.example/c1.jpg"];
    let barrier = Arc::new(Barrier::new(4));

    std::thread::scope(|scope| {
        for tid in 0..4 {
            let disk = disk.clone();
            let head = head.clone();
            let small = small.clone();
            let large = large.clone();
            let barrier = barrier.clone();
            scope.spawn(move || {
                barrier.wait();
                for i in 0..250 {
                    let url = urls[(tid + i) % urls.len()];
                    match (tid + i) % 3 {
                        0 => disk.put(url, &head, &small, 100),
                        1 => disk.put(url, &head, &large, 500),
                        _ => disk.remove(url),
                    }
                }
            });
        }
    });

    let mut actual = HashMap::new();
    let mut actual_bytes = 0u64;
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        let meta = entry.metadata().unwrap();
        if name.len() == 64 && meta.is_file() {
            actual_bytes += meta.len();
            actual.insert(name, meta.len());
        }
    }
    let guard = disk.index.lock().unwrap();
    let index = guard.as_ref().expect("index populated by puts");
    let indexed: HashMap<String, u64> = index
        .entries
        .iter()
        .map(|(k, (size, _))| (k.clone(), *size))
        .collect();
    assert_eq!(indexed, actual, "indexed entries match files on disk");
    assert_eq!(
        index.bytes, actual_bytes,
        "indexed byte total matches disk bytes"
    );
    drop(guard);
    std::fs::remove_dir_all(dir).unwrap();
}
