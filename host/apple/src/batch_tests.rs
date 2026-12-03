use super::*;

// Exact pre-change finish writer. Compare bytes, not parsed JSON equivalence.
fn old_finish(
    batch: &Batch,
    timers: bool,
    motion: bool,
    clock_ms: f64,
    error: Option<&str>,
) -> String {
    let mut s = String::from("{\"ops\":[");
    s.push_str(&batch.ops.iter().collect::<Vec<_>>().join(","));
    let _ = write!(
        s,
        "],\"timers\":{timers},\"motion\":{motion},\"canvas\":false,\"clock\":{clock_ms},\"error\":"
    );
    match error {
        Some(e) => quote(e, &mut s),
        None => s.push_str("null"),
    }
    s.push('}');
    s
}

#[test]
fn native_publication_ordinary_finish_matches_original_join_bytes() {
    for count in [0, 1, 12] {
        for timers in [false, true] {
            for motion in [false, true] {
                for clock in [0., -0., 123.25] {
                    for error in [None, Some("refused α\n\"\\\u{0001}")] {
                        let mut batch = Batch::new();
                        batch.create(
                            1,
                            "view",
                            &[("text", "α 👩‍🚀 e\u{301}\n\"\\\u{0001}".into())],
                            "{}",
                            &["press"],
                        );
                        batch.props(1, &[("title", "updated".into())], &["text"]);
                        batch.style(1, "{\"opacity\":0.5}");
                        batch.children(1, &[2, 3]);
                        batch.frame(1, -0., 0.1, 200., 400.);
                        batch.content(1, 200., 800., None);
                        batch.present(1, "translate", -0., 0.125);
                        batch.surface(&exact_runner::SurfaceUpdate {
                            view: 1,
                            name: "ordinary".into(),
                            mode: exact_plan::SurfaceArgsMode::Positional,
                            names: vec![],
                            values: vec![exact_plan::Value::str("日本語")],
                            colors: vec![],
                            types: vec![None],
                        });
                        batch.command("focus", &[exact_plan::Value::Number(1.)], None);
                        batch.destroy(3);
                        batch.roots(&[1]);
                        batch.collections("items", "[]");
                        batch.ops.truncate(count);
                        let mut expected = old_finish(&batch, timers, motion, clock, error);
                        let deadline = timers.then_some(16.0);
                        if timers {
                            expected = expected.replacen(
                                ",\"timers\":",
                                ",\"timer_due_ms\":16,\"timers\":",
                                1,
                            );
                        }
                        assert_eq!(
                            batch.finish(deadline, motion, clock, error).as_bytes(),
                            expected.as_bytes()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn surface_work_prepends_typed_bytes_or_a_refusal() {
    use exact_runner::{Request, RequestOut};

    let mut extra = Batch::new();
    extra.surface_work(
        &RequestOut {
            completion: None,
            class: exact_runner::RequestClass::Ordered,
            ticket: 7,
            target: "continue".into(),
            request: Request::restore_surface("world", vec![0, 128, 255]),
            forced: false,
        },
        None,
    );
    let mut finished = Batch::new().finish(None, false, 0., None);
    extra.prepend_to(&mut finished);
    assert!(finished.contains(r#""mode":"restore","name":"world","body":"AID/""#));

    let mut refused = Batch::new();
    refused.surface_work(
        &RequestOut {
            completion: None,
            class: exact_runner::RequestClass::Ordered,
            ticket: 8,
            target: "save".into(),
            request: Request::restore_surface("world", vec![1, 2, 3]),
            forced: false,
        },
        Some("outside the app's grants"),
    );
    let wire = refused.finish(None, false, 0., None);
    assert!(wire.contains(r#""refusal":"outside the app's grants""#));
    assert!(!wire.contains("body"));
}

#[test]
fn ops_buf_prepend_and_append_match_order() {
    let mut a = Batch::new();
    a.destroy(1);
    a.destroy(2);
    let mut b = Batch::new();
    b.destroy(3);
    b.prepend(a);
    let wire = b.finish(None, false, 0., None);
    assert!(wire.starts_with(
        r#"{"ops":[{"op":"destroy","id":1},{"op":"destroy","id":2},{"op":"destroy","id":3}]"#
    ));
}

#[test]
fn share_ack_formats_full_u64_ticket_unsigned() {
    let mut batch = Batch::new();
    batch.share_ack(u64::MAX, "abc");
    let wire = batch.finish(None, false, 0., None);
    assert!(wire.contains(r#""ticket":18446744073709551615,"shareId":"abc""#));
}
