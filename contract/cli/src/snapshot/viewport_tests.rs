//! A snapshot entry's injected `snapshot_viewport` shape (LLP 1126 D3):
//! accepted fields (including `fullscreen: bool`), type refusals, and the
//! prohibition on declaring `exactViewport()` directly inside a widget.
use super::tests::{source, widget};
use super::*;

#[test]
fn the_family_size_is_injected_and_no_resource_is_declared() {
    let shape = "shape Viewport\n  width: number\n  height: number\n  prefersColorScheme: string\n  orientationType: string\n  orientationAngle: number\n  fullscreen: bool";
    let inject = "  inject\n    snapshot_viewport: Viewport\n";
    let src = source(
        "    column\n      if snapshot_viewport.height < 100\n        text title testId=\"short\"\n      else\n        text `${title} ${snapshot_viewport.width}` testId=\"tall\"",
        shape,
        inject,
    );
    let entry = compile(&src, &widget()).unwrap();
    assert_eq!(entry.resources.len(), 1);
    assert_eq!(entry.str(entry.resources[0].source), "exactViewport");
    // The app's own plan is untouched: the unused component's inject is not demanded.
    let app = crate::compile(&src).unwrap();
    assert!(app.resources.is_empty());
    for (members, id, edit) in [
        (
            "  resource viewport = exactViewport() as shape Viewport\n",
            "snapshot-request",
            "snapshot_viewport",
        ),
        (
            "  resource viewport = exactViewport() as shape Viewport else remoteViewport()\n",
            "snapshot-request",
            "snapshot_viewport",
        ),
        (
            "  resource other = other() as shape Props\n",
            "snapshot-request",
            "refresh function",
        ),
        (
            "  inject\n    snapshot_viewport: string\n",
            "snapshot-viewport",
            "one shape",
        ),
    ] {
        let child = "component Other\n  inject\n    snapshot_viewport: Viewport\n  view\n    text snapshot_viewport.width.toString()";
        let errors = compile(
            &source(
                "    column\n      text title\n      Other()",
                &format!("{shape}\n{child}"),
                members,
            ),
            &widget(),
        )
        .unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.id == id && e.message.contains(edit)),
            "{members}: {errors:?}"
        );
    }
    // A sole inject is checked as a written `exactViewport()` is at bake:
    // a field the fact does not supply, or of another type, is refused.
    for (shape, edit) in [
        (
            "shape Viewport\n  width: number\n  title: string",
            "does not supply",
        ),
        (
            "shape Viewport\n  width: string",
            "declare it `width: number`",
        ),
        (
            "shape Viewport\n  prefersReducedMotion: string",
            "declare it `prefersReducedMotion: bool`",
        ),
        (
            "shape Viewport\n  fullscreen: string",
            "declare it `fullscreen: bool`",
        ),
    ] {
        let errors = compile(
            &source(
                "    column\n      text title",
                shape,
                "  inject\n    snapshot_viewport: Viewport\n",
            ),
            &widget(),
        )
        .unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.id == "snapshot-viewport" && e.message.contains(edit)),
            "{shape}: {errors:?}"
        );
    }
    let errors = compile(
        &source(
            "    column\n      text title",
            "",
            "  inject\n    snapshot_viewport: Props\n",
        ),
        &widget(),
    )
    .unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.id == "snapshot-viewport" && e.message.contains("`title`")),
        "{errors:?}"
    );
}
