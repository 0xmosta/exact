//! `perf render`, which this host refuses: the render inventory counts
//! UIKit's layers.
use super::*;
use crate::presenter::PainterChoice;

/// `perf render` (LLP 1144 D10) counts UIKit's layers: this host's handler
/// refuses it by name, saying what shows its rendering instead, before the
/// runner sees it.
#[test]
fn perf_render_is_refused_naming_what_shows_this_hosts_rendering() {
    let plan = contract::compile("component App\n  view\n    text \"a\"\n").unwrap();
    let bytes = contract::bake(plan, ()).unwrap().encode();
    let (mut p, _) = Presenter::boot_with(
        &bytes,
        (),
        (300.0, 300.0),
        1.0,
        std::path::PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    let reply: serde_json::Value =
        serde_json::from_str(&handle(&mut p, r#"{"op":"perf","render":true}"#)).unwrap();
    let refused = refusal("render", RENDER_REFUSAL);
    assert_eq!(reply["error"], refused["error"], "{reply}");
    assert_eq!(reply["refused"], refused["refused"], "{reply}");
    assert!(
        RENDER_REFUSAL.contains("Exact paints this host itself"),
        "{RENDER_REFUSAL}"
    );
}
