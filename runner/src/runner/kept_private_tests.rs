//! An app whose grants keep no answers keeps those of the resources its
//! author marks `keep` (LLP 1069.008.000 D7): Health's rows, the contacts',
//! the calendars' (LLP 1133.018 D8). The source loads after first pixel, as
//! an app's TypeScript does.
use super::*;

const LINES: [&str; 4] = ["health-read", "contacts", "calendar", "calendar-write-only"];

fn marked() -> Plan {
    let mut plan = plan(2, false);
    plan.resources[0].keep = true;
    plan
}

fn marked_entry(args: &[Value], value: &str) -> Vec<(String, Vec<u8>)> {
    let bytes = kept::encode_marked(args, &Value::str(value), true);
    vec![(kept::kept_name("answer"), bytes)]
}

fn private(line: &'static str) -> Source {
    Source {
        private: Some(line),
        ..Source::default()
    }
}

fn removed(r: &Runner<Source>) -> Vec<String> {
    (r.store.writes().iter())
        .filter(|w| w.value.is_none())
        .map(|w| w.name.clone())
        .collect()
}

fn not_kept(r: &Runner<Source>) -> usize {
    r.journal()
        .filter(|l| l.contains("not kept: resource `answer`"))
        .count()
}

#[test]
fn only_a_marked_resource_keeps_its_answer_and_seeds_the_first_frame() {
    for line in LINES {
        let mut r = boot(
            marked(),
            private(line),
            marked_entry(&[Value::str("A")], "kept"),
        );
        shows(&r, "kept");
        assert!(state(&r).kept_seed, "{line}");
        assert!(removed(&r).is_empty(), "{line}");
        assert!(
            (r.journal())
                .any(|l| l.ends_with("answer shows its kept answer from the last session")),
            "{line}: the boot names what seeded"
        );
        r.data.ready = true;
        assert!(r.data_ready().unwrap().is_some());
        shows(&r, "fresh");
        let fresh = kept::encode_marked(&[Value::str("A")], &Value::str("fresh"), true);
        assert_eq!(
            r.store.kept(&kept::kept_name("answer")),
            Some(&fresh[..]),
            "{line}"
        );

        // Unmarked, the same entry is forgotten before the first frame, and
        // the fresh answer is never kept.
        let mut r = boot(
            plan(2, false),
            private(line),
            marked_entry(&[Value::str("A")], "kept"),
        );
        shows(&r, "loading");
        assert!(!state(&r).kept_seed, "{line}");
        assert_eq!(removed(&r), [kept::kept_name("answer")], "{line}");
        r.data.ready = true;
        assert!(r.data_ready().unwrap().is_some());
        shows(&r, "fresh");
        assert_eq!(r.store.kept(&kept::kept_name("answer")), None, "{line}");
        assert_eq!(answer_writes(&r), 1, "{line}: only the removal");
    }
}

/// An entry kept before the mark was added (or before the grant, or by an
/// older build) carries no mark: the boot forgets it, and a mark added now
/// does not bless it. So does an entry no resource of this plan is marked for.
#[test]
fn the_boot_forgets_an_entry_written_before_the_mark_or_for_no_marked_resource() {
    let gone = kept::kept_name("gone");
    for line in LINES {
        let mut snapshot = entry(&[Value::str("A")], &Value::str("kept"));
        snapshot.push((
            gone.clone(),
            kept::encode_marked(&[], &Value::str("x"), true),
        ));
        let r = boot(marked(), private(line), snapshot);
        shows(&r, "loading");
        assert!(!state(&r).kept_seed, "{line}");
        assert_eq!(
            removed(&r),
            [kept::kept_name("answer"), gone.clone()],
            "{line}"
        );
        assert!(
            !(r.journal()).any(|l| l.contains("kept answer from the last session")),
            "{line}"
        );
    }
    // What the boot did not read it cannot see the mark of: forgotten.
    let mut r = boot(marked(), private("health-read"), Vec::new());
    r.forget_unread_kept(&[kept::kept_name("answer")]);
    assert_eq!(removed(&r), [kept::kept_name("answer")]);
}

#[test]
fn a_marked_resource_whose_ask_called_native_code_keeps_nothing_and_says_so_once() {
    for line in LINES {
        for later in [false, true] {
            let source = Source {
                native: true,
                later,
                ..private(line)
            };
            let mut r = boot(marked(), source, marked_entry(&[Value::str("A")], "kept"));
            shows(&r, "kept");
            r.data.ready = true;
            assert!(r.data_ready().unwrap().is_some());
            if later {
                let ticket = r.take_requests().remove(0).ticket;
                r.fulfill(ticket, Outcome::Storage(vec![])).unwrap();
            }
            shows(&r, "fresh");
            assert_eq!(r.store.kept(&kept::kept_name("answer")), None, "{line}");
            assert_eq!(removed(&r), [kept::kept_name("answer")], "{line}");
            assert_eq!(not_kept(&r), 1, "{line}, later={later}");
            r.data.value = Value::str("again");
            r.act("refresh", vec![]).unwrap();
            if later {
                let ticket = r.take_requests().remove(0).ticket;
                r.fulfill(ticket, Outcome::Storage(vec![])).unwrap();
            }
            shows(&r, "again");
            assert_eq!(r.store.kept(&kept::kept_name("answer")), None, "{line}");
            assert_eq!(not_kept(&r), 1, "{line}, later={later}: once");
        }
    }
}

/// Without such a grant the mark changes nothing: an entry kept before it
/// seeds, and an answer native code gave is kept.
#[test]
fn outside_an_app_whose_grants_keep_no_answers_the_mark_changes_nothing() {
    for plan in [plan(2, false), marked()] {
        let source = Source {
            native: true,
            ..Source::default()
        };
        let mut r = boot(plan, source, entry(&[Value::str("A")], &Value::str("kept")));
        shows(&r, "kept");
        assert!(removed(&r).is_empty());
        r.data.ready = true;
        assert!(r.data_ready().unwrap().is_some());
        shows(&r, "fresh");
        assert!(r.store.kept(&kept::kept_name("answer")).is_some());
        assert_eq!(not_kept(&r), 0);
    }
}
