//! `exact-apple-painted` makes inherited nonblocking stdout and stderr pipes
//! blocking before writing output (#3584).

#[cfg(unix)]
#[path = "../../../contract/cli/tests/it/nonblocking_output.rs"]
mod nonblocking_output;

#[cfg(unix)]
#[test]
fn nonblocking_stdout_and_stderr_deliver_complete_output() {
    nonblocking_output::assert_nonblocking_matches_blocking(
        || {
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_exact-apple-painted"));
            cmd.arg("--help");
            cmd
        },
        nonblocking_output::Stream::Stdout,
    );
    nonblocking_output::assert_nonblocking_matches_blocking(
        || {
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_exact-apple-painted"));
            cmd.env_remove("EXACT_PLAN");
            cmd
        },
        nonblocking_output::Stream::Stderr,
    );
}
