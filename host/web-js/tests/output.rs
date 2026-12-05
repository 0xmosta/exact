//! The compiler's own process, as `host/web-js/build.mjs` runs it.

#[cfg(unix)]
#[path = "../../../contract/cli/tests/it/nonblocking_output.rs"]
mod nonblocking_output;

/// A parent that left `O_NONBLOCK` on the pipes it shares gets them back
/// blocking and receives every byte of a > 64 KiB diagnostic burst (#1337, #3584).
#[cfg(unix)]
#[test]
fn a_nonblocking_stderr_pipe_is_made_blocking_and_delivers_all_output() {
    let dir = std::env::temp_dir().join(format!("exact-web-js-nonblocking-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let source = dir.join("app.contract");
    let out = dir.join("out");
    std::fs::write(&source, nonblocking_output::many_contract_errors()).unwrap();

    nonblocking_output::assert_nonblocking_matches_blocking(
        || {
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_exact-web-js"));
            cmd.arg("js").arg(&source).arg("-o").arg(&out);
            cmd
        },
        nonblocking_output::Stream::Stderr,
    );
}
