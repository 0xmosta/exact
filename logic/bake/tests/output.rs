//! `exact-logic-bake` makes inherited nonblocking stdout and stderr pipes
//! blocking before writing (#3584).

#[cfg(unix)]
#[path = "../../../contract/cli/tests/it/nonblocking_output.rs"]
mod nonblocking_output;

#[cfg(unix)]
#[test]
fn nonblocking_stderr_pipe_delivers_all_compile_refusals() {
    let dir = std::env::temp_dir().join(format!(
        "exact-logic-bake-nonblocking-{}",
        std::process::id()
    ));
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
    std::fs::write(&source, nonblocking_output::many_contract_errors()).unwrap();

    nonblocking_output::assert_nonblocking_matches_blocking(
        || {
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_exact-logic-bake"));
            cmd.arg(&source)
                .arg(dir.join("app.module.wasm"))
                .arg(dir.join("compat.json"))
                .arg(dir.join("app.plan"));
            cmd
        },
        nonblocking_output::Stream::Stderr,
    );
}
