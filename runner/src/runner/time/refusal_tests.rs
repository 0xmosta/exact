//! What a refused refresh leaves of its turn's announcements.
use crate::{
    Answer, CallHow, Changed, DataError, DataSource, Native, Runner, RunnerError, Store, Value,
};
use exact_kernel::Kernel;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const APP: &str = r#"
shape Line
  n: number
component App
  state bumps = 0
  resource first = first() as shape Line
  resource second = second() as shape Line
  derive ratio = 1 / first.n
  tool bump writes "Count up." = bump
  action bump
    bumps = bumps + 1
  view
    column
      text `${ratio}`
      text `${second.n}`
"#;

/// Each resource watches the topic `<its source> changed`. While `broken`,
/// `first` answers what makes `ratio` non-finite, so its refresh is refused,
/// and announces `meanwhile` as it answers.
#[derive(Default)]
struct Device {
    broken: bool,
    meanwhile: Vec<String>,
    second_asks: usize,
    native: Native,
    changed: Changed,
}

impl DataSource for Device {
    fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, DataError> {
        unreachable!("the fixture implements answer")
    }

    fn answer(
        &mut self,
        store: &mut Store,
        source: &str,
        _: &[Value],
    ) -> Result<Answer, DataError> {
        store.observe_topic(&format!("{source} changed"));
        let number = if source == "second" {
            self.second_asks += 1;
            1.0
        } else if self.broken {
            for topic in &self.meanwhile {
                self.native.changed(topic);
            }
            0.0
        } else {
            1.0
        };
        Ok(Answer::Now(Value::record(vec![Value::Number(number)])))
    }

    fn native(&self) -> Option<Native> {
        Some(self.native.clone())
    }

    fn changes(&mut self, changed: Changed) {
        self.changed = changed;
    }
}

/// A runner whose `first` is broken, and how often its host was woken.
fn runner() -> (Runner<Device>, Arc<AtomicUsize>) {
    let plan = contract::compile(APP).unwrap();
    let mut r = Runner::boot(
        plan,
        Device::default(),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let wakes = Arc::new(AtomicUsize::new(0));
    let listener_wakes = wakes.clone();
    r.listen(Arc::new(move || {
        listener_wakes.fetch_add(1, Ordering::Relaxed);
    }));
    r.data().broken = true;
    (r, wakes)
}

/// The control word by which a module emits its event `name`.
fn event(name: &str) -> String {
    format!(r#"exact-event:{{"extension":"bell","event":"{name}","args":[],"seq":1}}"#)
}

/// What the journal shows handled since line `from`, in order: `second` for
/// each ask of it, and each emitted event's name (the plan hears none, and
/// the journal says so as each is raised).
fn handled(r: &Runner<Device>, from: usize) -> Vec<&str> {
    r.journal()
        .skip(from)
        .filter_map(|line| line.split_once(' ').map(|(_, line)| line))
        .filter_map(|line| match line.strip_prefix("bell.") {
            Some(event) => event.split_once(':').map(|(name, _)| name),
            None => line.starts_with("query second:").then_some("second"),
        })
        .collect()
}

fn assert_ratio_refused(error: Option<RunnerError>) {
    assert!(
        matches!(error.as_ref(), Some(RunnerError::NonFiniteValue { name }) if name == "ratio"),
        "{error:?}"
    );
}

#[test]
fn a_refused_topic_refresh_leaves_later_words_and_topics_in_order() {
    let (mut r, _) = runner();
    let second_asks = r.data_ref().second_asks;
    let journal_start = r.journal().count();
    let native = r.native_slot();
    for topic in [
        "first changed",
        &event("chime"),
        "second changed",
        &event("toll"),
    ] {
        native.changed(topic);
    }
    // Said during the refused refresh: the word that waits last, an older
    // one, and a new one.
    r.data().meanwhile = vec![event("toll"), event("chime"), event("late")];

    assert_ratio_refused(r.apply_announced().1);
    assert_eq!(r.data_ref().second_asks, second_asks);
    assert!(handled(&r, journal_start).is_empty());
    assert!(r.has_announced());

    // Said again while they wait: the last word and a topic, each once, as
    // before the turn.
    native.changed(&event("late"));
    native.changed("second changed");
    let (receipts, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(receipts.len(), 1);
    assert_eq!(r.data_ref().second_asks, second_asks + 1);
    let expected = ["chime", "second", "toll", "chime", "late"];
    assert_eq!(handled(&r, journal_start), expected);
    assert!(!r.has_announced());

    let (receipts, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert!(receipts.is_empty());
    assert_eq!(handled(&r, journal_start), expected);
}

#[test]
fn a_word_the_refused_turn_left_last_stands_for_its_repeat() {
    let (mut r, _) = runner();
    let journal_start = r.journal().count();
    let native = r.native_slot();
    native.changed("first changed");
    native.changed(&event("chime"));
    // Said during the refused refresh, which leaves `chime` unhandled.
    r.data().meanwhile = vec![event("chime"), event("toll"), event("chime")];

    assert_ratio_refused(r.apply_announced().1);
    let (_, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(handled(&r, journal_start), ["chime", "toll", "chime"]);
}

#[test]
fn a_disclosure_joins_the_one_the_refused_turn_left_last() {
    let (mut r, _) = runner();
    let native = r.native_slot();
    let lamp = |state: &str| format!(r#"exact-state:{{"extension":"lamp","state":{state}}}"#);
    native.changed("first changed");
    native.changed(&lamp(r#"{"on":true,"hue":1}"#));
    // Said during the refused refresh, which leaves the first unhandled.
    r.data().meanwhile = vec![lamp(r#"{"on":false}"#)];

    assert_ratio_refused(r.apply_announced().1);
    let queue = &r.announced.queue.lock().unwrap().items;
    let [super::Announced::Word(word)] = queue.as_slice() else {
        panic!("one word waits");
    };
    let said: serde_json::Value =
        serde_json::from_str(word.strip_prefix("exact-state:").unwrap()).unwrap();
    let joined = serde_json::json!({ "extension": "lamp", "state": { "on": false, "hue": 1 } });
    assert_eq!(said, joined);
}

#[test]
fn words_queued_during_a_refused_turn_keep_the_places_they_took() {
    let (mut r, _) = runner();
    let native = r.native_slot();
    native.changed("first changed");
    // Said during the refused refresh: a claim on each side of an event that
    // the 256 events after it displace, which leaves the claims side by side.
    let claim = r#"exact-foreground-service:{"extension":"bell","kind":"call","types":["phoneCall"],"claimed":true}"#;
    let mut meanwhile = vec![claim.to_owned(), event("e0"), claim.to_owned()];
    meanwhile.extend((1..=256).map(|seq| event(&format!("e{seq}"))));
    r.data().meanwhile = meanwhile;

    assert_ratio_refused(r.apply_announced().1);
    let (_, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    let claims = r
        .journal()
        .filter(|line| line.ends_with("foreground service phoneCall: claimed"));
    assert_eq!(claims.count(), 2);
}

/// How many times the runner was told the fixture's claim.
fn claims(r: &Runner<Device>) -> usize {
    r.journal()
        .filter(|line| line.ends_with("foreground service phoneCall: claimed"))
        .count()
}

const CLAIM: &str = r#"exact-foreground-service:{"extension":"bell","kind":"call","types":["phoneCall"],"claimed":true}"#;

// Open (second review round, Astra's first finding): `put_back` takes the
// claim for a repeat of the one the turn left, because the event said
// between them was displaced before the turn was refused.
#[test]
fn a_word_said_after_a_displaced_event_does_not_repeat_what_the_turn_left() {
    let (mut r, _) = runner();
    let native = r.native_slot();
    native.changed("first changed");
    native.changed(CLAIM);
    let mut meanwhile = vec![event("e0"), CLAIM.to_owned()];
    meanwhile.extend((1..=256).map(|seq| event(&format!("e{seq}"))));
    r.data().meanwhile = meanwhile;

    assert_ratio_refused(r.apply_announced().1);
    let (_, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(claims(&r), 2);
}

// Open (second review round, Astra's second finding): the topic said again is
// answered by the copy the turn left, so the claim behind it repeats the entry
// just before it, as it does when no turn is refused; `put_back` queues it.
#[test]
fn a_word_behind_a_topic_the_turn_left_waiting_repeats_the_word_before_it() {
    let (mut r, _) = runner();
    let native = r.native_slot();
    native.changed("first changed");
    native.changed(&event("toll"));
    native.changed("meter");
    native.changed(CLAIM);
    r.data().meanwhile = vec!["meter".to_owned(), CLAIM.to_owned()];

    assert_ratio_refused(r.apply_announced().1);
    let (_, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(claims(&r), 1);
}

#[test]
fn a_refused_source_refresh_leaves_later_topics_and_words_in_order() {
    let (mut r, wakes) = runner();
    let journal_start = r.journal().count();
    let native = r.native_slot();
    native.changed("second changed");
    r.announce_source("first");
    r.data_ref().changed.topic("second changed");
    native.changed(&event("chime"));

    // The commit made before the refusal is handed over with the error.
    let before = wakes.load(Ordering::Relaxed);
    let (receipts, error) = r.apply_announced();
    assert_ratio_refused(error);
    assert_eq!(receipts.len(), 1);
    assert_eq!(handled(&r, journal_start), ["second"]);
    assert!(r.has_announced());
    assert!(wakes.load(Ordering::Relaxed) > before);

    let (receipts, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(receipts.len(), 1);
    assert_eq!(handled(&r, journal_start), ["second", "second", "chime"]);
    assert!(!r.has_announced());
}

#[test]
fn a_topic_refresh_refused_ahead_of_a_source_leaves_the_source() {
    let (mut r, _) = runner();
    let journal_start = r.journal().count();
    let native = r.native_slot();
    native.changed("first changed");
    r.announce_source("second");
    r.data_ref().changed.topic("second changed");
    native.changed(&event("chime"));

    assert_ratio_refused(r.apply_announced().1);
    assert!(handled(&r, journal_start).is_empty());

    // The source's refresh, then its topic's, each a commit, then the event.
    let (receipts, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(receipts.len(), 2);
    assert_eq!(handled(&r, journal_start), ["second", "second", "chime"]);
}

#[test]
fn a_refused_turn_leaves_a_waiting_call_to_the_next_call_it_asks_for() {
    let (mut r, wakes) = runner();
    let agent = CallHow {
        door: "agent".into(),
        ..CallHow::default()
    };
    r.call_tool("bump", "{}", agent).unwrap();
    r.native_slot().changed("first changed");
    r.announce_source("second");

    let before = wakes.load(Ordering::Relaxed);
    assert_ratio_refused(r.apply_announced().1);
    assert_eq!(r.slot("bumps"), Some(&Value::Number(0.)));
    assert!(wakes.load(Ordering::Relaxed) > before);

    // The call is owed whatever else waits: the source's refresh can go first.
    assert!(r.apply_announced_sources().1.is_none());
    assert!(r.has_announced());
    let (_, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(r.slot("bumps"), Some(&Value::Number(1.)));
}

#[test]
fn the_events_left_by_a_refused_turn_stay_within_the_queue_s_bound() {
    let (mut r, _) = runner();
    let journal_start = r.journal().count();
    let native = r.native_slot();
    native.changed("first changed");
    for seq in 0..256 {
        native.changed(&event(&format!("e{seq}")));
    }
    r.data().meanwhile = vec![event("e256"), event("e257")];

    assert_ratio_refused(r.apply_announced().1);
    assert!(handled(&r, journal_start).is_empty());

    // The two said meanwhile displaced the two oldest that waited.
    let (_, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    let expected: Vec<_> = (2..258).map(|seq| format!("e{seq}")).collect();
    assert_eq!(handled(&r, journal_start), expected);
    assert!(r
        .journal()
        .any(|line| line.ends_with("module announcements: dropped 2 emitted events")));
}

#[test]
fn a_poisoned_runner_keeps_nothing_of_a_refused_turn() {
    let (mut r, wakes) = runner();
    let journal_start = r.journal().count();
    let native = r.native_slot();
    native.changed("second changed");
    native.changed(&event("chime"));
    r.poison();

    let before = wakes.load(Ordering::Relaxed);
    let (_, error) = r.apply_announced();
    assert!(matches!(error, Some(RunnerError::Poisoned)), "{error:?}");
    assert!(handled(&r, journal_start).is_empty());
    assert!(!r.has_announced());
    assert_eq!(wakes.load(Ordering::Relaxed), before);
}

#[test]
fn land_then_leaves_later_sources_where_they_wait() {
    let (mut r, wakes) = runner();
    let journal_start = r.journal().count();
    let native = r.native_slot();
    native.changed(&event("chime"));
    r.announce_source("first");
    r.announce_source("second");
    native.changed(&event("toll"));

    let before = wakes.load(Ordering::Relaxed);
    assert_ratio_refused(r.land_then().error);
    assert!(handled(&r, journal_start).is_empty());
    assert_eq!(wakes.load(Ordering::Relaxed), before);

    let (_, error) = r.apply_announced();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(handled(&r, journal_start), ["chime", "second", "toll"]);
}
