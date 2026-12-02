use super::{assert_replacement_refused, boot_with, Desk, Value, APP};
use crate::source::Read;

#[test]
fn a_wrong_type_replacement_is_refused_without_walking_shared_children() {
    check_replacement_deadline(|| assert_replacement_refused("room:shared-list-merge"));
}

#[test]
fn a_typed_replacement_with_an_oversized_shared_leaf_is_refused_promptly() {
    check_replacement_deadline(|| {
        let src = APP.replace(
            "  view\n",
            concat!(
                "  action appendPair(earlier: string[][][][], later: string[][][][])\n",
                "    send rec = save(\"first\")\n",
                "    send rec = appendNested(earlier)\n",
                "    send rec = appendNested(later)\n",
                "  view\n",
            ),
        );
        let mut r = boot_with(
            &src,
            Desk {
                replace_queue_tail: true,
                ..Desk::default()
            },
        );
        let empty = Value::list(vec![]);
        r.act("appendPair", vec![empty.clone(), Value::list(vec![empty])])
            .unwrap();
        r.advance(0.0).unwrap();
        assert_eq!(
            r.source::<Desk>().asks,
            ["save:first", "appendNested:0", "appendNested:1"]
        );
    });
}

#[test]
fn an_oversized_queue_operand_keeps_both_sends() {
    let src = format!(
        "shape Increment\n  delta: number\n  note: string\n\n{}",
        APP.replace(
            "  view\n",
            concat!(
                "  action countPair(earlier: Increment, later: Increment)\n",
                "    send rec = save(\"first\")\n",
                "    send rec = increment(earlier)\n",
                "    send rec = increment(later)\n",
                "  view\n",
            ),
        )
    );
    let too_long = exact_runner::vm::MAX_STRING + 1;
    let oversized = Value::record(vec![Value::Number(1.0), Value::str(&"x".repeat(too_long))]);
    let valid = Value::record(vec![Value::Number(1.0), Value::str("")]);
    let mut r = boot_with(
        &src,
        Desk {
            replace_queue_tail: true,
            ..Desk::default()
        },
    );
    let oversized_ask = format!("increment:1:{too_long}");
    for (inputs, expected) in [
        (
            [&oversized, &valid],
            [oversized_ask.as_str(), "increment:1:0"],
        ),
        ([&valid, &oversized], ["increment:1:0", &oversized_ask]),
    ] {
        r.act("countPair", inputs.into_iter().cloned().collect())
            .unwrap();
        r.advance(0.0).unwrap();
        assert_eq!(
            r.source::<Desk>().asks,
            ["save:first", expected[0], expected[1]]
        );
        r.source::<Desk>().asks.clear();
    }
}

fn check_replacement_deadline(run: impl FnOnce() + Send + 'static) {
    let (done, completed) = std::sync::mpsc::channel();
    let check = std::thread::spawn(move || {
        run();
        done.send(()).unwrap();
    });
    let result = completed.recv_timeout(std::time::Duration::from_secs(5));
    assert_ne!(
        result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout),
        "replacement check exceeded its five-second deadline"
    );
    check.join().unwrap();
}
