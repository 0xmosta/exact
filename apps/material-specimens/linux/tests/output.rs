//! `material-specimens` makes inherited nonblocking stdout and stderr pipes
//! blocking before writing diagnostics (#3584).

#[cfg(unix)]
#[path = "../../../../contract/cli/tests/it/nonblocking_output.rs"]
mod nonblocking_output;

#[cfg(unix)]
#[test]
fn nonblocking_stderr_pipe_delivers_usage_diagnostic() {
    nonblocking_output::assert_nonblocking_matches_blocking(
        || std::process::Command::new(env!("CARGO_BIN_EXE_material-specimens")),
        nonblocking_output::Stream::Stderr,
    );
}
