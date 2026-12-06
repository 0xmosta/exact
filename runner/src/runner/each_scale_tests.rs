//! Scaling checks for keyed-family settlement (#3126).

use super::*;
use crate::{Answer, DataError, Outcome, Request, Response, Store};
use exact_kernel::{CommitReceipt, Kernel};
use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static ROW_EXAMINATIONS: Cell<usize> = const { Cell::new(0) };
}

pub(in crate::runner) fn count_row() {
    ROW_EXAMINATIONS.with(|count| count.set(count.get() + 1));
}

fn take_row_examinations() -> usize {
    ROW_EXAMINATIONS.with(|count| count.replace(0))
}

#[derive(Clone, Default)]
struct TestSource;

impl DataSource for TestSource {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }

    fn answer(&mut self, _: &mut Store, source: &str, args: &[Value]) -> Result<Answer, DataError> {
        match source {
            "mediaPath" => {
                let id = match args.first() {
                    Some(Value::Number(n)) => format!("{}", *n as i64),
                    Some(other) => other
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("{other:?}")),
                    None => String::new(),
                };
                Ok(Answer::Later(Request::get(&format!(
                    "https://img.test/{id}"
                ))))
            }
            other => Err(DataError::UnknownSource(other.into())),
        }
    }

    fn parse(
        &mut self,
        _: &mut Store,
        _: &str,
        _: &[Value],
        outcome: Outcome,
    ) -> Result<Answer, DataError> {
        match outcome {
            Outcome::Response(resp) => {
                let text = std::str::from_utf8(&resp.body).unwrap_or("");
                Ok(Answer::Now(Value::str(text)))
            }
            other => panic!("unexpected test outcome: {other:?}"),
        }
    }
}

fn ok_resp(body: &str) -> Outcome {
    Outcome::Response(Response {
        status: 200,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    })
}

fn boot(plan: exact_plan::Plan, source: TestSource) -> Runner<TestSource> {
    Runner::boot(
        plan,
        source,
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap()
}

fn boot_pair(src: &str, source: TestSource) -> (Runner<TestSource>, Runner<TestSource>) {
    let plan = contract::compile(src).unwrap();
    let fast = boot(plan.clone(), source.clone());
    let mut full = boot(plan, source);
    full.set_full_evaluation(true);
    (fast, full)
}

fn assert_runners_agree(fast: &Runner<TestSource>, full: &Runner<TestSource>, ctx: &str) {
    assert_eq!(
        crate::agent::tree(fast),
        crate::agent::tree(full),
        "{ctx}: tree mismatch"
    );
    let declared = fast.plan.resources.len();
    for r in 0..declared {
        let (a, b) = (&fast.resources[r], &full.resources[r]);
        assert_eq!(
            (a.pending, a.current, &a.failed_args, &a.failed_why),
            (b.pending, b.current, &b.failed_args, &b.failed_why),
            "{ctx}: declared resource {r} flags"
        );
        let same = match (a.value.as_ref(), b.value.as_ref()) {
            (Some(x), Some(y)) => Held::equivalent(x, y),
            (None, None) => true,
            _ => false,
        };
        assert!(same, "{ctx}: declared resource {r} value");
    }
}

fn req_id(req: &crate::RequestOut) -> usize {
    req.request
        .url
        .strip_prefix("https://img.test/")
        .expect("mediaPath url")
        .parse()
        .expect("numeric key")
}

fn assert_delivered(
    runner: &Runner<TestSource>,
    receipt: Option<CommitReceipt>,
    slot: usize,
    expected: &str,
    ctx: &str,
) {
    assert!(receipt.is_some(), "{ctx}: reply did not commit");
    let row = &runner.resources[0];
    assert!(
        row.failed_args.is_none() && row.failed_why.is_none(),
        "{ctx}: family failed ({:?})",
        row.failed_why
    );
    let value = row.value.as_ref().expect("family value").get(&runner.plan);
    let Value::List(items) = value else {
        panic!("{ctx}: expected family list, got {value:?}");
    };
    assert_eq!(items[slot].as_str(), Some(expected), "{ctx}: slot {slot}");
}

#[test]
fn keyed_family_scale() {
    let mut failures = Vec::new();
    for n in [12usize, 120, 1200] {
        let src = format!(
            r#"component App
  derive shown = range({n})
  resource files = mediaPath(i) for i in shown key=i as shape string
  view
    column
      text "grid"
"#
        );
        let (mut runner, mut full) = boot_pair(&src, TestSource);
        let reqs = runner.take_requests();
        let full_reqs = full.take_requests();
        assert_eq!(reqs.len(), n);
        assert_eq!(full_reqs.len(), n);

        let mut total = Duration::ZERO;
        let mut max_count = 0usize;
        for idx in [0, n / 2, n - 1] {
            assert_eq!(req_id(&reqs[idx]), idx);
            assert_eq!(req_id(&full_reqs[idx]), idx);
            let body = format!("app:/cache/t/{idx}.webp");
            let ctx = format!("scaling N={n} idx={idx}");
            take_row_examinations();
            let start = Instant::now();
            let receipt = runner.fulfill(reqs[idx].ticket, ok_resp(&body)).unwrap();
            total += start.elapsed();
            assert_delivered(&runner, receipt, idx, &body, &ctx);
            let count = take_row_examinations();
            max_count = max_count.max(count);
            if count > 6 * n {
                failures.push(format!(
                    "N={n} idx={idx}: examined {count} rows (cap {})",
                    6 * n
                ));
            }
            let full_receipt = full.fulfill(full_reqs[idx].ticket, ok_resp(&body)).unwrap();
            assert!(full_receipt.is_some(), "{ctx}: full reply did not commit");
            assert_runners_agree(&runner, &full, &ctx);
        }
        eprintln!(
            "keyed_family_scale N={n}: {:.3} ms/answer (max_rows={max_count}, cap={})",
            total.as_secs_f64() * 1000.0 / 3.0,
            6 * n,
        );
    }

    let scroll_src = r#"component App
  state top = 0
  derive shown = range(120).map(i => top * 18 + i)
  resource files = mediaPath(i) for i in shown key=i as shape string
  action scroll
    top = top + 3
  view
    list id="grid" virtualized=true height=1440 estimated-item-height=170
      for r in range(4000) key=r
        row height=170
          for c in range(18) key=c
            column width=170 height=170
              text `${r * 18 + c}`
"#;
    let mut grid = boot(contract::compile(scroll_src).unwrap(), TestSource);
    let initial_reqs = grid.take_requests();
    assert_eq!(initial_reqs.len(), 120, "initial scroll grid requests");
    for req in initial_reqs {
        let slot = req_id(&req);
        let body = format!("app:/cache/t/{slot}.webp");
        let receipt = grid.fulfill(req.ticket, ok_resp(&body)).unwrap();
        assert_delivered(&grid, receipt, slot, &body, &format!("initial slot={slot}"));
    }
    let mut scroll_time = Duration::ZERO;
    let mut scroll_replies = 0usize;
    for step in 0..48usize {
        grid.act("scroll", vec![]).unwrap();
        let window_start = (step + 1) * 54;
        let reqs = grid.take_requests();
        assert_eq!(reqs.len(), 54, "step {step}: expected 54 new keys");
        for req in reqs {
            let slot = req_id(&req)
                .checked_sub(window_start)
                .expect("key in window");
            let body = format!("app:/cache/t/{scroll_replies}.webp");
            let ctx = format!("step {step} reply {scroll_replies}");
            let start = Instant::now();
            let receipt = grid.fulfill(req.ticket, ok_resp(&body)).unwrap();
            scroll_time += start.elapsed();
            assert_delivered(&grid, receipt, slot, &body, &ctx);
            scroll_replies += 1;
        }
    }
    assert_eq!(scroll_replies, 2592);
    eprintln!(
        "keyed_family_scale scroll (120 keys, 48x54={scroll_replies} answers): {:.3} ms/answer ({:.1} ms total)",
        scroll_time.as_secs_f64() * 1000.0 / scroll_replies as f64,
        scroll_time.as_secs_f64() * 1000.0,
    );

    assert!(
        failures.is_empty(),
        "row examination count exceeded 6N:\n{}",
        failures.join("\n")
    );
}
