//! The command line of LLP 1101.003, run as a shell runs it: the binary,
//! its stdout a pipe, its exit status read. Print mode's SGR bytes go into
//! a terminal emulator, so what a person would see is what is checked.

#[cfg(unix)]
use std::io::Read;
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Child;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_exact-terminal");

/// The grace a watchdog gives a run before it forces the exit (D2).
#[cfg(unix)]
const GRACE: Duration = Duration::from_secs(2);

/// How long after its forced exit is due a child may still be running: the
/// time a loaded machine takes to wake the child's watchdog. Beside 600 busy
/// loops on 24 cores that was 0.2 s.
#[cfg(unix)]
const LATE: Duration = GRACE;

/// `--timeout`'s seconds for a case that a slow machine can keep from
/// arising: a test tries each in turn.
#[cfg(unix)]
const TIMEOUTS: [&str; 3] = ["1", "4", "16"];

/// How often a test without a timeout sets up a case that a slow machine
/// can keep from arising.
#[cfg(unix)]
const TRIES: usize = 3;

/// The cells in [`wide_row`]'s row, as `--columns` takes them: more bytes
/// than [`small_pipe`] holds.
#[cfg(unix)]
const WIDE: &str = "100000";

/// An entry `source` in a directory of its own.
fn entry(name: &str, source: &str) -> crate::Temp {
    crate::Temp::entry(
        format!("exact-command-line-{}-{name}", std::process::id()),
        source,
    )
}

fn todo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/todo/terminal.contract")
}

fn run(path: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .arg(path)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `--json`'s object, parsed.
fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}\n{}", text(&out.stdout), text(&out.stderr)))
}

/// A list of `n` rows in a column as tall as the window, as todo's is: in
/// print mode the column takes its content's height (D1). Each row is wide,
/// so a few thousand fill a pipe's buffer.
fn long_list(n: usize) -> String {
    format!(
        "component App\n  state rows = range({n})\n  view\n    column height=\"100%\"\n      scroll flex=1 min-height=0\n        for r in rows key=r\n          text `row ${{r}} ............................................................`\n"
    )
}

/// A state larger than a pipe's buffer, and one row to show.
fn large_state(n: usize) -> String {
    format!("component App\n  state rows = range({n})\n  view\n    text \"x\"\n")
}

/// One row of [`WIDE`] cells.
#[cfg(unix)]
fn wide_row() -> String {
    let cells: usize = WIDE.parse().unwrap();
    format!(
        "component App\n  view\n    text \"{}\"\n",
        ".".repeat(cells)
    )
}

/// What prints [`wide_row`] on one row, under `--timeout`'s `seconds`.
#[cfg(unix)]
fn wide(seconds: &str) -> [&str; 5] {
    ["--print", "--columns", WIDE, "--timeout", seconds]
}

/// `--timeout`'s `seconds` as a duration.
#[cfg(unix)]
fn duration(seconds: &str) -> Duration {
    Duration::from_secs(seconds.parse().unwrap())
}

/// A pipe that holds 64 KiB at most: its read end, and its write end for a
/// child's stdout.
#[cfg(unix)]
fn small_pipe() -> (std::io::PipeReader, std::io::PipeWriter) {
    let (read, write) = std::io::pipe().expect("a pipe");
    // Linux, and so Android, gives a pipe 16 pages (pipe(7)), which is
    // 256 KiB where a page is 16 KiB, so this asks for the least, one page.
    // macOS's largest pipe is 64 KiB.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::fd::AsRawFd;
        let size = unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETPIPE_SZ, 1) };
        assert_ne!(size, -1, "{}", std::io::Error::last_os_error());
        assert!(size <= 64 << 10, "a pipe of {size} bytes");
    }
    (read, write)
}

/// A child whose stdout is [`small_pipe`], read no further than its first
/// byte. It prints more than the pipe holds, so it has booted, has its
/// handlers in, and cannot finish while nobody reads.
#[cfg(unix)]
struct Blocked {
    child: Child,
    out: std::io::PipeReader,
    /// The byte read.
    first: u8,
    /// Just before the child was spawned.
    started: Instant,
    /// Just after its first byte was read.
    printed: Instant,
}

#[cfg(unix)]
impl Blocked {
    fn signal(&self, signal: i32) {
        assert_eq!(unsafe { libc::kill(self.child.id() as i32, signal) }, 0);
    }

    /// When an exit forced `after` the child's start is due, at the earliest
    /// and at the latest: the child started between `started` and `printed`.
    fn due(&self, after: Duration) -> (Instant, Instant) {
        (self.started + after, self.printed + after)
    }

    /// Kill and reap the child: the case it was for did not arise.
    fn end(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    /// Read the child's stdout to its end and wait for it: its status code
    /// and all it wrote.
    fn finish(mut self) -> (i32, String) {
        let mut out = vec![self.first];
        self.out.read_to_end(&mut out).unwrap();
        let status = self.child.wait().unwrap();
        (status.code().unwrap_or(-1), String::from_utf8(out).unwrap())
    }
}

/// `source` run with `args`, and the result of reading its first byte.
#[cfg(unix)]
fn start_blocked(name: &str, source: &str, args: &[&str]) -> (Blocked, std::io::Result<()>) {
    let path = entry(name, source);
    let (mut out, stdout) = small_pipe();
    let started = Instant::now();
    let child = Command::new(BIN)
        .arg(&*path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawns");
    let mut first = [0];
    let read = out.read_exact(&mut first);
    let printed = Instant::now();
    let blocked = Blocked {
        child,
        out,
        first: first[0],
        started,
        printed,
    };
    (blocked, read)
}

/// A child whose stdout ended before its first byte: its status code and
/// what it said. Any other `error` of the read fails the test.
#[cfg(unix)]
fn silent(mut blocked: Blocked, error: std::io::Error) -> (Option<i32>, String) {
    assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof, "{error}");
    let mut said = String::new();
    let stderr = blocked.child.stderr.as_mut().unwrap();
    stderr.read_to_string(&mut said).unwrap();
    (blocked.child.wait().unwrap().code(), said)
}

/// [`start_blocked`], its first byte read.
#[cfg(unix)]
fn blocked(name: &str, source: &str, args: &[&str]) -> Blocked {
    match start_blocked(name, source, args) {
        (blocked, Ok(())) => blocked,
        (blocked, Err(e)) => {
            let (code, said) = silent(blocked, e);
            panic!("the child printed nothing and exited {code:?}: {said}");
        }
    }
}

/// [`blocked`] under the `timeout` that `args` give, for a case that needs
/// the child in its write before that deadline. The deadline counts from the
/// child's start, so a child that boots slower than its timeout records the
/// timeout itself, or is forced out, before it writes: `None`, the child
/// gone, when its first byte came after the deadline, or none came and it
/// exited 124.
#[cfg(unix)]
fn blocked_before(name: &str, source: &str, args: &[&str], timeout: Duration) -> Option<Blocked> {
    let (blocked, first) = start_blocked(name, source, args);
    // The child started after `started`: this soon, its deadline was ahead.
    let early = blocked.printed < blocked.started + timeout;
    match first {
        Ok(()) if early => return Some(blocked),
        Ok(()) => blocked.end(),
        Err(e) => {
            let (code, said) = silent(blocked, e);
            let timed_out = !early && code == Some(124);
            assert!(
                timed_out,
                "the child printed nothing and exited {code:?}: {said}"
            );
        }
    }
    None
}

/// Wait for a child that prints one row or one object to exit while nobody
/// reads its stdout: its status code and when the exit was seen. The host
/// leaves a write for a signal or the timeout only between rows, so only a
/// forced exit ends this one, and a child that finished its write fails the
/// test. So does one still running [`LATE`] after `due`, the latest its exit
/// is due.
#[cfg(unix)]
fn forced(mut blocked: Blocked, due: Instant) -> (i32, Instant) {
    let status = loop {
        // The clock is read before the child is asked: one still running
        // was running at `now`.
        let now = Instant::now();
        if let Some(status) = blocked.child.try_wait().unwrap() {
            break status;
        }
        if now >= due + LATE {
            blocked.end();
            panic!("the child still ran {LATE:?} after its exit was due");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let seen = Instant::now();
    let mut left = Vec::new();
    blocked.out.read_to_end(&mut left).unwrap();
    // Every row and `--json`'s object end in `\n`.
    assert!(!left.ends_with(b"\n"), "the write finished");
    (status.code().unwrap_or(-1), seen)
}

#[test]
fn todo_prints_its_document_once_and_exits_zero() {
    let out = run(&todo(), &["--print"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let printed = text(&out.stdout);
    assert!(printed.contains("Read LLP 1101"), "{printed}");
    assert!(printed.contains("2 left"), "{printed}");
    assert!(
        !printed.contains('\x1b'),
        "a pipe takes plain text: {printed:?}"
    );
    // No trailing blanks, every row ends in `\n`.
    assert!(printed.ends_with('\n') && printed.lines().all(|l| l == l.trim_end()));
    // A pipe on stdout is print mode without a flag.
    let piped = run(&todo(), &[]);
    assert_eq!(text(&piped.stdout), printed);
}

/// `--color=always` writes SGR rows; read through a terminal emulator they
/// are the plain rows, with no cursor move or redraw among them (D1, D6).
#[test]
fn sgr_rows_through_an_emulator_show_what_plain_rows_say() {
    let plain = text(&run(&todo(), &["--print", "--columns", "60"]).stdout);
    let out = run(&todo(), &["--print", "--columns", "60", "--color=always"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let sgr = text(&out.stdout);
    assert!(sgr.contains("\x1b["), "{sgr:?}");
    for move_ in ["\x1b[?2026h", "\x1b[H", "\x1b[J", "A\x1b", "\x1b[6n"] {
        assert!(!sgr.contains(move_), "{move_:?} in {sgr:?}");
    }
    let rows = plain.lines().count();
    let mut emulator = vt100::Parser::new(rows as u16 + 1, 60, 0);
    // A terminal's line discipline turns each `\n` into CR LF.
    emulator.process(sgr.replace('\n', "\r\n").as_bytes());
    // A row's styled blank cells (a header's fill) are spaces on screen.
    let screen: Vec<String> = (emulator.screen().contents().lines())
        .map(|l| l.trim_end().to_string())
        .collect();
    let plain_rows: Vec<&str> = plain.lines().collect();
    assert_eq!(screen[..plain_rows.len()], plain_rows[..]);
    assert!(plain.lines().all(|l| l.chars().count() <= 60), "{plain}");
}

/// D1's offer: a percentage height against print mode's indefinite height
/// is `auto`, so a list longer than a screen prints whole.
#[test]
fn a_list_longer_than_a_screen_prints_whole() {
    let out = run(&entry("long", &long_list(40)), &["--print"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let printed = text(&out.stdout);
    assert!(
        printed.contains("row 0 ") && printed.contains("row 39 "),
        "{printed}"
    );
}

#[test]
fn json_is_the_settled_state_with_navigation_and_exit() {
    let out = run(&todo(), &["--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let state = json(&out);
    assert_eq!(state["navigation"]["url"], "/");
    assert_eq!(
        state["exit"],
        serde_json::json!({"status": 0, "reason": "settled", "head": null})
    );
    assert_eq!(state["derives"]["left"], 2);
}

/// An armed `after` holds the run (D2): what it sets is what prints.
#[test]
fn a_one_shot_task_holds_the_run_until_it_fires() {
    let source = "component App\n  state step = \"waiting\"\n  task finish when step == \"waiting\"\n    after(300, done)\n  action done\n    step = \"done\"\n  view\n    text step\n";
    let started = Instant::now();
    let out = run(&entry("after", source), &["--print"]);
    assert_eq!(text(&out.stdout), "done\n", "{}", text(&out.stderr));
    assert!(started.elapsed() >= Duration::from_millis(300));
}

/// A repeating timer holds nothing: a spinner cannot keep a command alive.
#[test]
fn a_repeating_timer_does_not_hold_the_run() {
    let source = "component App\n  state n = 0\n  task spin when true\n    every(50, step)\n  action step\n    n = n + 1\n  view\n    text \"ready\"\n";
    let out = run(&entry("every", source), &["--print", "--timeout", "5"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "ready\n");
}

/// The location: argv's words, refused before boot when nothing would
/// answer it (D3).
#[test]
fn the_location_is_checked_before_boot() {
    let source = "component App\n  view\n    text \"one\"\n";
    let path = entry("no-router", source);
    let miss = run(&path, &["/x"]);
    assert_eq!(miss.status.code(), Some(2));
    assert!(text(&miss.stderr).contains("/x"), "{}", text(&miss.stderr));
    let words = run(&path, &["some", "words"]);
    assert_eq!(words.status.code(), Some(2));
    // A query on `/` is allowed.
    let query = run(&path, &["/?q=1", "--x", "two"]);
    assert_eq!(query.status.code(), Some(0), "{}", text(&query.stderr));
    let usage = run(&path, &["--json", "/x"]);
    assert_eq!(usage.status.code(), Some(2));
    let exit = &json(&usage)["exit"];
    assert_eq!(exit["reason"], "usage");
    assert_eq!(exit["status"], 2);
    assert!(exit["message"].as_str().unwrap().contains("/x"));
    for args in [
        &["--json", "--drive", "print"][..],
        &["--print", "--size", "80x24"][..],
        &["--color=red"][..],
        &[".."][..],
        &["/a", "b"][..],
        &["-x"][..],
    ] {
        assert_eq!(run(&path, args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn routes_take_the_launch_location_and_a_miss_is_a_usage_error() {
    let source = "routes nav\n  home \"/\"\n  item \"/item/:id\"\ncomponent App\n  derive here = top(nav)\n  view\n    text `${here.name} ${searchParam(here, \"q\")}`\n";
    let path = entry("routes", source);
    let out = run(&path, &["item", "seven", "--q", "a b"]);
    assert_eq!(text(&out.stdout), "item a b\n", "{}", text(&out.stderr));
    let out = run(&path, &["/item/7?q=one", "--q", "two"]);
    assert_eq!(
        text(&out.stdout),
        "item one\n",
        "the location's own value wins"
    );
    let out = run(&path, &["--json", "--", "/tmp/milk"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "one segment, which no route takes"
    );
    assert_eq!(run(&path, &["/nowhere"]).status.code(), Some(2));
    let help = run(&path, &["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(
        text(&help.stdout).contains("/item/:id"),
        "{}",
        text(&help.stdout)
    );
}

#[test]
fn a_declared_not_found_route_boots_and_its_head_status_exits_one() {
    let source = "routes nav\n  home \"/\"\n  notfound\ncomponent App\n  derive here = top(nav)\n  view\n    column\n      if here.name == \"notfound\"\n        head status=404\n        text \"missing\"\n      else\n        text \"home\"\n";
    let path = entry("not-found", source);
    let out = run(&path, &["/nowhere"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "missing\n");
    assert!(
        text(&out.stderr).contains("status 404 at /nowhere"),
        "{}",
        text(&out.stderr)
    );
    let state = json(&run(&path, &["--json", "/nowhere"]));
    assert_eq!(
        state["exit"],
        serde_json::json!({"status": 1, "reason": "settled", "head": 404})
    );
}

/// `close()` under `head status=503`: closed, and the head still decides.
#[test]
fn close_under_a_failed_head_exits_one() {
    let source = "component App\n  state n = 0\n  task leave when n == 0\n    after(1, quit)\n  action quit\n    close()\n  view\n    column\n      head status=503\n      text \"failed\"\n";
    let state = json(&run(&entry("close", source), &["--json"]));
    assert_eq!(
        state["exit"],
        serde_json::json!({"status": 1, "reason": "closed", "head": 503})
    );
}

/// A runner refusal ends the fixpoint (D2) and exits 1 (D8).
#[test]
fn a_runner_error_ends_the_run() {
    let source = "component App\n  state n = 0\n  task boom when n == 0\n    after(1, explode)\n  action explode\n    n = range(0 / 0).length\n  view\n    text `n ${n}`\n";
    let out = run(&entry("error", source), &["--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    let exit = &json(&out)["exit"];
    assert_eq!(exit["reason"], "error");
    assert!(exit["message"].is_string());
}

/// Only a terminal plan runs here, and a broken one is a failure, never a
/// panic (D8, D9).
#[test]
fn a_gui_plan_or_an_unreadable_one_is_refused_with_one() {
    let dir = entry("plans", "component App\n  view\n    text \"x\"\n");
    let gui = dir.with_file_name("gui.plan");
    let plan = contract::compile("component App\n  view\n    text \"x\"\n").unwrap();
    std::fs::write(&gui, plan.encode()).unwrap();
    let out = run(&gui, &["--print"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("WrongSurface"),
        "{}",
        text(&out.stderr)
    );
    let terminal = dir.with_file_name("terminal.plan");
    let plan = contract::compile_terminal("component App\n  view\n    text \"x\"\n").unwrap();
    std::fs::write(&terminal, plan.encode()).unwrap();
    assert_eq!(text(&run(&terminal, &["--print"]).stdout), "x\n");
    let bad = dir.with_file_name("bad.plan");
    std::fs::write(&bad, "hi").unwrap();
    for path in [bad, dir.with_file_name("missing.plan")] {
        let out = run(&path, &["--print"]);
        assert_eq!(out.status.code(), Some(1), "{path:?}");
        assert!(
            !text(&out.stderr).contains("panicked"),
            "{}",
            text(&out.stderr)
        );
    }
}

/// A closed stdout ends the run quietly with 141 (D8): in print mode, and
/// under `--drive`.
#[cfg(unix)]
#[test]
fn a_closed_pipe_exits_141_without_a_panic() {
    let (rows, state) = (long_list(3000), large_state(30000));
    for (source, args) in [
        (&rows, &["--print"][..]),
        (&state, &["--json"][..]),
        (&rows, &["--drive", "layout", "runner-tree"][..]),
    ] {
        let Blocked { mut child, out, .. } = blocked("epipe", source, args);
        drop(out);
        let mut err = String::new();
        let stderr = child.stderr.as_mut().unwrap();
        stderr.read_to_string(&mut err).unwrap();
        let status = child.wait().unwrap();
        assert_eq!(status.code(), Some(141), "{args:?}: {err}");
        assert!(!err.contains("panicked"), "{err}");
    }
}

/// A run that never settles is stopped by `--timeout`: 124 (D2, D8).
#[test]
fn a_timeout_exits_124() {
    let source = "component App\n  view\n    text \"working\" aria-busy=true\n";
    let path = entry("busy", source);
    let started = Instant::now();
    let out = run(&path, &["--json", "--timeout", "0.3"]);
    assert_eq!(out.status.code(), Some(124));
    assert_eq!(json(&out)["exit"]["reason"], "timeout");
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// `beforeunload` fires at shutdown; its work holds the exit up to a second
/// while a node is busy (D2's steps 1–3).
#[test]
fn a_timeout_runs_beforeunload_and_waits_a_second_for_busy_nodes() {
    let source = "component App\n  state stopped = false\n  action stop\n    stopped = true\n  view\n    column beforeunload=stop\n      text (stopped ? \"stopped\" : \"working\") aria-busy=true\n";
    let started = Instant::now();
    let out = run(&entry("unload", source), &["--timeout", "0.2"]);
    assert_eq!(out.status.code(), Some(124));
    assert_eq!(text(&out.stdout), "stopped\n");
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(1150) && took < Duration::from_secs(3),
        "{took:?}"
    );
}

/// A timeout while a write is blocked: the watchdog records it and forces
/// 124 at the deadline plus the grace.
#[cfg(unix)]
#[test]
fn a_timeout_during_a_blocked_write_is_forced_at_the_grace() {
    for seconds in TIMEOUTS {
        let timeout = duration(seconds);
        let args = wide(seconds);
        let Some(child) = blocked_before("blocked-timeout", &wide_row(), &args, timeout) else {
            continue;
        };
        let (earliest, latest) = child.due(timeout + GRACE);
        let (code, seen) = forced(child, latest);
        assert_eq!(code, 124);
        assert!(seen >= earliest, "{:?} early", earliest - seen);
        return;
    }
    panic!("the child printed after its deadline under every timeout");
}

/// SIGTERM with stdout blocked and no deadline: forced at receipt plus the
/// grace.
#[cfg(unix)]
#[test]
fn a_signal_during_a_blocked_write_is_forced_at_the_grace() {
    let child = blocked("blocked-signal", &wide_row(), &wide("0"));
    let sent = Instant::now();
    child.signal(libc::SIGTERM);
    let (code, seen) = forced(child, Instant::now() + GRACE);
    assert_eq!(code, 143);
    assert!(seen >= sent + GRACE, "{:?} early", sent + GRACE - seen);
}

/// A timeout, then SIGTERM, during a blocked write: the timeout's watchdog
/// forces the exit at the deadline plus the grace, and the signal ranks
/// first, 143. The signal has to arrive in that grace, and the test knows
/// the child's start, which the deadline counts from, only to within the
/// time a process takes to start. So it aims at the middle of the grace of a
/// child that started at once, and the exit says whether the case arose.
#[cfg(unix)]
#[test]
fn a_signal_after_the_deadline_of_a_blocked_write_ranks_first() {
    for seconds in TIMEOUTS {
        let timeout = duration(seconds);
        // `--json`'s object is the blocked write that takes the least boot.
        let args = ["--json", "--timeout", seconds];
        let Some(child) = blocked_before("blocked-both", &large_state(30000), &args, timeout)
        else {
            continue;
        };
        let (earliest, latest) = child.due(timeout + GRACE);
        let aim = earliest - GRACE / 2;
        std::thread::sleep(aim.saturating_duration_since(Instant::now()));
        let sent = Instant::now();
        child.signal(libc::SIGTERM);
        let (code, seen) = forced(child, latest);
        assert!(seen >= earliest, "{:?} early", earliest - seen);
        // The signal's own watchdog forces the exit the grace after the
        // signal. Only 143 seen sooner is the work of the timeout's, and so
        // shows that the signal came after the deadline. 124 says the child
        // had not taken the signal when its exit was forced, and a later 143
        // may be the signal's watchdog's: neither shows the case.
        match code {
            143 if seen < sent + GRACE => return,
            124 | 143 => continue,
            _ => panic!("status {code}"),
        }
    }
    panic!("under no timeout did a signal in the grace rank first");
}

/// SIGTERM between rows of a long list: 143, and the list cut short.
#[cfg(unix)]
#[test]
fn a_signal_between_rows_cuts_the_list_short() {
    let args = ["--print", "--timeout", "0"];
    let child = blocked("rows-signal", &long_list(6000), &args);
    child.signal(libc::SIGTERM);
    let (code, out) = child.finish();
    assert_eq!(code, 143);
    assert!(!out.contains("row 5999 "), "the list ran to its end");
}

/// A second SIGINT forces the exit at once, with the first's status; so does
/// SIGTERM after SIGINT.
#[cfg(unix)]
#[test]
fn a_second_signal_exits_at_once_with_the_first_status() {
    for second in [libc::SIGINT, libc::SIGTERM] {
        let at_once = (0..TRIES).any(|_| {
            let child = blocked(&format!("twice-{second}"), &wide_row(), &wide("0"));
            let sent = Instant::now();
            child.signal(libc::SIGINT);
            // A SIGINT sent while the first is pending is merged into it.
            std::thread::sleep(Duration::from_millis(100));
            child.signal(second);
            let (code, seen) = forced(child, Instant::now() + GRACE);
            assert_eq!(code, 130);
            // The grace after the first signal, its watchdog forces the
            // exit: one seen that late shows nothing, and the case is set up
            // again.
            seen < sent + GRACE
        });
        assert!(at_once, "signal {second} after SIGINT");
    }
}

/// A signal during a JSON write that then finishes: the object is whole and
/// says what was captured (0), the process says what cut it (143) (D2, D7).
#[cfg(unix)]
#[test]
fn a_signal_during_a_json_write_that_finishes() {
    let args = ["--json", "--timeout", "0"];
    let child = blocked("json-signal", &large_state(30000), &args);
    child.signal(libc::SIGTERM);
    let (code, out) = child.finish();
    assert_eq!(code, 143);
    let state: serde_json::Value = serde_json::from_str(&out).expect("a whole object");
    assert_eq!(state["exit"]["status"], 0);
}

/// Help names the host's flags and the entry's routes, and exits 0.
#[test]
fn help_names_the_flags() {
    let out = run(&todo(), &["--help"]);
    assert_eq!(out.status.code(), Some(0));
    let help = text(&out.stdout);
    for flag in [
        "--print",
        "--json",
        "--columns",
        "--timeout",
        "--drive",
        "Locations:",
    ] {
        assert!(help.contains(flag), "{flag}: {help}");
    }
    let mut child = Command::new(BIN)
        .arg(todo())
        .arg("-h")
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"").unwrap();
    assert!(child.wait().unwrap().success());
}
