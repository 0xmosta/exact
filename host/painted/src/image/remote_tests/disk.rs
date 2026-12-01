//! Disk-cache concurrency, conditional 304, refresh cooldown, and Vary tests.
use super::*;

fn temp_dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("exact-{tag}-test-{}", spool_name().unwrap()))
}

fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let started = Instant::now();
    while !cond() {
        assert!(started.elapsed() < SETTLED, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn read_disk_body(dir: &Path, url: &str) -> Option<Vec<u8>> {
    let mut entry = disk::Disk::new(dir.to_path_buf(), disk::DISK_BYTES).get(url)?;
    let mut bytes = Vec::new();
    entry.copy_to(&mut bytes).ok()?;
    Some(bytes)
}

#[test]
fn a_late_304_does_not_overwrite_a_newer_entry() {
    let v1 = png(4, 3, [10, 20, 30, 255]);
    let v2 = png(4, 3, [90, 80, 70, 255]);
    let (v1_srv, v2_srv) = (v1.clone(), v2.clone());
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = hits.clone();
    let (req1_in_tx, req1_in_rx) = mpsc::channel();
    let (req1_go_tx, req1_go_rx) = mpsc::channel();
    let req1_in = Mutex::new(req1_in_tx);
    let req1_go = Mutex::new(req1_go_rx);
    let origin = serve(move |_, headers| {
        let n = hits_srv.fetch_add(1, Ordering::SeqCst);
        match n {
            0 => Answer::Headed(
                200,
                "Cache-Control: no-cache\r\nETag: \"v1\"\r\n".into(),
                v1_srv.clone(),
            ),
            1 => {
                assert!(headers.contains("if-none-match: \"v1\""));
                let _ = req1_in.lock().unwrap().send(());
                let _ = req1_go.lock().unwrap().recv_timeout(SETTLED);
                Answer::Headed(
                    304,
                    "Cache-Control: max-age=3600\r\nETag: \"v1\"\r\n".into(),
                    Vec::new(),
                )
            }
            _ => {
                assert!(headers.contains("if-none-match: \"v1\""));
                Answer::Headed(
                    200,
                    "Cache-Control: max-age=3600\r\nETag: \"v2\"\r\n".into(),
                    v2_srv.clone(),
                )
            }
        }
    });

    let dir = temp_dir("late-304-overwrite");
    let url = format!("{origin}/race.png");
    let launch = || {
        Downloads::with(
            Policy::default(),
            Some(disk::Disk::new(dir.clone(), disk::DISK_BYTES)),
        )
    };
    let first = launch();
    assert_eq!(bytes(&fetched(&first, &url).unwrap()), v1);
    wait_until("v1 stored", || read_disk_body(&dir, &url).is_some());

    let second = launch();
    let (done1_tx, done1_rx) = mpsc::channel();
    let done1_tx = Mutex::new(done1_tx);
    let load1 = second
        .load(&url, false, move || {
            let _ = done1_tx.lock().unwrap().send(());
        })
        .unwrap();
    req1_in_rx
        .recv_timeout(SETTLED)
        .expect("load 1 opened v1 and reached server");

    // Load 2 also opens v1, receives v2, and stores v2 on disk and in memory.
    assert_eq!(bytes(&fetched(&second, &url).unwrap()), v2);
    wait_until("v2 stored on disk", || {
        disk::Disk::new(dir.clone(), disk::DISK_BYTES)
            .get(&url)
            .is_some_and(|e| e.head.validators() == [("if-none-match", "\"v2\"")])
    });

    // Release load 1's late 304 for v1.
    req1_go_tx.send(()).unwrap();
    if !load1.settled() {
        done1_rx.recv_timeout(SETTLED).expect("load 1 settles");
    }
    wait_until("load 1 download thread finishes then()", || {
        second.running.load(Ordering::SeqCst) == 0
    });

    // Disk must still hold v2, not v1 renamed over it.
    let on_disk = disk::Disk::new(dir.clone(), disk::DISK_BYTES)
        .get(&url)
        .expect("v2 still stored");
    assert_eq!(on_disk.head.validators(), [("if-none-match", "\"v2\"")]);
    drop(on_disk);
    assert_eq!(read_disk_body(&dir, &url).as_deref(), Some(v2.as_slice()));
    // Memory cache must not have been overwritten with v1 either.
    assert_eq!(bytes(&fetched(&second, &url).unwrap()), v2);
    wait_until("idle", || {
        first.running.load(Ordering::SeqCst) == 0 && second.running.load(Ordering::SeqCst) == 0
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_late_304_fallback_does_not_delete_a_newer_entry() {
    let v1 = png(4, 3, [10, 20, 30, 255]);
    let v2 = png(4, 3, [90, 80, 70, 255]);
    let (v1_srv, v2_srv) = (v1.clone(), v2.clone());
    let hits: Mutex<HashMap<String, usize>> = Mutex::default();
    let (vary_in_tx, vary_in_rx) = mpsc::channel();
    let (vary_go_tx, vary_go_rx) = mpsc::channel();
    let (tag_in_tx, tag_in_rx) = mpsc::channel();
    let (tag_go_tx, tag_go_rx) = mpsc::channel();
    let vary_in = Mutex::new(vary_in_tx);
    let vary_go = Mutex::new(vary_go_rx);
    let tag_in = Mutex::new(tag_in_tx);
    let tag_go = Mutex::new(tag_go_rx);

    let origin = serve(move |path, _| {
        let n = *hits
            .lock()
            .unwrap()
            .entry(path.to_owned())
            .and_modify(|n| *n += 1)
            .or_default();
        match (path, n) {
            (_, 0) => Answer::Headed(
                200,
                "Cache-Control: no-cache\r\nETag: \"v1\"\r\n".into(),
                v1_srv.clone(),
            ),
            ("/vary.png", 1) => {
                let _ = vary_in.lock().unwrap().send(());
                let _ = vary_go.lock().unwrap().recv_timeout(SETTLED);
                Answer::Headed(
                    304,
                    "ETag: \"v1\"\r\nVary: User-Agent\r\n".into(),
                    Vec::new(),
                )
            }
            ("/mismatch.png", 1) => {
                let _ = tag_in.lock().unwrap().send(());
                let _ = tag_go.lock().unwrap().recv_timeout(SETTLED);
                Answer::Headed(304, "ETag: \"v99\"\r\n".into(), Vec::new())
            }
            // Load 2 stores v2.
            (_, 2) => Answer::Headed(
                200,
                "Cache-Control: max-age=3600\r\nETag: \"v2\"\r\n".into(),
                v2_srv.clone(),
            ),
            // Mismatched 304 retries whole; return 503 so it does not re-store a fresh 200.
            _ => Answer::Status(503),
        }
    });

    let dir = temp_dir("late-304-fallback");
    let launch = || {
        Downloads::with(
            Policy {
                cache: 0,
                ..Policy::default()
            },
            Some(disk::Disk::new(dir.clone(), disk::DISK_BYTES)),
        )
    };
    let vary = format!("{origin}/vary.png");
    let mismatch = format!("{origin}/mismatch.png");
    let first = launch();
    for url in [&vary, &mismatch] {
        assert_eq!(bytes(&fetched(&first, url).unwrap()), v1);
        wait_until("v1 stored", || read_disk_body(&dir, url).is_some());
    }

    let second = launch();
    for (url, in_rx, go_tx) in [
        (&vary, vary_in_rx, vary_go_tx),
        (&mismatch, tag_in_rx, tag_go_tx),
    ] {
        let (done_tx, done_rx) = mpsc::channel();
        let done_tx = Mutex::new(done_tx);
        let load1 = second
            .load(url, false, move || {
                let _ = done_tx.lock().unwrap().send(());
            })
            .unwrap();
        in_rx.recv_timeout(SETTLED).expect("load 1 reached server");

        assert_eq!(bytes(&fetched(&second, url).unwrap()), v2);
        wait_until("v2 stored on disk", || {
            disk::Disk::new(dir.clone(), disk::DISK_BYTES)
                .get(url)
                .is_some_and(|e| e.head.validators() == [("if-none-match", "\"v2\"")])
        });

        go_tx.send(()).unwrap();
        if !load1.settled() {
            done_rx.recv_timeout(SETTLED).expect("load 1 settles");
        }
        wait_until("load 1 finished", || {
            second.running.load(Ordering::SeqCst) == 0
        });

        assert_eq!(
            read_disk_body(&dir, url).as_deref(),
            Some(v2.as_slice()),
            "{url}: v2 must survive a late 304 fallback"
        );
    }
    wait_until("idle", || {
        first.running.load(Ordering::SeqCst) == 0 && second.running.load(Ordering::SeqCst) == 0
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_spool_failure_on_304_keeps_the_stored_entry() {
    let v1 = png(4, 3, [10, 20, 30, 255]);
    let v1_srv = v1.clone();
    let asks = Arc::new(AtomicUsize::new(0));
    let asks_srv = asks.clone();
    let origin = serve(move |_, headers| {
        asks_srv.fetch_add(1, Ordering::SeqCst);
        if headers.contains("if-none-match: \"v1\"") {
            Answer::Headed(
                304,
                "Cache-Control: max-age=3600\r\nETag: \"v1\"\r\n".into(),
                Vec::new(),
            )
        } else {
            Answer::Headed(
                200,
                "Cache-Control: no-cache\r\nETag: \"v1\"\r\n".into(),
                v1_srv.clone(),
            )
        }
    });

    let dir = temp_dir("spool-fail-304");
    let url = format!("{origin}/spool.png");
    let launch = || {
        Downloads::with(
            Policy {
                cache: 0,
                ..Policy::default()
            },
            Some(disk::Disk::new(dir.clone(), disk::DISK_BYTES)),
        )
    };
    let first = launch();
    assert_eq!(bytes(&fetched(&first, &url).unwrap()), v1);
    wait_until("stored", || read_disk_body(&dir, &url).is_some());

    // Fail spooling while validating: must not refetch whole or delete the valid disk entry.
    let second = launch();
    second.fail_spool.store(true, Ordering::SeqCst);
    assert!(fetched(&second, &url).is_err());
    wait_until("idle", || second.running.load(Ordering::SeqCst) == 0);
    assert_eq!(asks.load(Ordering::SeqCst), 2, "no full-GET fallback");
    assert_eq!(read_disk_body(&dir, &url).as_deref(), Some(v1.as_slice()));

    // Once spooling recovers, the preserved entry validates cleanly.
    second.fail_spool.store(false, Ordering::SeqCst);
    assert_eq!(bytes(&fetched(&second, &url).unwrap()), v1);
    assert_eq!(asks.load(Ordering::SeqCst), 3);
    wait_until("idle", || {
        first.running.load(Ordering::SeqCst) == 0 && second.running.load(Ordering::SeqCst) == 0
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_refresh_keeps_its_retry_after_while_the_stale_disk_entry_still_shows() {
    let v1 = png(4, 3, [10, 20, 30, 255]);
    let v2 = png(4, 3, [70, 60, 50, 255]);
    let (v1_srv, v2_srv) = (v1.clone(), v2.clone());
    let asks: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
    let asks_srv = asks.clone();
    let (refresh_tx, refresh_rx) = mpsc::channel();
    let refresh_tx = Mutex::new(refresh_tx);
    let origin = serve(move |path, headers| {
        let n = *asks_srv
            .lock()
            .unwrap()
            .entry(path.to_owned())
            .and_modify(|n| *n += 1)
            .or_insert(1);
        match (path, n) {
            ("/swr.png" | "/swr-body.png", 1) => Answer::Headed(
                200,
                "Cache-Control: max-age=0, stale-while-revalidate=3600\r\n".into(),
                v1_srv.clone(),
            ),
            ("/swr.png", 2) => {
                let _ = refresh_tx.lock().unwrap().send(path.to_owned());
                Answer::RetryAfter(429, "600".into())
            }
            ("/swr-body.png", 2) => {
                let _ = refresh_tx.lock().unwrap().send(path.to_owned());
                Answer::Headed(429, "Retry-After: 600\r\n".into(), b"slow down".to_vec())
            }
            ("/swr.png" | "/swr-body.png", _) => Answer::Headed(
                200,
                "Cache-Control: max-age=3600\r\n".into(),
                v2_srv.clone(),
            ),
            ("/validate.png", 1) => Answer::Headed(
                200,
                "Cache-Control: no-cache\r\nETag: \"v1\"\r\n".into(),
                v1_srv.clone(),
            ),
            ("/validate.png", 2) => Answer::RetryAfter(429, "600".into()),
            ("/validate.png", _) if headers.contains("if-none-match: \"v1\"") => Answer::Headed(
                304,
                "Cache-Control: max-age=3600\r\nETag: \"v1\"\r\n".into(),
                Vec::new(),
            ),
            _ => Answer::Status(500),
        }
    });

    let dir = temp_dir("refresh-retry-after");
    let swr = format!("{origin}/swr.png");
    let swr_body = format!("{origin}/swr-body.png");
    let validate = format!("{origin}/validate.png");
    let launch = || {
        Downloads::with(
            Policy {
                cache: 0,
                ..Policy::default()
            },
            Some(disk::Disk::new(dir.clone(), disk::DISK_BYTES)),
        )
    };
    let first = launch();
    for url in [&swr, &swr_body, &validate] {
        assert_eq!(bytes(&fetched(&first, url).unwrap()), v1);
        wait_until("stored", || read_disk_body(&dir, url).is_some());
    }

    // Both bodiless and error-body 429 refreshes record their cooldown without losing the disk copy.
    let second = launch();
    for (url, path) in [(&swr, "/swr.png"), (&swr_body, "/swr-body.png")] {
        assert_eq!(bytes(&fetched(&second, url).unwrap()), v1);
        assert_eq!(
            refresh_rx
                .recv_timeout(SETTLED)
                .expect("refresh hit server"),
            path
        );
        wait_until("refresh finished", || {
            second.running.load(Ordering::SeqCst) == 0
                && second.refreshes.lock().unwrap().is_empty()
        });
        assert_eq!(asks.lock().unwrap()[path], 2);

        // Remount with no memory cache: still shows the stale disk copy and asks nothing.
        assert_eq!(bytes(&fetched(&second, url).unwrap()), v1);
        wait_until("second remount idle", || {
            second.running.load(Ordering::SeqCst) == 0
                && second.refreshes.lock().unwrap().is_empty()
        });
        assert_eq!(
            asks.lock().unwrap()[path],
            2,
            "{path}: refresh Retry-After must block immediate re-asks"
        );
        assert_eq!(read_disk_body(&dir, url).as_deref(), Some(v1.as_slice()));
    }

    // Once cooldown expires, the next remount refreshes to v2.
    second.cooling.lock().unwrap().clear();
    assert_eq!(bytes(&fetched(&second, &swr).unwrap()), v1);
    wait_until("refreshed to v2 after cooldown", || {
        read_disk_body(&dir, &swr).as_deref() == Some(v2.as_slice())
    });

    // A stale Validate entry survives a transient 429, obeys cooldown, and later sends its ETag.
    let err = fetched(&second, &validate).unwrap_err();
    assert!(err.transient && err.after.is_some());
    assert_eq!(asks.lock().unwrap()["/validate.png"], 2);
    let cooled = fetched(&second, &validate).unwrap_err();
    assert_eq!(cooled.after, err.after);
    assert_eq!(asks.lock().unwrap()["/validate.png"], 2);
    second.cooling.lock().unwrap().clear();
    assert_eq!(bytes(&fetched(&second, &validate).unwrap()), v1);
    assert_eq!(asks.lock().unwrap()["/validate.png"], 3);
    wait_until("idle", || {
        first.running.load(Ordering::SeqCst) == 0 && second.running.load(Ordering::SeqCst) == 0
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn vary_accept_encoding_separates_transports() {
    let v1 = png(4, 3, [10, 20, 30, 255]);
    let v2 = png(4, 3, [200, 100, 50, 255]);
    let (v1_srv, v2_srv) = (v1.clone(), v2.clone());
    let origin = serve(move |_, headers| {
        let body = if headers.contains("accept-encoding: gzip, deflate, br") {
            v2_srv.clone()
        } else {
            assert!(
                headers.contains("accept-encoding: gzip, br"),
                "rustls sends its declared Accept-Encoding: {headers}"
            );
            v1_srv.clone()
        };
        Answer::Headed(
            200,
            "Cache-Control: max-age=3600\r\nVary: Accept-Encoding\r\n".into(),
            body,
        )
    });

    let dir = temp_dir("vary-ae");
    let url = format!("{origin}/ae.png");
    let launch = |ae| {
        Downloads::with_accept_encoding(
            Policy {
                cache: 0,
                ..Policy::default()
            },
            Some(disk::Disk::new(dir.clone(), disk::DISK_BYTES)),
            ae,
        )
    };

    let rustls_first = launch("gzip, br");
    assert_eq!(bytes(&fetched(&rustls_first, &url).unwrap()), v1);
    wait_until("stored", || read_disk_body(&dir, &url).is_some());

    // Same Accept-Encoding hits the disk cache with no network request.
    let rustls_second = launch("gzip, br");
    assert_eq!(bytes(&fetched(&rustls_second, &url).unwrap()), v1);
    assert_eq!(rustls_second.fetches.load(Ordering::Relaxed), 0);

    // Switching to another transport's Accept-Encoding misses and refetches.
    let http_engine = launch("gzip, deflate, br");
    assert_eq!(bytes(&fetched(&http_engine, &url).unwrap()), v2);
    assert_eq!(http_engine.fetches.load(Ordering::Relaxed), 1);
    wait_until("idle before cleanup", || {
        rustls_first.running.load(Ordering::SeqCst) == 0
            && rustls_second.running.load(Ordering::SeqCst) == 0
            && http_engine.running.load(Ordering::SeqCst) == 0
    });
    std::fs::remove_dir_all(dir).unwrap();
}
