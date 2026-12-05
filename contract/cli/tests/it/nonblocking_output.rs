//! Shared test helper for `contract::output::blocking_output`.
//!
//! Prefills an `O_NONBLOCK` pipe to `EAGAIN`, spawns the binary with inherited
//! `O_NONBLOCK` stdout and stderr pipes, waits on observable descriptor/pipe
//! state (never a fixed settle sleep), and keeps one 30-second deadline active
//! through waiting, draining, and child exit. Asserts both descriptors were
//! made blocking, the exit status matches a blocking run, and every byte arrives.

use std::io::{ErrorKind, PipeReader, PipeWriter, Read as _, Write as _};
use std::os::fd::AsRawFd;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Reaps the child process on drop (including panic unwind) so a test failure
/// or timeout can never leave a zombie process behind.
struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn try_wait(&mut self) -> Option<ExitStatus> {
        let status = self
            .0
            .as_mut()
            .expect("child already reaped")
            .try_wait()
            .expect("try_wait");
        if status.is_some() {
            self.0 = None;
        }
        status
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

const PREFILL_BYTE: u8 = 0x55;
const MAX_PREFILL_BYTES: usize = 16 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
const POLL_SLICE: Duration = Duration::from_millis(5);

/// Standard output stream carrying the tested output.
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// Contract source whose 20 independent unknown-tag errors exceed a 64 KiB pipe
/// buffer even without excerpts.
#[allow(dead_code)]
pub fn many_contract_errors() -> String {
    let pad = "a".repeat(4000);
    let mut source = String::from("component App\n  view\n    column\n");
    for i in 0..20 {
        source.push_str(&format!("      bogus_{pad}_{i:02} \"x\"\n"));
    }
    source
}

fn fd_flags(fd: &impl AsRawFd) -> libc::c_int {
    // SAFETY: `F_GETFL` reads flags of an owned open descriptor.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "fcntl(F_GETFL) failed");
    flags
}

fn set_nonblocking(fd: &impl AsRawFd) {
    let flags = fd_flags(fd);
    // SAFETY: sets `O_NONBLOCK` on an owned open descriptor.
    let rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
    assert_eq!(rc, 0, "fcntl(F_SETFL, O_NONBLOCK) failed");
}

fn make_nonblocking_pipe() -> (PipeReader, PipeWriter) {
    // `std::io::pipe()` sets `O_CLOEXEC` atomically on Linux (`pipe2`), so no
    // concurrent test spawn can inherit the write end and block EOF.
    let (read, write) = std::io::pipe().expect("pipe failed");
    set_nonblocking(&read);
    assert_eq!(
        fd_flags(&write) & libc::O_NONBLOCK,
        0,
        "setting O_NONBLOCK on the pipe read end must not affect its write end"
    );
    set_nonblocking(&write);
    assert_ne!(
        fd_flags(&write) & libc::O_NONBLOCK,
        0,
        "pipe write end must start O_NONBLOCK"
    );
    #[cfg(target_os = "linux")]
    unsafe {
        let current = libc::fcntl(read.as_raw_fd(), libc::F_GETPIPE_SZ);
        assert!(current > 0, "fcntl(F_GETPIPE_SZ) failed");
        // Keep a 64 KiB pipe on kernels with larger page sizes.
        if current > 65_536 {
            let _ = libc::fcntl(read.as_raw_fd(), libc::F_SETPIPE_SZ, 65_536);
        }
    }
    (read, write)
}

fn poll_fds(fds: &mut [libc::pollfd], timeout: Duration) {
    let timeout_ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    let end = Instant::now() + timeout;
    loop {
        let wait_ms = if timeout_ms == 0 {
            0
        } else {
            let remaining = end.saturating_duration_since(Instant::now());
            i32::try_from(remaining.as_millis()).unwrap_or(i32::MAX)
        };
        // SAFETY: `fds` points to `fds.len()` valid `pollfd` entries.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait_ms) };
        if rc >= 0 {
            return;
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != ErrorKind::Interrupted {
            panic!("poll failed: {err}");
        }
    }
}

fn pipe_is_writable(write: &PipeWriter) -> bool {
    let mut pfd = [libc::pollfd {
        fd: write.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    }];
    poll_fds(&mut pfd, Duration::ZERO);
    pfd[0].revents & libc::POLLOUT != 0
}

fn prefill_to_eagain(write: &mut PipeWriter) -> usize {
    let buf = [PREFILL_BYTE; 65_536];
    let mut total = 0usize;
    let mut chunk = buf.len();
    while total < MAX_PREFILL_BYTES {
        match write.write(&buf[..chunk]) {
            Ok(0) => panic!("pipe write returned 0 while prefilling"),
            Ok(n) => total += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if chunk == 1 {
                    break;
                }
                chunk = (chunk / 2).max(1);
            }
            Err(e) => panic!("prefill pipe write failed: {e}"),
        }
    }
    assert!(
        total > 0 && total < MAX_PREFILL_BYTES,
        "unexpected pipe prefill size {total}"
    );
    assert!(
        !pipe_is_writable(write),
        "prefilled pipe still reported POLLOUT after {total} bytes"
    );
    total
}

/// Drains currently available bytes from a nonblocking `PipeReader`.
/// Returns `Ok(true)` on EOF, `Ok(false)` on `WouldBlock`, or `Err(())` if `deadline` elapsed.
fn drain_available(
    read: &mut PipeReader,
    out: &mut Vec<u8>,
    deadline: Instant,
) -> Result<bool, ()> {
    let mut buf = [0u8; 16_384];
    loop {
        if Instant::now() >= deadline {
            return Err(());
        }
        match read.read(&mut buf) {
            Ok(0) => return Ok(true),
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(false),
            Err(e) => panic!("read pipe failed: {e}"),
        }
    }
}

/// Drains exactly `count` bytes of `PREFILL_BYTE` from `target_read`, while
/// keeping `other_read` drained, all bounded by `deadline`.
fn drain_prefill(
    target_read: &mut PipeReader,
    other_read: &mut PipeReader,
    other_out: &mut Vec<u8>,
    other_eof: &mut bool,
    count: usize,
    deadline: Instant,
) -> Result<(), ()> {
    let mut drained = 0usize;
    let mut buf = [0u8; 16_384];
    while drained < count {
        if Instant::now() >= deadline {
            return Err(());
        }
        if !*other_eof {
            *other_eof = drain_available(other_read, other_out, deadline)?;
        }
        let want = (count - drained).min(buf.len());
        match target_read.read(&mut buf[..want]) {
            Ok(0) => panic!("unexpected EOF after {drained}/{count} prefill bytes"),
            Ok(n) => {
                assert!(
                    buf[..n].iter().all(|&b| b == PREFILL_BYTE),
                    "prefill byte mismatch while draining {drained}..{}",
                    drained + n
                );
                drained += n;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                let mut fds = [
                    libc::pollfd {
                        fd: target_read.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: if *other_eof {
                            -1
                        } else {
                            other_read.as_raw_fd()
                        },
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                let wait = deadline
                    .saturating_duration_since(Instant::now())
                    .min(POLL_SLICE);
                poll_fds(&mut fds, wait);
            }
            Err(e) => panic!("read prefill failed: {e}"),
        }
    }
    Ok(())
}

/// Polls and drains both pipe read ends until both reach EOF, bounded by `deadline`.
fn drain_to_eof(
    target_read: &mut PipeReader,
    target_out: &mut Vec<u8>,
    target_eof: &mut bool,
    other_read: &mut PipeReader,
    other_out: &mut Vec<u8>,
    other_eof: &mut bool,
    deadline: Instant,
) -> Result<(), ()> {
    while !*target_eof || !*other_eof {
        if Instant::now() >= deadline {
            return Err(());
        }
        if !*target_eof {
            *target_eof = drain_available(target_read, target_out, deadline)?;
        }
        if !*other_eof {
            *other_eof = drain_available(other_read, other_out, deadline)?;
        }
        if *target_eof && *other_eof {
            break;
        }
        let mut fds = [
            libc::pollfd {
                fd: if *target_eof {
                    -1
                } else {
                    target_read.as_raw_fd()
                },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: if *other_eof {
                    -1
                } else {
                    other_read.as_raw_fd()
                },
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(POLL_SLICE);
        poll_fds(&mut fds, wait);
    }
    Ok(())
}

fn preview(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= 400 {
        return text.into_owned();
    }
    let head: String = text.chars().take(200).collect();
    let tail: String = text
        .chars()
        .rev()
        .take(200)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!("{head}\n…\n{tail}")
}

/// Runs `make_cmd()` against blocking pipes and against `O_NONBLOCK` pipes on
/// both stdout and stderr, with the tested stream prefilled to `EAGAIN` before
/// spawn. Asserts identical exit status, `O_NONBLOCK` cleared on both
/// descriptors, and complete output after applying `normalize` to each stream.
pub fn assert_nonblocking_matches_blocking_with(
    mut make_cmd: impl FnMut() -> Command,
    stream: Stream,
    normalize: impl Fn(&[u8]) -> Vec<u8>,
) {
    let baseline = make_cmd()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn baseline command");

    let baseline_target = match stream {
        Stream::Stdout => &baseline.stdout,
        Stream::Stderr => &baseline.stderr,
    };
    assert!(
        !baseline_target.is_empty(),
        "test fixture must write to the tested stream"
    );

    let (mut target_read, mut target_write) = make_nonblocking_pipe();
    let (mut other_read, other_write) = make_nonblocking_pipe();
    let prefill_len = prefill_to_eagain(&mut target_write);

    let mut cmd = make_cmd();
    cmd.stdin(Stdio::null());
    match stream {
        Stream::Stdout => {
            cmd.stdout(Stdio::from(target_write.try_clone().expect("clone stdout")));
            cmd.stderr(Stdio::from(other_write.try_clone().expect("clone stderr")));
        }
        Stream::Stderr => {
            cmd.stdout(Stdio::from(other_write.try_clone().expect("clone stdout")));
            cmd.stderr(Stdio::from(target_write.try_clone().expect("clone stderr")));
        }
    }
    let mut child = ChildGuard::new(cmd.spawn().expect("spawn nonblocking command"));
    // Drop `cmd` immediately so its cloned `Stdio` write descriptors do not hold
    // the pipes open past `drop(target_write)` / `drop(other_write)`.
    drop(cmd);

    let deadline = Instant::now() + TIMEOUT;
    let mut target_bytes = Vec::new();
    let mut other_bytes = Vec::new();
    let mut target_eof = false;
    let mut other_eof = false;
    let mut exited_early: Option<ExitStatus> = None;
    let mut cleared = false;

    // Phase 1: keep the prefilled target pipe unread until the child either
    // clears `O_NONBLOCK` on both descriptors or exits early (e.g. EAGAIN).
    // Because the target pipe is full and the child writes >= 1 byte to it, a
    // binary that clears `O_NONBLOCK` before writing blocks in write(2) and
    // cannot exit before this loop observes both descriptors blocking.
    while Instant::now() < deadline {
        if !other_eof
            && drain_available(&mut other_read, &mut other_bytes, deadline)
                .map(|eof| other_eof = eof)
                .is_err()
        {
            break;
        }
        if let Some(status) = child.try_wait() {
            exited_early = Some(status);
            break;
        }
        if fd_flags(&target_write) & libc::O_NONBLOCK == 0
            && fd_flags(&other_write) & libc::O_NONBLOCK == 0
        {
            cleared = true;
            break;
        }
        let mut fds = [libc::pollfd {
            fd: if other_eof {
                -1
            } else {
                other_read.as_raw_fd()
            },
            events: libc::POLLIN,
            revents: 0,
        }];
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(POLL_SLICE);
        poll_fds(&mut fds, wait);
    }

    assert!(
        cleared || exited_early.is_some(),
        "child neither exited nor cleared O_NONBLOCK on stdout and stderr within 30 s"
    );

    // Phase 2: for outputs larger than the pipe's observed capacity, drain only
    // the prefill and wait until the child's own burst clears `POLLOUT` and
    // blocks in write(2), without any wall-clock settle heuristic.
    let mut prefill_drained = false;
    if cleared && baseline_target.len() > prefill_len {
        assert!(
            drain_prefill(
                &mut target_read,
                &mut other_read,
                &mut other_bytes,
                &mut other_eof,
                prefill_len,
                deadline,
            )
            .is_ok(),
            "timed out draining prefill bytes before pipe-fill check"
        );
        prefill_drained = true;

        let mut filled = false;
        while Instant::now() < deadline {
            if !other_eof
                && drain_available(&mut other_read, &mut other_bytes, deadline)
                    .map(|eof| other_eof = eof)
                    .is_err()
            {
                break;
            }
            if let Some(status) = child.try_wait() {
                exited_early = Some(status);
                break;
            }
            if !pipe_is_writable(&target_write) {
                filled = true;
                break;
            }
            let mut fds = [libc::pollfd {
                fd: if other_eof {
                    -1
                } else {
                    other_read.as_raw_fd()
                },
                events: libc::POLLIN,
                revents: 0,
            }];
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .min(POLL_SLICE);
            poll_fds(&mut fds, wait);
        }
        assert!(
            filled || exited_early.is_some(),
            "child neither exited nor filled the pipe (`POLLOUT` clear) within 30 s"
        );
    }

    // Phase 3: drain both streams and wait for exit under the same deadline.
    let (status, target_flags, other_flags) = if let Some(status) = exited_early {
        let target_flags = fd_flags(&target_write);
        let other_flags = fd_flags(&other_write);
        drop(target_write);
        drop(other_write);
        assert!(
            drain_to_eof(
                &mut target_read,
                &mut target_bytes,
                &mut target_eof,
                &mut other_read,
                &mut other_bytes,
                &mut other_eof,
                deadline,
            )
            .is_ok(),
            "timed out draining pipes after early child exit"
        );
        (status, target_flags, other_flags)
    } else {
        let mut status = None;
        while Instant::now() < deadline {
            if !target_eof
                && drain_available(&mut target_read, &mut target_bytes, deadline)
                    .map(|eof| target_eof = eof)
                    .is_err()
            {
                break;
            }
            if !other_eof
                && drain_available(&mut other_read, &mut other_bytes, deadline)
                    .map(|eof| other_eof = eof)
                    .is_err()
            {
                break;
            }
            if let Some(exited) = child.try_wait() {
                status = Some(exited);
                break;
            }
            let mut fds = [
                libc::pollfd {
                    fd: if target_eof {
                        -1
                    } else {
                        target_read.as_raw_fd()
                    },
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: if other_eof {
                        -1
                    } else {
                        other_read.as_raw_fd()
                    },
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .min(POLL_SLICE);
            poll_fds(&mut fds, wait);
        }
        let status = status.expect("child did not exit while draining within 30 s");
        let target_flags = fd_flags(&target_write);
        let other_flags = fd_flags(&other_write);
        drop(target_write);
        drop(other_write);
        assert!(
            drain_to_eof(
                &mut target_read,
                &mut target_bytes,
                &mut target_eof,
                &mut other_read,
                &mut other_bytes,
                &mut other_eof,
                deadline,
            )
            .is_ok(),
            "timed out waiting for pipe EOF after child exit"
        );
        (status, target_flags, other_flags)
    };

    if !prefill_drained {
        assert!(
            target_bytes.len() >= prefill_len
                && target_bytes[..prefill_len]
                    .iter()
                    .all(|&b| b == PREFILL_BYTE),
            "expected {prefill_len} prefill bytes at start of tested stream (got {} B)",
            target_bytes.len()
        );
        target_bytes.drain(..prefill_len);
    }

    let (actual_stdout, actual_stderr) = match stream {
        Stream::Stdout => (target_bytes, other_bytes),
        Stream::Stderr => (other_bytes, target_bytes),
    };

    let stderr_preview = preview(&actual_stderr);
    assert!(
        exited_early.is_none(),
        "child exited before the pipe was read (status {status:?}, stdout {} B, stderr {} B): {stderr_preview}",
        actual_stdout.len(),
        actual_stderr.len(),
    );
    assert_eq!(
        target_flags & libc::O_NONBLOCK,
        0,
        "binary left O_NONBLOCK set on the tested output stream"
    );
    assert_eq!(
        other_flags & libc::O_NONBLOCK,
        0,
        "binary left O_NONBLOCK set on the other output stream"
    );
    assert_eq!(
        status.code(),
        baseline.status.code(),
        "exit status differed under O_NONBLOCK (stderr: {stderr_preview})",
    );
    assert_eq!(
        normalize(&actual_stdout),
        normalize(&baseline.stdout),
        "stdout differed under O_NONBLOCK (got {} B vs baseline {} B)",
        actual_stdout.len(),
        baseline.stdout.len()
    );
    assert_eq!(
        normalize(&actual_stderr),
        normalize(&baseline.stderr),
        "stderr differed under O_NONBLOCK (got {} B vs baseline {} B)",
        actual_stderr.len(),
        baseline.stderr.len()
    );
}

/// Byte-for-byte variant of [`assert_nonblocking_matches_blocking_with`].
#[allow(dead_code)]
pub fn assert_nonblocking_matches_blocking(make_cmd: impl FnMut() -> Command, stream: Stream) {
    assert_nonblocking_matches_blocking_with(make_cmd, stream, |bytes| bytes.to_vec());
}

/// Replaces per-process OS thread IDs in Rust panic headers
/// (`thread 'main' (12345) panicked at`) so blocking and nonblocking panic
/// diagnostics can be compared byte for byte. Callers comparing intentional
/// panics should also set `RUST_BACKTRACE=0` on the child command so ASLR
/// frame addresses cannot differ between runs.
#[allow(dead_code)]
pub fn strip_panic_thread_id(bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if let Some(open) = line.find(" (") {
            let after_open = &line[open + 2..];
            if let Some(close) = after_open.find(") panicked at ") {
                if !after_open[..close].is_empty()
                    && after_open[..close].bytes().all(|b| b.is_ascii_digit())
                {
                    out.push_str(&line[..open + 2]);
                    out.push_str("<tid>");
                    out.push_str(&after_open[close..]);
                    continue;
                }
            }
        }
        out.push_str(line);
    }
    out.into_bytes()
}
