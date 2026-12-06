//! Request and stream idle deadlines across the Rust module seam
//! (LLP 1016 D4, LLP 1016.000 D11).
use super::*;

#[test]
fn deadlines_cross_the_rust_module_seam() {
    let round_trip = |answer: Answer, expected_tag: u8| {
        let mut encoded = Writer::default();
        encode_result(&mut encoded, Ok(answer.clone()));
        let bytes = encoded.into_vec();
        assert_eq!(bytes[0], expected_tag);
        let mut reader = Reader::new(&bytes);
        assert_eq!(read_result(&mut reader).unwrap(), Ok(answer));
        end(&reader).unwrap();
    };
    let url = "https://example.test/shop";
    for request in [
        Request::get(url).timeout(5_000),
        Request::post_json(url, "x").timeout(1),
        Request::get(url).independent_http(4096).timeout(3_600_000),
        Request::get(url)
            .held()
            .cache(CacheMode::NoStore)
            .independent_http(4096)
            .timeout(5_000),
        Request::get(url)
            .held()
            .prefetch()
            .preload("feed")
            .unwrap()
            .cache(CacheMode::ForceCache)
            .timeout(2_500),
    ] {
        round_trip(Answer::Later(request), 19);
    }
    for request in [
        Request::get("https://example.test/events").idle_timeout(5_000),
        Request::get("/events").idle_timeout(1),
        Request::get("wss://example.test/ws").idle_timeout(3_600_000),
        Request::socket("wss://example.test/ws")
            .protocols(["chat.v1"])
            .unwrap()
            .idle_timeout(5_000),
        Request::get("https://example.test/events")
            .held()
            .preload("feed")
            .unwrap()
            .cache(CacheMode::NoStore)
            .independent_http(8192)
            .idle_timeout(2_500),
    ] {
        round_trip(Answer::stream(request), 20);
    }
    // Invalid deadline terms cross the seam intact so host admission refuses
    // them as `FailureKind::Refused` and delivers that outcome to `parse`.
    for (answer, expected_tag) in [
        (Answer::Later(Request::get(url).timeout(0)), 19u8),
        (
            Answer::Later(Request::get(url).timeout(exact_runner::MAX_TIMEOUT_MS + 1)),
            19,
        ),
        (Answer::stream(Request::get(url).timeout(5_000)), 19),
        (Answer::Later(Request::storage(vec![]).timeout(5_000)), 19),
        (
            Answer::Later(Request::capture_surface("w").timeout(5_000)),
            19,
        ),
        (
            Answer::Later(Request::capture_canvas("s", "app:/a.png").timeout(5_000)),
            19,
        ),
        (
            Answer::Later(Request::get("exact-native:").timeout(5_000)),
            19,
        ),
        (Answer::Later(Request::get(url).idle_timeout(5_000)), 20),
        (Answer::stream(Request::get(url).idle_timeout(0)), 20),
        (
            Answer::stream(Request::get(url).idle_timeout(exact_runner::MAX_TIMEOUT_MS + 1)),
            20,
        ),
        (
            Answer::stream(Request::get(url).long_poll("c", "s").idle_timeout(5_000)),
            20,
        ),
        (
            Answer::stream(Request::get("ftp://example.test/x").idle_timeout(5_000)),
            20,
        ),
        (
            Answer::Later(Request::storage(vec![]).idle_timeout(5_000)),
            20,
        ),
        (
            Answer::stream(Request::get(url).timeout(5_000).idle_timeout(5_000)),
            19,
        ),
        (
            Answer::Later(Request::get(url).timeout(5_000).idle_timeout(5_000)),
            19,
        ),
    ] {
        let Answer::Later(ref req) = answer else {
            unreachable!()
        };
        assert!(req.timeout_refusal().is_some(), "{req:?}");
        round_trip(answer, expected_tag);
    }
    let timeout = Outcome::Failed {
        kind: FailureKind::Timeout,
        message: "the request timed out after 5000 ms".into(),
    };
    let mut encoded = Writer::default();
    encode_outcome(&mut encoded, &timeout);
    let bytes = encoded.into_vec();
    assert_eq!(bytes[0], 9);
    let mut reader = Reader::new(&bytes);
    assert_eq!(read_outcome(&mut reader).unwrap(), timeout);
    end(&reader).unwrap();
}

#[test]
fn invalid_deadline_results_and_unknown_tags_are_refused_before_effects() {
    let prefix = || {
        let mut w = header(2);
        w.u8(1);
        w.u32(0);
        w.u32(0);
        w.u32(1);
        w.string("token");
        w.u8(1);
        w.string("private");
        w.u32(0);
        w.u8(0);
        w.string("");
        w
    };
    let check = |data: &[u8]| {
        let mut store = Store::new("secret.keep token", []);
        assert!(call_reply(data, &mut store).is_err());
        assert!(store.take_writes().is_empty());
        assert_eq!(store.reads(), 0);
    };
    for answer in [
        Answer::Later(Request::get("https://e.t/a").timeout(5_000)),
        Answer::stream(Request::get("https://e.t/e").idle_timeout(5_000)),
    ] {
        let mut w = prefix();
        encode_result(&mut w, Ok(answer));
        let data = w.into_vec();
        for len in 0..data.len() {
            check(&data[..len]);
        }
    }
    for (outer, bad_inner) in [
        (19u8, &[0u8, 2, 3, 4, 18, 19, 21, 255][..]),
        (20u8, &[0u8, 2, 3, 4, 18, 19, 20, 21, 255][..]),
    ] {
        for &inner in bad_inner {
            let mut w = prefix();
            w.u8(outer);
            w.u32(5_000);
            w.u8(inner);
            check(&w.into_vec());
        }
    }
    // Unknown tags (what an older reader sees for 19/20) fail before writes apply.
    for tag in [21u8, 255] {
        let mut w = prefix();
        w.u8(tag);
        check(&w.into_vec());
    }
    // Held cannot wrap non-HTTP storage even beneath a deadline wrapper.
    for outer in [19u8, 20] {
        let mut w = prefix();
        w.u8(outer);
        w.u32(5_000);
        w.u8(15);
        encode_result(&mut w, Ok(Answer::Later(Request::storage(vec![]))));
        check(&w.into_vec());
    }
}

/// Differential check: every request without a deadline encodes to the exact
/// bytes `origin/main` produced before tags 19 and 20 were added.
#[test]
fn requests_without_deadlines_keep_origin_main_bytes() {
    let encode = |answer: Answer| {
        let mut w = Writer::default();
        encode_result(&mut w, Ok(answer));
        w.into_vec()
    };
    let expected: [(&str, Answer, &[u8]); 10] = [
        (
            "get",
            Answer::Later(Request::get("https://e.t/a")),
            b"\x01\x00\x00\x00\x00\x00\x03\x00\x00\x00GET\x0d\x00\x00\x00https://e.t/a\x00\x00\x00\x00\x00\x00\x00\x00",
        ),
        (
            "post",
            Answer::Later(Request::post_json("https://e.t/b", "x")),
            b"\x01\x00\x00\x00\x00\x00\x04\x00\x00\x00POST\x0d\x00\x00\x00https://e.t/b\x01\x00\x00\x00\x0c\x00\x00\x00content-type\x10\x00\x00\x00application/json\x01\x00\x00\x00x",
        ),
        (
            "ind",
            Answer::Later(Request::get("https://e.t/a").independent_http(4096)),
            b"\x06\x00\x10\x00\x00\x00\x00\x00\x00\x00\x03\x00\x00\x00GET\x0d\x00\x00\x00https://e.t/a\x00\x00\x00\x00\x00\x00\x00\x00",
        ),
        (
            "sse",
            Answer::stream(Request::get("https://e.t/e").independent_http(8192)),
            b"\x09\x00\x20\x00\x00\x00\x00\x00\x00\x00\x03\x00\x00\x00GET\x0d\x00\x00\x00https://e.t/e\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00",
        ),
        (
            "poll",
            Answer::stream(
                Request::get("https://e.t/p")
                    .independent_http(4096)
                    .long_poll("c", "s"),
            ),
            b"\x0a\x00\x10\x00\x00\x00\x00\x00\x00\x00\x03\x00\x00\x00GET\x0d\x00\x00\x00https://e.t/p\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00c\x01\x00\x00\x00s\x00",
        ),
        (
            "ws",
            Answer::stream(Request::socket("wss://e.t/w").protocols(["v1"]).unwrap()),
            b"\x0b\x00\x00\x10\x00\x00\x00\x00\x00\x00\x03\x00\x00\x00GET\x0b\x00\x00\x00wss://e.t/w\x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00\x02\x00\x00\x00v1",
        ),
        (
            "cache",
            Answer::Later(Request::get("https://e.t/a").cache(CacheMode::NoStore)),
            b"\x0c\x08\x00\x00\x00no-store\x01\x00\x00\x00\x00\x00\x03\x00\x00\x00GET\x0d\x00\x00\x00https://e.t/a\x00\x00\x00\x00\x00\x00\x00\x00",
        ),
        (
            "all_wrap",
            Answer::Later(
                Request::get("https://e.t/a")
                    .held()
                    .prefetch()
                    .preload("f")
                    .unwrap()
                    .cache(CacheMode::ForceCache),
            ),
            b"\x0f\x0e\x0d\x01\x00\x00\x00f\x0c\x0b\x00\x00\x00force-cache\x01\x00\x00\x00\x00\x00\x03\x00\x00\x00GET\x0d\x00\x00\x00https://e.t/a\x00\x00\x00\x00\x00\x00\x00\x00",
        ),
        (
            "storage",
            Answer::Later(Request::storage(b"{}".to_vec())),
            b"\x05\x02\x00\x00\x00{}\x00\x00\x00\x00\x00",
        ),
        (
            "canvas",
            Answer::Later(Request::capture_canvas("s", "app:/a.png")),
            b"\x10\x01\x00\x00\x00s\x0a\x00\x00\x00app:/a.png\x00\x00\x00\x00\x00",
        ),
    ];
    for (name, answer, main_bytes) in expected {
        assert_eq!(encode(answer).as_slice(), main_bytes, "{name}");
    }
}
