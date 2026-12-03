//! `difftest verify` prints one search, whatever `DIFFTEST_JOBS` is.

use std::process::{Command, Stdio};

/// A program with a persisted state (stored variants), two properties its
/// walks find false (findings to shrink) and an action that refuses.
const APP: &str = r#"component App
  state n = 0 persist
  state angle = 0
  state zero = 0
  derive wave = sin(angle) + cos(sin(n))
  action add
    n = n + 1
  action turn
    angle = angle + 1
  action refuse
    zero = 1 / zero
  view
    column
      text `${wave}` testId="wave"
      button "Add" testId="add" press=add
      button "Turn" testId="turn" press=turn
      button "Refuse" testId="refuse" press=refuse
"#;

const TESTS: &str = r#"test "adds"
  tap "add"
  tap "turn"
  expect state n == 1

test "refuses"
  tap "refuse"
  tap "add"

always "at most three"
  expect state n <= 3

always "the angle is small"
  expect state angle <= 5
"#;

/// `output` without what two runs of one search differ in: each time in
/// seconds, and the process id in the names of the files a run keeps.
fn stable(output: &str, pid: u32) -> String {
    let seconds = |word: &str| {
        let number = word.trim_end_matches([';', ',']).strip_suffix('s');
        number.is_some_and(|n| n.contains('.') && n.parse::<f64>().is_ok())
    };
    output
        .replace(&format!("/failures/{pid}-"), "/failures/<pid>-")
        .lines()
        .map(|line| {
            let words: Vec<&str> = line
                .split(' ')
                .map(|word| if seconds(word) { "<s>" } else { word })
                .collect();
            words.join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The runner's phases take `DIFFTEST_JOBS` threads; every walk's seed is
/// drawn before any walk runs and results are taken in script order.
#[test]
fn verify_prints_the_same_search_on_one_thread_and_on_four() {
    let dir = std::env::temp_dir().join(format!("difftest-verify-jobs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.contract"), APP).unwrap();
    std::fs::write(dir.join("app.test.contract"), TESTS).unwrap();
    let run = |jobs: &str| {
        let child = Command::new(env!("CARGO_BIN_EXE_difftest"))
            .arg("verify")
            .arg(dir.join("app.contract"))
            .args(["--runner-only", "--walks", "4", "--steps", "24"])
            .args(["--walk-seed", "2641"])
            .env("DIFFTEST_JOBS", jobs)
            // Its kept files go under the directory this test removes.
            .env("CARGO_TARGET_DIR", dir.join("target"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code(),
            stable(&String::from_utf8_lossy(&out.stdout), pid),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (one, four) = (run("1"), run("4"));
    let _ = std::fs::remove_dir_all(&dir);
    // The search ran: its walks, their stored variants, and findings.
    assert!(
        one.1.contains(" 14 search scripts; "),
        "{}\n{}",
        one.1,
        one.2
    );
    assert!(!one.1.contains("; 0 findings; "), "{}", one.1);
    assert_eq!(one, four);
}

/// Issue #3019: `verify` checks `expect text` on field values and row child
/// text using the same live-tree text rule as `bun exact.mjs test` when the
/// test supplies `answer source`.
#[test]
fn verify_expect_text_handles_field_values_and_row_children_with_answer_source() {
    let app = r#"shape Item
  id: string
  name: string

component App
  state draft = ""
  resource items = loadItems() as shape Item[] else empty()
  action edit(v: string)
    draft = v
  view
    column
      input value=draft input=edit testId="draft"
      for item in items key=item.id
        row testId=`row-${item.id}`
          text item.name
"#;
    let pass_tests = r#"test "field value and row child text"
  answer source loadItems with [{"id":"1","name":"Milk"}]
  type "draft" "oat"
  expect text "draft" == "oat"
  expect text "row-1" == "Milk"
"#;
    let dir = std::env::temp_dir().join(format!("difftest-verify-3019-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.contract"), app).unwrap();
    std::fs::write(dir.join("app.test.contract"), pass_tests).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_difftest"))
            .arg("verify")
            .arg(dir.join("app.contract"))
            .args(["--runner-only", "--walks", "0"])
            .env("CARGO_TARGET_DIR", dir.join("target"))
            .output()
            .unwrap()
    };
    let ok_out = run();
    let stdout = String::from_utf8_lossy(&ok_out.stdout);
    let stderr = String::from_utf8_lossy(&ok_out.stderr);
    assert!(
        ok_out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(!stdout.contains("FAIL "), "stdout:\n{stdout}");

    let fail_tests = r#"test "wrong row text fails"
  answer source loadItems with [{"id":"1","name":"Milk"}]
  expect text "row-1" == "Bread"
"#;
    std::fs::write(dir.join("app.test.contract"), fail_tests).unwrap();
    let bad_out = run();
    let bad_stdout = String::from_utf8_lossy(&bad_out.stdout);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!bad_out.status.success(), "expected FAIL:\n{bad_stdout}");
    assert!(
        bad_stdout.contains("FAIL ") && bad_stdout.contains("(got \"Milk\")"),
        "stdout:\n{bad_stdout}"
    );
}
