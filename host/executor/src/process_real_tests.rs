//! Real children (LLP 1133.007 D9): `/bin/sh` started in a group of its
//! own, its stdin and output, a grandchild that the release and the quit
//! end with it, a leader that exits first, the record a crash leaves and the
//! next launch's reaping, `execFile`'s limits, and a program's grant checked
//! once its links are followed.
use super::super::super::Core;
use exact_runner::{Outcome, ProcessOp, Request, RequestOut, SocketOp, SocketOrigin, SocketSend};
use ibex2::process as os;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// A wall-clock wait's limit, which only stops a hanging test (docs/testing.md,
/// "Waiting"). A child a test waits to see ended sleeps longer than this, so
/// one that is never ended fails the wait.
const BOUND: Duration = Duration::from_secs(30);

/// A directory under the system's temporary one, removed when dropped.
struct Dir(std::path::PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}
impl std::ops::Deref for Dir {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A core whose app directories are under a fresh directory, which goes
/// once the core has.
fn core(grants: &str) -> (Dir, Core, Receiver<()>) {
    let dir = Dir::new("exact-real");
    let (core, woke) = core_in(grants, &dir);
    (dir, core, woke)
}

/// A core whose app directories are under `dir`: a relaunch names the same.
fn core_in(grants: &str, dir: &std::path::Path) -> (Core, Receiver<()>) {
    let (wake, woke) = channel();
    let core = Core::start(
        None,
        grants,
        Box::new(move || {
            let _ = wake.send(());
        }),
    );
    core.allow_processes();
    let roots = ["data", "cache", "tmp"].map(|d| dir.join(d));
    for root in &roots {
        std::fs::create_dir_all(root).unwrap();
    }
    core.set_app_roots(roots);
    (core, woke)
}

fn request(ticket: u64, body: serde_json::Value, stream: bool) -> RequestOut {
    // The app's own child process (`process.rs` refuses another origin's start).
    let mut request = Request::process(body.to_string().into_bytes(), stream, 1 << 20);
    request.reach.origin = exact_runner::CallOrigin::App;
    RequestOut {
        completion: None,
        class: exact_runner::RequestClass::Ordered,
        ticket,
        target: "server".into(),
        request,
        forced: false,
    }
}

/// Outcomes, on the wall, until `until` says they are enough.
fn collect(core: &Core, woke: &Receiver<()>, until: impl Fn(&[Outcome]) -> bool) -> Vec<Outcome> {
    let deadline = Instant::now() + BOUND;
    let mut out = Vec::new();
    while !until(&out) {
        core.begin_pump();
        match core.drain().pop() {
            Some(done) => out.push(done.1),
            None => {
                let left = deadline.saturating_duration_since(Instant::now());
                assert!(!left.is_zero(), "outcomes so far: {out:?}");
                let _ = woke.recv_timeout(left.min(Duration::from_millis(50)));
            }
        }
    }
    out
}

fn event(o: &Outcome) -> String {
    match o {
        Outcome::Message(m) if m.event == "stdout" || m.event == "stderr" => {
            format!("{} {}", m.event, m.data)
        }
        Outcome::Message(m) => {
            let d: serde_json::Value = serde_json::from_str(&m.data).unwrap_or_default();
            match m.event.as_str() {
                "exit" => format!("exit {} {}", d["code"], d["signal"]),
                "close" => format!("close {} {}", d["code"], d["drained"]),
                other => other.to_string(),
            }
        }
        Outcome::Closed { reason, .. } => {
            let d: serde_json::Value = serde_json::from_str(reason).unwrap();
            format!("end {} {} {}", d["code"], d["signal"], d["drained"])
        }
        Outcome::Failed { kind, message } => format!("failed {kind:?} {message}"),
        other => format!("{other:?}"),
    }
}

fn ended(outcomes: &[Outcome]) -> bool {
    outcomes.iter().any(|o| !matches!(o, Outcome::Message(_)))
}

fn spawned_pid(outcomes: &[Outcome]) -> i32 {
    let Outcome::Message(m) = &outcomes[0] else {
        panic!("{outcomes:?}")
    };
    assert_eq!(m.event, "spawn");
    let d: serde_json::Value = serde_json::from_str(&m.data).unwrap();
    assert_eq!(d["ran"], "real");
    d["pid"].as_i64().unwrap() as i32
}

fn write(core: &Core, op: ProcessOp) {
    let batch = SocketSend {
        origin: SocketOrigin::Mutation("send".into()),
        ops: vec![(1, "server".into(), SocketOp::Process { incarnation: 1, op })],
    };
    core.socket(&batch).into_result().unwrap();
}

fn sh(script: &str) -> serde_json::Value {
    serde_json::json!({ "kind": "spawn", "program": "/bin/sh", "args": ["-c", script], "encoding": "utf8", "forceKillAfter": 500, "drainTimeout": 300 })
}

#[test]
fn a_real_child_reads_its_stdin_and_streams_its_output_in_order() {
    let (_dir, core, woke) = core("process.spawn /bin/sh");
    core.run(
        request(
            1,
            sh("read line; echo \"got $line\"; echo oops >&2; exit 3"),
            true,
        ),
        None,
    )
    .unwrap();
    let first = collect(&core, &woke, |o| !o.is_empty());
    assert!(spawned_pid(&first) > 1);
    write(
        &core,
        ProcessOp::Write {
            data: b"ping\n".to_vec(),
            drain: false,
        },
    );
    write(&core, ProcessOp::End);
    let rest = collect(&core, &woke, ended);
    let seen: Vec<String> = rest.iter().map(event).collect();
    assert!(seen.contains(&"stdout got ping\n".to_string()), "{seen:?}");
    assert!(seen.contains(&"stderr oops\n".to_string()), "{seen:?}");
    assert!(seen.contains(&"exit 3 null".to_string()), "{seen:?}");
    assert_eq!(seen.last().unwrap(), "end 3 null true");
    until_reaped(spawned_pid(&first));
}

#[test]
fn release_ends_the_group_a_grandchild_included() {
    let (_dir, core, woke) = core("process.spawn /bin/sh");
    core.run(request(1, sh("sleep 120 & echo $!; wait"), true), None)
        .unwrap();
    let out = collect(&core, &woke, |o| o.len() >= 2);
    let leader = spawned_pid(&out);
    let grandchild: i32 = event(&out[1])
        .trim_start_matches("stdout ")
        .trim()
        .parse()
        .unwrap();
    assert!(os::group_members(leader).contains(&grandchild));
    core.forget(|_| false);
    until_gone(leader, "the group outlived its release");
}

#[test]
fn a_leader_that_exits_first_leaves_no_group_behind() {
    let (_dir, core, woke) = core("process.spawn /bin/sh");
    // The grandchild keeps the pipe after its leader exits: the drain runs
    // out, the incarnation closes undrained, and the group is ended.
    core.run(request(1, sh("sleep 120 & echo $!; exit 0"), true), None)
        .unwrap();
    let out = collect(&core, &woke, ended);
    let leader = spawned_pid(&out);
    let seen: Vec<String> = out.iter().map(event).collect();
    assert!(seen.contains(&"exit 0 null".to_string()), "{seen:?}");
    assert_eq!(seen.last().unwrap(), "end 0 null false", "{seen:?}");
    assert!(
        !os::group_alive(leader),
        "its grandchild was ended with the group"
    );
}

#[test]
fn release_retains_an_exited_leader_through_the_groups_escalation() {
    retain_leader_after_exit("release");
}

#[test]
fn kill_after_exit_reaches_descendants_without_releasing_the_leaders_identity() {
    retain_leader_after_exit("kill");
}

#[test]
fn quit_retains_an_exited_leader_through_the_groups_escalation() {
    retain_leader_after_exit("quit");
}

fn retain_leader_after_exit(retirement: &str) {
    let (_dir, core, woke) = core("process.spawn /bin/sh");
    // The inherited disposition survives exec, so release must escalate
    // after the leader exits. Its pipe keeps the incarnation open for kill.
    let mut body = sh("trap '' TERM; sleep 120 & echo $!; exit 7");
    body["forceKillAfter"] = 50.into();
    body["drainTimeout"] = 60_000.into();
    core.run(request(1, body, true), None).unwrap();
    let out = collect(&core, &woke, |o| {
        o.iter().any(|o| event(o) == "exit 7 null")
    });
    let leader = spawned_pid(&out);
    let retained = os::observe_exit(leader).is_ok();
    let unrelated = raw_sh("read line; exit 9", os::Stdio::Pipe);
    let shared = core.shared.clone();
    assert!(os::group_alive(leader), "its descendant still runs");
    match retirement {
        "kill" => {
            write(&core, ProcessOp::Kill("SIGKILL".into()));
            let rest = collect(&core, &woke, ended);
            assert_eq!(event(rest.last().unwrap()), "end 7 null true");
        }
        "release" => core.forget(|_| false),
        "quit" => drop(core),
        _ => unreachable!(),
    }
    until_gone(leader, "the descendant outlived the group signal");
    until_reaped(leader);
    let untouched = os::group_alive(unrelated.pid);
    drop(unrelated.stdin);
    let unrelated_exit = os::wait(unrelated.pid).unwrap();
    assert!(retained, "the exit event released the leader's identity");
    assert!(untouched, "another group was signalled");
    assert_eq!(unrelated_exit, os::Exit::Code(9));
    assert!(!shared
        .processes
        .groups
        .lock()
        .unwrap()
        .contains_key(&leader));
}

fn until_reaped(pid: i32) {
    let deadline = Instant::now() + BOUND;
    while matches!(os::try_observe_exit(pid), Ok(Some(_))) {
        assert!(Instant::now() < deadline, "leader {pid} was never reaped");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_reaping_wait_does_not_block_on_a_live_reused_pid() {
    let child = raw_sh("read line", os::Stdio::Pipe);
    let (tx, rx) = channel();
    let waiter = std::thread::spawn(move || {
        until_reaped(child.pid);
        tx.send(()).unwrap();
    });
    let returned = rx.recv_timeout(BOUND).is_ok();
    drop(child.stdin);
    os::wait(child.pid).unwrap();
    waiter.join().unwrap();
    assert!(returned, "a live reused pid blocked the reaping wait");
}

fn raw_sh(script: &str, stdin: os::Stdio) -> os::Child {
    os::spawn(os::Command {
        arg0: None,
        program: std::path::Path::new("/bin/sh"),
        args: &["-c".into(), script.into()],
        env: &[],
        cwd: std::path::Path::new("/"),
        stdin,
        stdout: os::Stdio::Null,
        stderr: os::Stdio::Null,
        session: false,
    })
    .unwrap()
}

#[test]
fn the_last_group_owner_reaps_after_all_signallers_retire() {
    let child = raw_sh("exit 7", os::Stdio::Null);
    let group = super::super::groups::Group::new(child.pid, "SIGTERM", 5000.0);
    assert_eq!(os::observe_exit(child.pid).unwrap(), os::Exit::Code(7));
    let quit = group.clone();
    drop(group);
    assert_eq!(os::observe_exit(child.pid).unwrap(), os::Exit::Code(7));
    super::super::groups::end(&quit);
    assert_eq!(os::observe_exit(child.pid).unwrap(), os::Exit::Code(7));
    drop(quit);
    assert!(os::observe_exit(child.pid).is_err());
    assert!(!os::group_alive(child.pid));
}

#[test]
fn a_group_gone_after_its_signal_ends_the_stream() {
    group_gone_ends_stream(false);
}

#[test]
#[ignore = "async lane: measures stream completion before the ten-second signal grace"]
fn a_group_gone_after_its_signal_ends_the_stream_before_the_grace() {
    group_gone_ends_stream(true);
}

fn group_gone_ends_stream(check_latency: bool) {
    let (_dir, core, woke) = core("process.spawn /bin/sh");
    // The leader exits and its member holds no pipe, so the signal that
    // ends the group is the last thing the supervisor sees of it.
    let mut body = sh("sleep 60 >/dev/null 2>&1 & exit 0");
    body["forceKillAfter"] = 10_000.into();
    let start = Instant::now();
    core.run(request(1, body, true), None).unwrap();
    let out = collect(&core, &woke, ended);
    let took = start.elapsed();
    let leader = spawned_pid(&out);
    assert!(!os::group_alive(leader), "the group outlived the stream");
    until_reaped(leader);
    if check_latency {
        assert!(
            took < Duration::from_secs(5),
            "the stream waited out the grace: {took:?}"
        );
    }
}

/// Rewrite every entry of the record at `path` with `change`.
fn edit_record(path: &std::path::Path, change: impl Fn(&mut serde_json::Value)) {
    let mut entries: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    entries.iter_mut().for_each(change);
    std::fs::write(path, serde_json::Value::Array(entries).to_string()).unwrap();
}

/// A pid that no process has now: a child already reaped.
fn dead_pid() -> i64 {
    let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    i64::from(pid)
}

fn until_gone(pgid: i32, what: &str) {
    let deadline = Instant::now() + BOUND;
    while os::group_alive(pgid) {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_crash_leaves_a_record_that_the_next_launch_reaps() {
    let (dir, core, woke) = core("process.spawn /bin/sh");
    core.run(request(1, sh("sleep 120 & wait"), true), None)
        .unwrap();
    let out = collect(&core, &woke, |o| !o.is_empty());
    let leader = spawned_pid(&out);
    let record = dir.join("cache/exact-children.json");
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains(&format!("\"pgid\":{leader}")), "{text}");
    // Another executor of the app in this live process (a plan swap, a
    // second window) keeps the first one's child.
    let (other, _woke) = core_in("process.spawn /bin/sh", &dir);
    super::super::groups::reap(&other.shared);
    assert!(
        os::group_alive(leader),
        "a live recorder's group is its own"
    );
    // A crash: the recorder is gone, the group left running.
    std::mem::forget(core);
    let dead = dead_pid();
    edit_record(&record, |e| e["recorder"] = dead.into());
    super::super::groups::reap(&other.shared);
    until_gone(leader, "the next launch left the group");
    assert_eq!(std::fs::read_to_string(&record).unwrap(), "[]");
    drop(other);
}

#[test]
fn a_stale_record_ends_no_group_that_is_not_the_apps() {
    let (dir, core, _woke) = core("process.spawn /bin/sh");
    // Groups this test starts, alive and nobody's child of the app: one
    // whose leader lives, one whose leader has exited and left a member.
    let start = |script: &str| {
        let args = vec!["-c".to_string(), script.to_string()];
        let child = os::spawn(os::Command {
            arg0: None,
            program: std::path::Path::new("/bin/sh"),
            args: &args,
            env: &[],
            cwd: std::path::Path::new("/"),
            stdin: os::Stdio::Null,
            stdout: os::Stdio::Null,
            stderr: os::Stdio::Null,
            session: false,
        })
        .unwrap();
        child.pid
    };
    let led = start("sleep 30 & wait");
    let orphaned = start("sleep 30 & exit 0");
    let _ = os::wait(orphaned);
    std::thread::sleep(Duration::from_millis(50));
    assert!(os::group_alive(orphaned), "the member outlives its leader");
    let record = dir.join("cache/exact-children.json");
    let dead = dead_pid();
    let reap = |pgid: i32, start: Option<u64>, session: i64| {
        let entry = serde_json::json!({ "pgid": pgid, "start": start, "boot": os::boot_id(),
            "session": session, "recorder": dead, "recorderStart": 1 });
        std::fs::write(&record, serde_json::json!([entry]).to_string()).unwrap();
        super::super::groups::reap(&core.shared);
        assert_eq!(std::fs::read_to_string(&record).unwrap(), "[]");
    };
    let session = i64::from(os::session_of(led).unwrap());
    // A live leader that started at another time: a reused id.
    reap(led, Some(1), session);
    assert!(
        os::group_alive(led),
        "a reused group id's group is left alone"
    );
    // The leader gone: a session the recorder did not lead tells nothing,
    // nor does launchd's session 1, where GUI apps run.
    reap(orphaned, Some(0), session);
    assert!(
        os::group_alive(orphaned),
        "a shared session's group is left alone"
    );
    reap(orphaned, Some(0), 1);
    assert!(os::group_alive(orphaned), "session 1's group is left alone");
    for pgid in [led, orphaned] {
        os::signal_group(pgid, os::SIGKILL).unwrap();
    }
    let _ = os::wait(led);
}

#[test]
fn a_quit_ends_every_group() {
    quit_ends_every_group("a_quit_ends_every_group", false);
}

#[test]
#[ignore = "async lane: measures the five-second quit grace on the wall clock"]
fn a_quit_keeps_its_five_second_grace() {
    quit_ends_every_group("a_quit_keeps_its_five_second_grace", true);
}

/// The escalation waits on the caller when its thread cannot start.
#[test]
fn a_quit_without_its_escalation_thread_ends_every_group() {
    quit_ends_every_group(
        "a_quit_without_its_escalation_thread_ends_every_group",
        false,
    );
}

fn quit_ends_every_group(test: &str, check_latency: bool) {
    use std::io::{BufRead, Read, Write};
    use std::process::{Command, Stdio};

    const CHILD: &str = "EXACT_PROCESS_QUIT_TEST";
    if std::env::var_os(CHILD).is_none() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "--include-ignored", "--nocapture"])
            .arg(format!("process::real::tests::{test}"))
            .env(CHILD, "1");
        if test.contains("without_its_escalation_thread") {
            command.env("EXACT_TEST_FAIL_QUIT_THREAD", "1");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut output = String::new();
        let groups: Vec<i32> = loop {
            let mut line = String::new();
            assert_ne!(stdout.read_line(&mut line).unwrap(), 0, "{output}");
            output.push_str(&line);
            if let Some((_, pids)) = line.split_once("quit-ready ") {
                break serde_json::from_str(pids).unwrap();
            }
        };
        // The ordinary case waits for exit. Only the latency qualification
        // measures the grace, including every atexit callback.
        let started = Instant::now();
        child.stdin.take().unwrap().write_all(b"quit\n").unwrap();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if started.elapsed() >= BOUND {
                child.kill().unwrap();
                child.wait().unwrap();
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let took = started.elapsed();
        stdout.read_to_string(&mut output).unwrap();
        while groups.iter().any(|g| os::group_alive(*g)) && started.elapsed() < BOUND {
            std::thread::sleep(Duration::from_millis(50));
        }
        let alive: Vec<_> = groups.into_iter().filter(|g| os::group_alive(*g)).collect();
        for pgid in &alive {
            os::signal_group(*pgid, os::SIGKILL).unwrap();
        }
        assert!(status.is_some_and(|s| s.success()), "{status:?}: {output}");
        assert!(alive.is_empty(), "groups outlived exit: {alive:?}");
        if check_latency {
            assert!(
                (Duration::from_secs(5)..Duration::from_secs(7)).contains(&took),
                "quit through process exit took {took:?}: {output}"
            );
        }
        return;
    }

    let (dir, core, woke) = core("process.spawn /bin/sh\nfs.read /");
    // A grace past the quit's 5 s: the quit's limit is what ends it.
    // Descendants also ignore SIGTERM; Linux's parent-death signal cannot
    // hide a missed escalation by killing only their leaders at exit.
    let mut body = sh("trap '' TERM; sleep 120 & echo ready; wait");
    body["forceKillAfter"] = 60_000.into();
    let mut groups = Vec::new();
    for ticket in 1..=3 {
        core.run(request(ticket, body.clone(), true), None).unwrap();
        // A spawn event precedes the shell installing its signal disposition.
        let out = collect(&core, &woke, |o| {
            o.iter().any(|o| event(o) == "stdout ready\n")
        });
        groups.push(spawned_pid(&out));
    }
    println!("quit-ready {}", serde_json::to_string(&groups).unwrap());
    std::io::stdout().flush().unwrap();
    let mut go = String::new();
    std::io::stdin().read_line(&mut go).unwrap();
    assert_eq!(go, "quit\n");
    drop(core);
    if check_latency {
        // Escalation runs off the caller's thread. Only the latency case
        // requires observing the groups before their grace ends.
        assert!(groups.iter().all(|g| os::group_alive(*g)));
    }
    // `exit` runs no destructors.
    drop(dir);
    std::process::exit(0);
}

/// An `execFile` reply's output, which crosses as base64, as text.
fn text(v: &serde_json::Value) -> String {
    let bytes = exact_runner::agent::unbase64(v.as_str().unwrap()).unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn exec_file_ends_what_its_child_left_running() {
    let (_dir, core, woke) = core("process.spawn /bin/sh");
    let body = serde_json::json!({ "kind": "execFile", "program": "/bin/sh",
        "args": ["-c", "sleep 30 >/dev/null 2>&1 & echo $$ $!"], "encoding": "utf8" });
    core.run(request(1, body, false), None).unwrap();
    let out = collect(&core, &woke, |o| !o.is_empty());
    let Outcome::Response(r) = &out[0] else {
        panic!("{out:?}")
    };
    let reply: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    let output = text(&reply["stdout"]);
    let mut pids = output.split_whitespace().map(|p| p.parse::<i32>().unwrap());
    let leader = pids.next().unwrap();
    let grandchild = pids.next().unwrap();
    until_reaped(leader);
    assert!(
        !os::group_members(leader).contains(&grandchild),
        "its group ended before the answer"
    );
}

#[test]
fn exec_file_keeps_its_limits() {
    let (_dir, core, woke) = core("process.spawn /bin/sh\nprocess.spawn path:sh");
    let body = |r: &Outcome| match r {
        Outcome::Response(r) => serde_json::from_slice::<serde_json::Value>(&r.body).unwrap(),
        other => panic!("{other:?}"),
    };
    let exec = |ticket, script: &str, more: serde_json::Value| {
        let mut j = serde_json::json!({ "kind": "execFile", "program": "/bin/sh", "args": ["-c", script], "encoding": "utf8" });
        j.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        request(ticket, j, false)
    };
    core.run(
        exec(
            1,
            "cat; echo err >&2; exit 2",
            serde_json::json!({ "input": exact_runner::agent::base64(b"in\n") }),
        ),
        None,
    )
    .unwrap();
    let r = body(&collect(&core, &woke, |o| !o.is_empty())[0]);
    assert_eq!(
        (text(&r["stdout"]), text(&r["stderr"]), r["code"].as_i64()),
        ("in\n".into(), "err\n".into(), Some(2))
    );
    core.run(
        exec(2, "sleep 5", serde_json::json!({ "timeout": 200 })),
        None,
    )
    .unwrap();
    let r = body(&collect(&core, &woke, |o| !o.is_empty())[0]);
    assert_eq!(
        (r["timedOut"].as_bool(), r["signal"].as_str()),
        (Some(true), Some("SIGTERM"))
    );
    core.run(
        exec(
            3,
            "yes | head -c 100000",
            serde_json::json!({ "maxBuffer": 1000 }),
        ),
        None,
    )
    .unwrap();
    let r = body(&collect(&core, &woke, |o| !o.is_empty())[0]);
    assert_eq!(r["overflow"].as_str(), Some("stdout"));
    // Past `maxBuffer` the output ends, as Node's does: a child that ignores
    // the signal finds its pipes closed rather than read into the host's memory.
    let mark = std::env::temp_dir().join(format!("exact-overflow-{}", std::process::id()));
    let script = format!(
        "trap '' TERM PIPE; head -c 2000 /dev/zero; sleep 0.5; printf x || echo closed > {}",
        mark.display()
    );
    core.run(
        exec(4, &script, serde_json::json!({ "maxBuffer": 1000 })),
        None,
    )
    .unwrap();
    let r = body(&collect(&core, &woke, |o| !o.is_empty())[0]);
    assert_eq!(r["overflow"].as_str(), Some("stdout"));
    assert_eq!(text(&r["stdout"]).len(), 1000);
    let seen = std::fs::read_to_string(&mark).unwrap_or_default();
    let _ = std::fs::remove_file(&mark);
    // (The shell's failed `printf` may flush its `x` into the redirect.)
    assert!(
        seen.ends_with("closed\n"),
        "the child's stdout stayed open past maxBuffer: {seen:?}"
    );
}

#[test]
fn a_program_the_app_wrote_does_not_run_by_its_name() {
    let (dir, core, woke) = core("process.spawn path:sh");
    // The app writes its own `sh` under `app:/data/bin` and puts that
    // directory first on its child's `PATH`: `path:sh` is still the login
    // shell's `PATH`'s (D7), so `exit 7` runs, not the app's `exit 42`.
    let bin = dir.join("data/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("sh"), "#!/bin/sh\nexit 42\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(bin.join("sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let call = serde_json::json!({ "kind": "execFile", "program": "path:sh", "args": ["-c", "exit 7"],
        "env": [["PATH", path]] });
    core.run(request(1, call, false), None).unwrap();
    let out = collect(&core, &woke, |o| !o.is_empty());
    let Outcome::Response(r) = &out[0] else {
        panic!("{out:?}")
    };
    let reply: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(reply["code"], 7, "{reply}");
}

#[test]
fn a_path_name_found_where_the_app_may_write_does_not_run() {
    // Where `path:sh` resolves on the login shell's `PATH`.
    let (_dir, probe, woke) = core("process.spawn path:sh");
    let ask = serde_json::json!({ "kind": "execPath", "program": "path:sh" });
    probe.run(request(1, ask.clone(), false), None).unwrap();
    let path = |out: &[Outcome]| match &out[0] {
        Outcome::Response(r) => serde_json::from_slice::<serde_json::Value>(&r.body).unwrap(),
        other => panic!("{other:?}"),
    };
    let found = path(&collect(&probe, &woke, |o| !o.is_empty()))["path"].clone();
    let dir = std::path::Path::new(found.as_str().unwrap())
        .parent()
        .unwrap()
        .to_owned();
    // An `fs.write` line over that directory lets the app write what the
    // name finds, so the name runs nothing there and resolves to nothing.
    let grants = format!("process.spawn path:sh\nfs.write {}", dir.display());
    let (_dir, covered, woke) = core(&grants);
    let call =
        serde_json::json!({ "kind": "execFile", "program": "path:sh", "args": ["-c", "exit 7"] });
    covered.run(request(1, call, false), None).unwrap();
    let out = collect(&covered, &woke, |o| !o.is_empty());
    assert!(
        matches!(&out[0], Outcome::Failed { message, .. } if message.contains("where the app may write")),
        "{out:?}"
    );
    covered.run(request(2, ask.clone(), false), None).unwrap();
    let out = collect(&covered, &woke, |o| !o.is_empty());
    assert_eq!(path(&out)["path"], serde_json::Value::Null);
    // A quoted line, its path with a space: here a link to that directory.
    let spaced = Dir::new("exact real");
    let link = spaced.join("bin dir");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let grants = format!("process.spawn path:sh\nfs.write \"{}\"", link.display());
    let (_dir, quoted, woke) = core(&grants);
    quoted.run(request(1, ask, false), None).unwrap();
    let out = collect(&quoted, &woke, |o| !o.is_empty());
    assert_eq!(path(&out)["path"], serde_json::Value::Null);
}

#[test]
fn a_path_name_runs_the_file_it_checked_not_a_link_the_app_may_replace() {
    // A `PATH` entry through a link in a directory the app writes: the link
    // leads out of it now, but the app may point it at its own file later.
    let base = Dir::new("exact-real-on-path");
    let (writes, person) = (base.join("writes"), base.join("person/bin"));
    std::fs::create_dir_all(&writes).unwrap();
    std::fs::create_dir_all(&person).unwrap();
    let prog = person.join("prog");
    std::fs::write(&prog, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink(base.join("person"), writes.join("link")).unwrap();
    let (_dir, core, _) = core("");
    let app = format!("fs.write {}", writes.display());
    let path = writes.join("link/bin").display().to_string();
    let ran = super::on_path(&core.shared, &app, "prog", &path).unwrap();
    assert_eq!(ran, std::fs::canonicalize(&prog).unwrap());
}

#[test]
fn an_fs_write_line_that_names_no_directory_here_refuses_a_path_name() {
    let (_dir, core, _) = core("");
    let out = super::on_path(&core.shared, "fs.write doc:/notes", "sh", "/bin");
    assert!(
        matches!(&out, Err(Outcome::Failed { message, .. }) if message.contains("names no directory here")),
        "{out:?}"
    );
}

#[test]
fn a_link_out_of_a_granted_directory_is_outside_its_grant() {
    let dir = Dir::new("exact-real-link");
    let link = dir.join("sh");
    std::os::unix::fs::symlink("/bin/sh", &link).unwrap();
    let real = std::fs::canonicalize(&*dir).unwrap();
    let (_dir, core, woke) = core(&format!("process.spawn {}", real.display()));
    let body = serde_json::json!({ "kind": "spawn", "program": format!("{}/sh", real.display()), "args": ["-c", "true"] });
    core.run(request(1, body, true), None).unwrap();
    let out = collect(&core, &woke, ended);
    assert!(
        event(&out[0]).contains("outside its grant once its links are followed"),
        "{out:?}"
    );
}

#[test]
fn the_login_shell_answers_the_named_variables_between_markers() {
    let shell = if cfg!(target_vendor = "apple") {
        "/bin/zsh"
    } else {
        "/bin/sh"
    };
    let found = super::capture_with(
        &[(std::path::PathBuf::from(shell), "-lc")],
        &["PATH", "EXACT_NOT_SET_ANYWHERE"],
        std::path::Path::new("/"),
    );
    assert!(
        found.get("PATH").is_some_and(|p| p.contains('/')),
        "{found:?}"
    );
    assert!(!found.contains_key("EXACT_NOT_SET_ANYWHERE"));
    // A name that is not a variable's never reaches the shell (D5).
    let marker = std::env::temp_dir().join(format!("exact-injected-{}", std::process::id()));
    let bad = format!("X;touch {}", marker.display());
    let found = super::capture_with(
        &[(std::path::PathBuf::from("/bin/sh"), "-lc")],
        &["PATH", &bad],
        std::path::Path::new("/"),
    );
    assert!(found.contains_key("PATH") && !found.contains_key(bad.as_str()));
    assert!(!marker.exists(), "the name ran as a command");
    // A background job holding the pipe: the answer comes at the exit,
    // not at the job's end or the limit.
    let started = Instant::now();
    let out = super::run(
        std::path::Path::new("/bin/sh"),
        &["-c".into(), "echo hi; echo $$; sleep 120 &".into()],
        std::path::Path::new("/"),
        Duration::from_secs(60),
    );
    let out = out.unwrap();
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some("hi"));
    let leader = lines.next().unwrap().parse().unwrap();
    until_gone(leader, "the login shell's group outlived its capture");
    until_reaped(leader);
    assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());
}

#[test]
fn a_successful_login_capture_leaves_jobs_that_closed_the_pipe_running() {
    let out = super::run(
        std::path::Path::new("/bin/sh"),
        &["-c".into(), "sleep 120 >/dev/null 2>&1 & echo $$ $!".into()],
        std::path::Path::new("/"),
        BOUND,
    )
    .unwrap();
    let mut pids = out
        .split_whitespace()
        .map(|pid| pid.parse::<i32>().unwrap());
    let leader = pids.next().unwrap();
    let job = pids.next().unwrap();
    let alive = os::group_members(leader).contains(&job);
    let _ = os::signal_group(leader, os::SIGKILL);
    until_gone(leader, "the test job outlived its cleanup");
    until_reaped(leader);
    assert!(
        alive,
        "a successful capture killed the shell's background job"
    );
}

#[test]
fn writes_to_a_child_that_closed_its_stdin_are_dropped_and_drain() {
    let (_dir, core, woke) = core("process.spawn /bin/sh");
    core.run(
        request(1, sh("exec 0<&-; echo closed; sleep 120"), true),
        None,
    )
    .unwrap();
    let out = collect(&core, &woke, |o| o.len() >= 2);
    let leader = spawned_pid(&out);
    assert_eq!(event(&out[1]), "stdout closed\n");
    // Together past the 1 MiB queue: each is dropped (EPIPE), not held.
    for i in 0..5 {
        let batch = SocketSend {
            origin: SocketOrigin::Mutation("send".into()),
            ops: vec![(
                1,
                "server".into(),
                SocketOp::Process {
                    incarnation: 1,
                    op: ProcessOp::Write {
                        data: vec![b'x'; 300_000],
                        drain: true,
                    },
                },
            )],
        };
        let queued = core.socket(&batch).into_result();
        assert!(queued.is_ok(), "write {i}: {queued:?}");
        let seen: Vec<String> = collect(&core, &woke, |o| !o.is_empty())
            .iter()
            .map(event)
            .collect();
        assert_eq!(seen, ["drain"], "write {i}");
    }
    core.forget(|_| false);
    until_gone(leader, "the group outlived its release");
}

/// A child whose waiter, a pipe's reader or its stdin writer cannot start
/// fails its call: nothing would reap it or end its output, so the call
/// would never answer. The child is ended rather than left to run.
#[test]
fn a_child_whose_thread_cannot_start_fails_its_call() {
    let (dir, core, woke) = core("process.spawn /bin/sh");
    for (ticket, role) in [(1, "pipe"), (2, "stdin"), (3, "wait")] {
        let mark = dir.join(format!("ran-{role}"));
        let script = format!("sleep 0.2; touch {}", mark.display());
        let call = serde_json::json!({ "kind": "execFile", "program": "/bin/sh",
            "args": ["-c", script], "input": exact_runner::agent::base64(b"in"),
            "env": [["PATH", "/usr/bin:/bin"], ["EXACT_TEST_FAIL_THREAD", role]] });
        core.run(request(ticket, call, false), None).unwrap();
        let out = collect(&core, &woke, |o| !o.is_empty());
        let Outcome::Failed { message, .. } = &out[0] else {
            panic!("{role}: {out:?}")
        };
        assert!(
            message.contains("cannot start its thread"),
            "{role}: {message}"
        );
        let records: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(dir.join("cache/exact-children.json")).unwrap())
                .unwrap();
        let pid = records.last().unwrap()["pgid"].as_i64().unwrap() as i32;
        until_gone(pid, "the failed spawn left a running group");
        until_reaped(pid);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!mark.exists(), "{role}: the child ran on");
    }
}

/// Under the agent, an `execFile` whose child exited with its output still
/// open closes that output when the agent's clock reaches the drain, not
/// when the wall does.
#[test]
fn an_exec_files_drain_runs_on_the_agents_clock() {
    let (wake, woke) = channel();
    let core = Core::under_agent(&[("/bin/sh", "real")], || {
        Core::start(
            None,
            "process.spawn /bin/sh",
            Box::new(move || {
                let _ = wake.send(());
            }),
        )
    });
    let clock = core.work_clock().expect("under the agent");
    let call = serde_json::json!({ "kind": "execFile", "program": "/bin/sh",
        "args": ["-c", "sleep 30 & echo left"], "encoding": "utf8" });
    core.run(request(1, call, false), None).unwrap();
    // The shell exits; `sleep` keeps its output open until the drain, 5 s on.
    let deadline = Instant::now() + BOUND;
    let due = loop {
        if let Some(due) = clock.due() {
            break due;
        }
        assert!(Instant::now() < deadline, "the drain is not on the clock");
        std::thread::sleep(Duration::from_millis(2));
    };
    core.begin_pump();
    assert!(core.drain().is_empty(), "answered before the drain");
    clock.advance(due);
    let out = collect(&core, &woke, |o| !o.is_empty());
    let Outcome::Response(r) = &out[0] else {
        panic!("{out:?}")
    };
    let reply: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(text(&reply["stdout"]), "left\n");
}

#[test]
fn test_cores_keep_their_own_folder_roots() {
    let (_first_dir, first, _) = core("fs.write pictures:/");
    let dir = Dir::new("exact-isolated-folder-roots");
    super::super::UNDER_AGENT.set(Some(super::super::AgentFacts {
        processes: Vec::new(),
        login_env: Vec::new(),
        home: Some(dir.0.clone()),
    }));
    let (second, _) = core_in("fs.write pictures:/", &dir);
    assert!(
        !std::sync::Arc::ptr_eq(
            &first.shared.processes.folder_roots,
            &second.shared.processes.folder_roots
        ),
        "independent test cores shared their folder resolver"
    );
    let pictures = super::super::storage_roots(&second.shared.processes)
        .resolve_known_folder("pictures:/")
        .unwrap();
    assert!(pictures.starts_with(std::fs::canonicalize(&dir.0).unwrap()));
}

#[test]
fn a_known_folder_write_line_excludes_writable_path_programs() {
    let dir = Dir::new("exact-known-process");
    super::super::UNDER_AGENT.set(Some(super::super::AgentFacts {
        processes: Vec::new(),
        login_env: Vec::new(),
        home: Some(dir.0.clone()),
    }));
    let (core, _) = core_in("process.spawn path:sh\nfs.write pictures:/", &dir);
    let shared = &core.shared;
    let pictures = super::super::storage_roots(&shared.processes)
        .resolve_known_folder("pictures:/")
        .unwrap();
    assert!(
        pictures.starts_with(std::fs::canonicalize(&dir.0).unwrap()),
        "the test must never modify a folder outside its temporary home: {}",
        pictures.display()
    );
    std::fs::copy("/bin/sh", pictures.join("sh")).unwrap();
    let blocked = super::on_path(
        shared,
        "process.spawn path:sh
fs.write pictures:/",
        "sh",
        pictures.to_str().unwrap(),
    );
    assert!(
        matches!(blocked, Err(Outcome::Failed { message, .. }) if message.contains("where the app may write"))
    );
    assert!(super::on_path(
        shared,
        "process.spawn path:sh
fs.write pictures:/",
        "sh",
        "/bin"
    )
    .is_ok());
    std::fs::remove_file(pictures.join("sh")).unwrap();
    std::fs::remove_dir(&pictures).unwrap();
    std::fs::write(&pictures, b"not a directory").unwrap();
    let unresolved = super::on_path(
        shared,
        "process.spawn path:sh\nfs.write pictures:/",
        "sh",
        "/bin",
    );
    assert!(
        matches!(unresolved, Err(Outcome::Failed { message, .. }) if message.contains("names no directory here"))
    );
}

#[test]
fn sessions_share_folder_refusals_for_the_process_lifetime() {
    use ibex2::stdlib::fs::Roots;
    use std::sync::Arc;
    let dir = Dir::new("exact-folder-sessions");
    let home = dir.join("home");
    let settings = home.join(".config/user-dirs.dirs");
    let pictures = home.join("Pictures");
    let outside = dir.join("outside");
    for folder in [settings.parent().unwrap(), &pictures, &outside] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(&settings, "XDG_PICTURES_DIR=\"$HOME/Pictures\"\n").unwrap();
    std::fs::copy("/bin/sh", outside.join("sh")).unwrap();
    let grants = "process.spawn path:sh\nfs.write pictures:/";
    let made = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let make = || {
        made.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let home = home.clone();
        let settings = settings.clone();
        let resolve_settings = settings.clone();
        (
            Roots {
                home: Some(home.clone()),
                known_folder: Some(Arc::new(move |name| {
                    let dirs = std::fs::read_to_string(&resolve_settings)?;
                    exact_data::known_folders::user_dir(&dirs, name, &home)
                        .map(Into::into)
                        .ok_or_else(|| std::io::Error::from_raw_os_error(2))
                })),
                ..Default::default()
            },
            vec![("pictures", settings)],
        )
    };
    let first = Core::start(None, grants, Box::new(|| {}));
    let first_storage = first.protected_storage_roots(make);
    // Production cores share process-lifetime roots. Test cores are isolated;
    // only these sessions share the same protection guard and resolver.
    let protected = first.shared.processes.folder_roots.clone();
    let share = |core: &Core| {
        *core.shared.processes.folder_roots.lock().unwrap() = protected.lock().unwrap().clone();
    };
    assert!(Arc::ptr_eq(
        &super::super::folder_roots(crate::WorkerBudget::Process),
        &super::super::folder_roots(crate::WorkerBudget::Process)
    ));
    let expected = std::fs::canonicalize(&pictures).unwrap();
    assert_eq!(
        first_storage.resolve_known_folder("pictures:/").unwrap(),
        expected
    );
    let wider = Core::start(
        None,
        &format!("{grants}\nfs.write home:/Pictures"),
        Box::new(|| {}),
    );
    share(&wider);
    let wider_storage = wider.protected_storage_roots(make);
    std::fs::rename(&pictures, home.join("kept")).unwrap();
    std::os::unix::fs::symlink(&outside, &pictures).unwrap();
    for roots in [&first_storage, &wider_storage] {
        assert!(
            roots.resolve_known_folder("pictures:/").is_err(),
            "a later session's write access must protect every session's resolver"
        );
    }
    std::fs::remove_file(&pictures).unwrap();
    std::fs::rename(home.join("kept"), &pictures).unwrap();
    assert_eq!(
        first_storage.resolve_known_folder("pictures:/").unwrap(),
        expected
    );
    drop(wider);
    let second = Core::start(
        None,
        &format!("{grants}\nfs.write home:/.config"),
        Box::new(|| {}),
    );
    share(&second);
    let second_storage = second.protected_storage_roots(make);
    std::fs::write(
        &settings,
        format!("XDG_PICTURES_DIR=\"{}\"\n", outside.display()),
    )
    .unwrap();
    assert!(second_storage.resolve_known_folder("pictures:/").is_err());
    assert!(first_storage.resolve_known_folder("pictures:/").is_err());
    for session in [&first, &second] {
        assert!(super::super::storage_roots(&session.shared.processes)
            .resolve_known_folder("pictures:/")
            .is_err());
        let result = super::on_path(&session.shared, grants, "sh", outside.to_str().unwrap());
        assert!(
            matches!(result, Err(Outcome::Failed { message, .. }) if message.contains("names no directory here"))
        );
    }
    drop((first, second));
    let third = Core::start(None, grants, Box::new(|| {}));
    share(&third);
    assert!(third
        .protected_storage_roots(make)
        .resolve_known_folder("pictures:/")
        .is_err());
    assert_eq!(made.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn writable_folder_settings_remain_untrusted_after_relaunch() {
    use ibex2::stdlib::fs::{run, set_roots, FsOp, Roots};
    use std::sync::Arc;
    const TEST: &str =
        "process::real::tests::writable_folder_settings_remain_untrusted_after_relaunch";
    const CHILD: &str = "EXACT_FOLDER_RELAUNCH";
    let grants = "process.spawn path:sh\nfs.write home:/.config\nfs.write pictures:/";
    if let Some(base) = std::env::var_os(CHILD) {
        let base = std::path::PathBuf::from(base);
        let home = base.join("home");
        let settings = home.join(".config/user-dirs.dirs");
        let outside = base.join("outside");
        let core = Core::start(None, grants, Box::new(|| {}));
        let roots = core.protected_storage_roots(|| {
            let resolve_settings = settings.clone();
            (
                Roots {
                    home: Some(home.clone()),
                    known_folder: Some(Arc::new(move |name| {
                        let dirs = std::fs::read_to_string(&resolve_settings)?;
                        exact_data::known_folders::user_dir(&dirs, name, &home)
                            .map(Into::into)
                            .ok_or_else(|| std::io::Error::from_raw_os_error(2))
                    })),
                    ..Default::default()
                },
                vec![("pictures", settings)],
            )
        });
        set_roots(roots);
        let parsed = ibex2::grant::GrantSet::parse(&exact_runner::io_grants(grants)).unwrap();
        if std::env::var("EXACT_FOLDER_RELAUNCH_PHASE").unwrap() == "rewrite" {
            run(
                &parsed,
                None,
                FsOp::WriteFile,
                "home:/.config/user-dirs.dirs",
                None,
                Some(format!("XDG_PICTURES_DIR=\"{}\"\n", outside.display()).as_bytes()),
            )
            .unwrap();
        } else {
            let result = run(
                &parsed,
                None,
                FsOp::WriteFile,
                "pictures:/second.png",
                None,
                Some(b"png"),
            );
            assert!(
                matches!(result, Err(ref e) if e.to_string().contains("os error 13")),
                "a relaunch trusted app-written settings: {result:?}"
            );
            let result = super::on_path(&core.shared, grants, "sh", "/bin");
            assert!(
                matches!(result, Err(Outcome::Failed { message, .. }) if message.contains("names no directory here"))
            );
        }
        return;
    }
    let base = Dir::new("exact-folder-relaunch");
    let home = base.join("home");
    std::fs::create_dir_all(home.join(".config")).unwrap();
    std::fs::create_dir(home.join("Pictures")).unwrap();
    std::fs::create_dir(base.join("outside")).unwrap();
    std::fs::write(
        home.join(".config/user-dirs.dirs"),
        "XDG_PICTURES_DIR=\"$HOME/Pictures\"\n",
    )
    .unwrap();
    for phase in ["rewrite", "relaunch"] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([TEST, "--exact", "--nocapture"])
            .env(CHILD, &base.0)
            .env("EXACT_FOLDER_RELAUNCH_PHASE", phase)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{phase}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert!(!base.join("outside/second.png").exists());
}
