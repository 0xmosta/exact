//! `exact_render::main` makes inherited nonblocking stdout and stderr pipes
//! blocking before writing output (#3584).

#[cfg(unix)]
#[path = "../../../contract/cli/tests/it/nonblocking_output.rs"]
mod nonblocking_output;

#[cfg(unix)]
#[test]
fn exact_render_main_delivers_output_on_nonblocking_stdout_and_stderr() {
    let dir = std::env::temp_dir().join(format!(
        "exact-render-nonblocking-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());

    // `--build` renders `render=build` routes at clock zero, so stdout is
    // deterministic byte for byte across blocking and nonblocking runs.
    let plan = dir.join("app.plan");
    let compiled = contract::compile(
        "routes nav\n  home \"/\" render=build\ncomponent App\n  view\n    text \"hi\"\n",
    )
    .expect("compile plan")
    .encode();
    std::fs::write(&plan, compiled).expect("write plan");
    nonblocking_output::assert_nonblocking_matches_blocking(
        || {
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_exact-render"));
            cmd.arg("--plan").arg(&plan).arg("--build");
            cmd
        },
        nonblocking_output::Stream::Stdout,
    );

    // `--serve` pointing at a directory missing `app.plan` writes its diagnostic
    // to stderr and exits 1; on a full nonblocking stderr pipe, an unfixed
    // entry panics with `EAGAIN` (exit 101) and delivers zero bytes.
    let empty_dist = dir.join("empty");
    std::fs::create_dir_all(&empty_dist).expect("create empty dist dir");
    nonblocking_output::assert_nonblocking_matches_blocking(
        || {
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_exact-render"));
            cmd.arg("--serve").arg(&empty_dist);
            cmd
        },
        nonblocking_output::Stream::Stderr,
    );
}
