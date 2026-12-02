use super::{boot_with, slot, Desk, APP};
use crate::source::Source;
use exact_runner::{Advanced, DataError, Event, Runner, RunnerError, Value};

fn boot(tasks: &str) -> Runner<Source> {
    let src = APP.replace(
        "  view\n    column\n",
        &format!(
            r#"  action recordNonFinite
    send rec = save("p")
    send rec = saveNumber(0 / 0)
{tasks}  view
    column
      text pending(rec) ? "busy" : "idle" testId="recording"
      button "Tap" testId="tap" press=tick
"#
        ),
    );
    boot_with(&src, Desk::default())
}

fn tap(r: &mut Runner<Source>, at: f64) -> Advanced {
    let key = r.kernel().find_first_by_test_id("tap").unwrap();
    let view = r.kernel().node_by_key(key).unwrap().id;
    r.dispatch_at(view, Event::Press, at)
}

fn assert_queued_ask_refused(a: &Advanced) {
    assert!(
        matches!(
            &a.error,
            Some(RunnerError::Data {
                resource,
                error: DataError::BadArguments(_),
            }) if resource == "rec"
        ),
        "{a:?}"
    );
}

#[test]
fn a_held_input_yields_the_refused_queued_sends_receipt_before_a_change_action() {
    let mut r = boot("  task watch when not pending(rec) key=pending(rec)\n    change(bump)\n");
    r.land_then();
    r.act("recordNonFinite", vec![]).unwrap();
    let recording = r.kernel().find_first_by_test_id("recording").unwrap();
    let first = tap(&mut r, 10.0);
    assert_queued_ask_refused(&first);
    assert!(first.needs_apply, "{first:?}");
    assert_eq!(r.slot("ticks"), Some(&Value::Number(1.0)));
    assert_eq!(slot(&r, "log"), "");
    assert_eq!(first.receipts.len(), 1);
    assert!(first.receipts[0].receipt.touched.contains(&recording));

    let next = r.advance_timed(10.0);
    assert!(next.error.is_none() && next.needs_apply, "{next:?}");
    assert_eq!(r.slot("ticks"), Some(&Value::Number(2.0)));
    assert_eq!(slot(&r, "log"), "");
    assert!(r.advance_timed(10.0).error.is_none());
    assert_eq!(slot(&r, "log"), " t:p");
}

#[test]
fn a_frame_fires_its_task_after_a_held_inputs_prelude_refuses_a_queued_ask() {
    let mut r = boot(concat!(
        "  task prepare when true key=0\n    change(recordNonFinite)\n",
        "  task frameTick mount\n    every(frame, bump)\n",
    ));
    r.present_frames(true);
    let held = tap(&mut r, 10.0);
    assert!(held.error.is_none() && held.needs_apply, "{held:?}");
    assert_eq!(slot(&r, "log"), "");
    assert_eq!(r.queued(), [("rec".to_string(), 1)]);

    let frame = r.frame(16.0);
    assert_queued_ask_refused(&frame);
    assert_eq!(slot(&r, "log"), " t:p");
    assert!(r.queued().is_empty());
    assert_eq!(r.slot("ticks"), Some(&Value::Number(1.0)), "{frame:?}");
}
