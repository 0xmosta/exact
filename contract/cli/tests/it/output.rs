//! `contract` makes inherited nonblocking stdout and stderr pipes blocking
//! before writing (#3584).

#[cfg(unix)]
#[test]
fn nonblocking_stdout_and_stderr_deliver_complete_output() {
    use super::nonblocking_output::{
        assert_nonblocking_matches_blocking, many_contract_errors, Stream,
    };
    use std::process::Command;

    assert_nonblocking_matches_blocking(
        || {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_contract"));
            cmd.args(["vocab", "--all"]);
            cmd
        },
        Stream::Stdout,
    );

    let dir = super::scratch::Scratch::new(format!(
        "contract-nonblocking-stderr-{}",
        std::process::id()
    ));
    let source = dir.join("app.contract");
    std::fs::write(&source, many_contract_errors()).unwrap();
    assert_nonblocking_matches_blocking(
        || {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_contract"));
            cmd.arg("build").arg(&source);
            cmd
        },
        Stream::Stderr,
    );
}
