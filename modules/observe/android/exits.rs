// Native crashes outside Rust, from the exit reasons Android keeps for the app
// (`ApplicationExitInfo`), which the shell sends at launch as `android.exits`.
// An exit names its process, so each service records its process ID beside its
// session; the next launch matches the exit to the session that crashed.

/// The processes remembered, newest last: enough for the launches between two reads.
const PROCESSES: usize = 16;
/// The exits already read, by process and time: more than the shell sends (`Exits.MAX`).
const CONSUMED: usize = 64;

/// `ApplicationExitInfo.REASON_SIGNALED` and `REASON_CRASH_NATIVE`.
const SIGNALED: i64 = 2;
const CRASH_NATIVE: i64 = 5;

fn signal_name(signal: i64) -> String {
    match signal {
        4 => "SIGILL".into(),
        5 => "SIGTRAP".into(),
        6 => "SIGABRT".into(),
        7 => "SIGBUS".into(),
        8 => "SIGFPE".into(),
        11 => "SIGSEGV".into(),
        n => format!("SIG{n}"),
    }
}

impl Service {
    fn processes_path(&self) -> PathBuf {
        self.dir.join("processes.json")
    }

    /// Records this process's name, session, start and build, for the exit a later launch
    /// reads, and marks each process whose crash record this launch sent as reported.
    fn started(&self) {
        let mut o = read_json(&self.processes_path());
        let mut list = o["processes"].as_array().cloned().unwrap_or_default();
        for process in &mut list {
            if self
                .crashed
                .iter()
                .any(|c| process["session"] == c.as_str())
            {
                process["reported"] = true.into();
            }
        }
        // `/proc/self/cmdline` is the process name `ApplicationExitInfo` gives, NUL-terminated.
        let name = std::fs::read("/proc/self/cmdline").ok().map(|b| {
            String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or_default()).into_owned()
        });
        list.push(json!({
            "pid": std::process::id(), "process": name, "session": self.session, "entry": self.entry,
        }));
        let skip = list.len().saturating_sub(PROCESSES);
        o["processes"] = list.into_iter().skip(skip).collect();
        let _ = std::fs::write(self.processes_path(), o.to_string());
    }

    /// Turns each exit by a fatal signal into its process's session's `native.exception`,
    /// once, unless that session's panic or Kotlin exception is already its crash.
    fn exits(&mut self, e: &Value) {
        let mut o = read_json(&self.processes_path());
        let mut consumed = o["consumed"].as_array().cloned().unwrap_or_default();
        let mut processes = o["processes"].as_array().cloned().unwrap_or_default();
        let before = consumed.len();
        for exit in e["exits"].as_array().into_iter().flatten() {
            let key = json!(format!("{}:{}", exit["pid"], exit["timestamp"]));
            let time = exit["timestamp"].as_f64().unwrap_or(0.0) / 1000.0;
            let (reason, signal) = (
                exit["reason"].as_i64(),
                exit["status"].as_i64().unwrap_or(0),
            );
            let fatal = reason == Some(CRASH_NATIVE)
                || (reason == Some(SIGNALED) && matches!(signal, 4 | 5 | 6 | 7 | 8 | 11));
            if !fatal || consumed.contains(&key) {
                continue;
            }
            // A process ID is reused: the newest process of that name and ID that started before
            // the exit. One with no match stays unread, for a launch that knows its process.
            let started = |p: &Value| {
                p["entry"]["start"]
                    .as_f64()
                    .is_some_and(|start| start <= time)
            };
            let Some(index) = processes.iter().rposition(|p| {
                p["pid"].as_i64() == exit["pid"].as_i64()
                    && p["process"] == exit["processName"]
                    && started(p)
            }) else {
                continue;
            };
            consumed.push(key);
            // A process of that name runs once at a time, so a later one that started before the exit
            // means this one had ended: the exit is of a process that recorded none.
            if processes[index + 1..]
                .iter()
                .any(|p| p["process"] == exit["processName"] && started(p))
            {
                continue;
            }
            let process = &mut processes[index];
            let Some(crashed) = process["session"].as_str().map(str::to_string) else {
                continue;
            };
            let reported = process["reported"] == true;
            process["reported"] = true.into();
            if reported || crashed == self.session || self.crashed.contains(&crashed) {
                continue;
            }
            self.crashed.push(crashed.clone());
            if !self.sessions.contains_key(&crashed) {
                self.sessions
                    .insert(crashed.clone(), process["entry"].clone());
            }
            // Android's description is only "crash": the message the signal records on the
            // other hosts give, so one fault groups the same. A native crash whose status names
            // no signal is `NativeCrash`, as an Apple diagnostic with neither signal nor name is.
            let attrs = object(if signal > 0 {
                json!({
                    "exception.type": signal_name(signal),
                    "exception.message": format!("fatal signal {signal}"),
                    "expo.error.source": "nativeCrash",
                    "expo.error.is_fatal": true,
                    "expo.crash.signal": signal_name(signal),
                    "expo.crash.signal_number": signal,
                })
            } else {
                json!({
                    "exception.type": "NativeCrash",
                    "exception.message": "NativeCrash",
                    "expo.error.source": "nativeCrash",
                    "expo.error.is_fatal": true,
                })
            });
            self.log(crashed, time, "fatal", "native.exception", None, (attrs, 0));
        }
        if consumed.len() > before {
            // The rows are on disk before their exits are marked read.
            if self.commit(true).is_err() {
                return;
            }
            let skip = consumed.len().saturating_sub(CONSUMED);
            o["consumed"] = consumed.into_iter().skip(skip).collect();
            o["processes"] = processes.into();
            let _ = std::fs::write(self.processes_path(), o.to_string());
        }
    }
}
