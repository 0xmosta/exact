//! Process stdout and stderr setup for Exact's command-line binaries.

/// Makes stdout and stderr blocking on Unix; a no-op elsewhere.
///
/// A Bun parent that has written to a pipe it shares with a child binary can
/// leave `O_NONBLOCK` on the pipe's open file description. On Linux a burst of
/// output past the pipe buffer then fails with `EAGAIN`, cutting the log and
/// failing or panicking the child (exit 101). Clearing `O_NONBLOCK` once at
/// process start restores blocking writes for both standard streams.
pub fn blocking_output() {
    #[cfg(unix)]
    {
        for fd in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
            // SAFETY: `F_GETFL` and `F_SETFL` operate on descriptors this
            // process owns; a closed descriptor returns `-1`, which is skipped.
            #[allow(unsafe_code)]
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags >= 0 && flags & libc::O_NONBLOCK != 0 {
                    let _ = libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
                }
            }
        }
    }
}
