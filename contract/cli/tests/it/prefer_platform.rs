//! Launch-only `prefer platform <name>` parsing, JSON emission, and runner semantics (#2293).

use crate::source::NoData;
use contract_syntax::Step;
use exact_kernel::{Kernel, PropId};
use exact_runner::page::{Keyboard, Platform};
use exact_runner::time::{launching_with, Launch};
use exact_runner::{Runner, RunnerError};

fn text_by_id(r: &Runner<NoData>, id: &str) -> String {
    fn walk(r: &Runner<NoData>, view: exact_kernel::ViewId, id: &str) -> Option<String> {
        let node = r.kernel().node(view)?;
        if node.props.str(PropId::TestId) == Some(id) {
            return Some(node.props.str(PropId::Text).unwrap_or("").to_string());
        }
        for child in node.children() {
            if let Some(found) = walk(r, child, id) {
                return Some(found);
            }
        }
        None
    }
    r.roots()
        .iter()
        .find_map(|&root| walk(r, root, id))
        .unwrap_or_else(|| panic!("no view with testId={id:?}"))
}

#[test]
fn prefer_platform_parses_as_launch_only_and_merges_file_defaults() {
    let src = "\
prefer platform macos

test \"inherits\"
  expect text \"os\" == \"macos\"

test \"overrides\"
  prefer platform \"windows\"
  expect text \"os\" == \"windows\"
";
    let tests = contract::tests(src).unwrap();
    assert!(
        matches!(&tests[0].steps[0], Step::PreferPlatform { platform, .. } if platform == "macos")
    );
    assert!(
        matches!(&tests[1].steps[0], Step::PreferPlatform { platform, .. } if platform == "windows")
    );

    let json = contract::tests_json(&tests);
    assert!(
        json.contains("{\"op\":\"prefer-platform\",\"platform\":\"macos\",\"line\":1}"),
        "{json}"
    );
    assert!(
        json.contains("{\"op\":\"prefer-platform\",\"platform\":\"windows\",\"line\":7}"),
        "{json}"
    );

    // Mid-test `prefer platform` is refused as launch-only.
    let late = contract::tests("test \"late\"\n  tap \"go\"\n  prefer platform ios\n").unwrap_err();
    assert_eq!(late.span.line, 3);
    assert!(
        late.message
            .contains("`prefer platform` leads a test's steps"),
        "{late}"
    );

    // Duplicate launch `prefer platform` is refused at test and file level.
    let dup = contract::tests("test \"dup\"\n  prefer platform ios\n  prefer platform macos\n")
        .unwrap_err();
    assert_eq!(dup.span.line, 3);
    let file_dup =
        contract::tests("prefer platform ios\nprefer platform macos\ntest \"a\"\n").unwrap_err();
    assert_eq!(file_dup.span.line, 2);

    // Inside `perf` is refused as a launch line.
    let in_perf = contract::tests("test \"p\"\n  perf\n    prefer platform ios\n").unwrap_err();
    assert_eq!(in_perf.span.line, 3);
    assert!(in_perf.message.contains("launch line"), "{in_perf}");

    // Unknown platform name is refused naming the valid platforms.
    let bad = contract::tests("test \"bad\"\n  prefer platform solaris\n").unwrap_err();
    assert_eq!(bad.span.line, 2);
    assert!(
        bad.message.contains("macos") && bad.message.contains("solaris"),
        "{bad}"
    );
}

#[test]
fn launch_platform_overrides_page_platform_and_format_shortcut_without_changing_host() {
    let source = "\
shape Page
  platform: string

component App
  resource page = exactPage() as shape Page
  view
    column
      text page.platform testId=\"os\"
      text formatShortcut(\"Mod+Shift+O\") testId=\"cap\"
      if page.platform == \"macos\"
        text \"Mac branch\" testId=\"branch\"
      else
        text \"Other branch\" testId=\"branch\"
";
    let plan = contract::compile(source).unwrap();

    // Linux host preferring macos gets `macos` + Apple shortcut glyphs (`⇧⌘O`).
    let mac = Platform::Linux
        .boot(|| {
            launching_with(
                Launch {
                    platform: Some(Platform::Macos),
                    ..Launch::NONE
                },
                || {
                    Runner::boot(
                        plan.clone(),
                        NoData,
                        Kernel::with_monospace(),
                        Default::default(),
                        "/",
                    )
                },
            )
        })
        .unwrap();
    assert_eq!(text_by_id(&mac, "os"), "macos");
    assert_eq!(text_by_id(&mac, "cap"), "⇧⌘O");
    assert_eq!(text_by_id(&mac, "branch"), "Mac branch");

    // macOS host preferring windows gets `windows` + Windows shortcut notation (`Ctrl+Shift+O`).
    let win = Platform::Macos
        .boot(|| {
            launching_with(
                Launch {
                    platform: Some(Platform::Windows),
                    ..Launch::NONE
                },
                || {
                    Runner::boot(
                        plan.clone(),
                        NoData,
                        Kernel::with_monospace(),
                        Default::default(),
                        "/",
                    )
                },
            )
        })
        .unwrap();
    assert_eq!(text_by_id(&win, "os"), "windows");
    assert_eq!(text_by_id(&win, "cap"), "Ctrl+Shift+O");
    assert_eq!(text_by_id(&win, "branch"), "Other branch");

    // Headless has unknown keyboard notation (empty string).
    let headless = Platform::Macos
        .boot(|| {
            launching_with(
                Launch {
                    platform: Some(Platform::Headless),
                    ..Launch::NONE
                },
                || {
                    Runner::boot(
                        plan.clone(),
                        NoData,
                        Kernel::with_monospace(),
                        Default::default(),
                        "/",
                    )
                },
            )
        })
        .unwrap();
    assert_eq!(text_by_id(&headless, "os"), "headless");
    assert_eq!(text_by_id(&headless, "cap"), "");

    // Preferring `web` keeps the supplied browser launch keyboard.
    let web = Platform::Linux
        .boot(|| {
            launching_with(
                Launch {
                    platform: Some(Platform::Web),
                    keyboard: Keyboard::Apple,
                    ..Launch::NONE
                },
                || {
                    Runner::boot(
                        plan,
                        NoData,
                        Kernel::with_monospace(),
                        Default::default(),
                        "/",
                    )
                },
            )
        })
        .unwrap();
    assert_eq!(text_by_id(&web, "os"), "web");
    assert_eq!(text_by_id(&web, "cap"), "⇧⌘O");
}

#[test]
fn agent_platform_env_overrides_under_agent_only_and_refuses_unknown() {
    const CHILD: &str = "EXACT_TEST_AGENT_PLATFORM_CHILD";
    let source = "\
shape Page
  platform: string

component App
  resource page = exactPage() as shape Page
  view
    column
      text page.platform testId=\"os\"
      text formatShortcut(\"Mod+Shift+O\") testId=\"cap\"
";
    if let Ok(mode) = std::env::var(CHILD) {
        let plan = contract::compile(source).unwrap();
        let booted = Platform::Linux.boot(|| {
            Runner::boot(
                plan,
                NoData,
                Kernel::with_monospace(),
                Default::default(),
                "/",
            )
        });
        match mode.as_str() {
            "agent-macos" => {
                let r = booted.unwrap();
                assert_eq!(text_by_id(&r, "os"), "macos");
                assert_eq!(text_by_id(&r, "cap"), "⇧⌘O");
            }
            "no-agent" => {
                let r = booted.unwrap();
                assert_eq!(text_by_id(&r, "os"), "linux");
                assert_eq!(text_by_id(&r, "cap"), "Ctrl+Shift+O");
            }
            "invalid" => {
                assert!(matches!(booted, Err(RunnerError::InvalidPlatform(_))));
            }
            other => panic!("unexpected child mode {other}"),
        }
        return;
    }

    for (mode, agent, platform) in [
        ("agent-macos", Some("1"), "macos"),
        ("no-agent", None, "macos"),
        ("invalid", Some("1"), "solaris"),
    ] {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "prefer_platform::agent_platform_env_overrides_under_agent_only_and_refuses_unknown",
        ])
        .env(CHILD, mode)
        .env("EXACT_AGENT_PLATFORM", platform);
        if let Some(a) = agent {
            cmd.env("EXACT_AGENT", a);
        } else {
            cmd.env_remove("EXACT_AGENT");
        }
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "{mode}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
