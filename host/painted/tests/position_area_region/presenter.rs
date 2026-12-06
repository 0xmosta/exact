use super::*;
mod cases;

fn boot_in(source: &str, rtl: bool) -> Presenter<()> {
    exact_runner::time::launching_with(
        exact_runner::time::Launch {
            direction: Some(if rtl {
                exact_kernel::Direction::Rtl
            } else {
                exact_kernel::Direction::Ltr
            }),
            ..exact_runner::time::Launch::NONE
        },
        || boot(source),
    )
}

#[test]
fn position_area_region_matches_chrome() {
    for rtl in [false, true] {
        for c in cases::cases(rtl) {
            let mut p = boot_in(&cases::source(&c, rtl, 1., false), rtl);
            assert!(p.resize(400., 600.).is_none());
            p.frame();
            tap(&mut p, "anchor");
            let pop = id(&p, "pop");
            assert_eq!(p.rect_of(pop), Some(c.rect), "rtl={rtl}: {c:?}");
            let block = p.host().kernel().host_block(pop).unwrap();
            assert!(matches!(
                (block.width, block.height),
                (
                    exact_kernel::BlockAxis::Region(_),
                    exact_kernel::BlockAxis::Region(_)
                )
            ));
        }
    }
}

#[test]
fn logical_and_physical_position_areas_match_chromium_in_ltr_and_rtl() {
    // Physical values stay physical in both directions (differential against main);
    // logical twins resolve to their physical twin in the document's direction and
    // match host/web/tests/position-area-logical.test.mjs in Chromium.
    let physical = [
        ("none", (160., 280.)),
        ("bottom span-right", (160., 280.)),
        ("bottom", (130., 280.)),
        ("bottom span-all", (130., 280.)),
        ("top span-right", (160., 210.)),
        ("top", (130., 210.)),
        ("top span-all", (130., 210.)),
        ("center", (130., 245.)),
        ("right span-bottom", (220., 250.)),
        ("bottom span-left", (100., 280.)),
        ("top span-left", (100., 210.)),
        ("left", (40., 245.)),
        ("right", (220., 245.)),
        ("left span-top", (40., 240.)),
        ("left span-bottom", (40., 250.)),
        ("left span-all", (40., 245.)),
        ("right span-top", (220., 240.)),
        ("right span-all", (220., 245.)),
        ("top left", (40., 210.)),
        ("top right", (220., 210.)),
        ("bottom left", (40., 280.)),
        ("bottom right", (220., 280.)),
    ];
    let logical = [
        (
            "block-end span-inline-end",
            "bottom span-right",
            "bottom span-left",
        ),
        ("block-end", "bottom", "bottom"),
        ("block-end span-all", "bottom span-all", "bottom span-all"),
        (
            "block-start span-inline-end",
            "top span-right",
            "top span-left",
        ),
        ("block-start", "top", "top"),
        ("block-start span-all", "top span-all", "top span-all"),
        (
            "inline-end span-block-end",
            "right span-bottom",
            "left span-bottom",
        ),
        (
            "block-end span-inline-start",
            "bottom span-left",
            "bottom span-right",
        ),
        (
            "block-start span-inline-start",
            "top span-left",
            "top span-right",
        ),
        ("inline-start", "left", "right"),
        ("inline-end", "right", "left"),
        (
            "inline-start span-block-start",
            "left span-top",
            "right span-top",
        ),
        (
            "inline-start span-block-end",
            "left span-bottom",
            "right span-bottom",
        ),
        ("inline-start span-all", "left span-all", "right span-all"),
        (
            "inline-end span-block-start",
            "right span-top",
            "left span-top",
        ),
        ("inline-end span-all", "right span-all", "left span-all"),
        ("block-start inline-start", "top left", "top right"),
        ("block-start inline-end", "top right", "top left"),
        ("block-end inline-start", "bottom left", "bottom right"),
        ("block-end inline-end", "bottom right", "bottom left"),
    ];
    let all = exact_kernel::StyleId::PositionArea.enum_names();
    assert_eq!(all.len(), physical.len() + logical.len());
    let mut rows = String::new();
    for (i, &area) in all.iter().enumerate() {
        let x = (i % 25) * 12;
        let y = (i / 25) * 12;
        rows.push_str(&format!(
            "      button testId=\"a{i}\" press=open(\"p{i}\") position=\"absolute\" left={x} top={y} width=10 height=10 appearance=\"none\" padding=0 border-width=0\n      box id=\"p{i}\" testId=\"p{i}\" popover=\"manual\" position-area=\"{area}\" position-try-fallbacks=\"none\" width=120 height=40 margin=0 padding=0 border-width=0\n"
        ));
    }
    let source = format!(
        "component App\n  state current = \"\"\n  action open(target: string)\n    if current != \"\"\n      hidePopover(current)\n    current = target\n    showPopover(target, source=\"anchor\")\n  view\n    box width=\"100%\" height=\"100%\"\n      box id=\"anchor\" position=\"absolute\" left=160 top=250 width=60 height=30\n{rows}"
    );
    for rtl in [false, true] {
        let mut p = boot_in(&source, rtl);
        assert!(p.resize(400., 600.).is_none());
        p.frame();
        let mut rects = std::collections::HashMap::new();
        for (i, &area) in all.iter().enumerate() {
            tap(&mut p, &format!("a{i}"));
            let rect = p.rect_of(id(&p, &format!("p{i}"))).unwrap();
            rects.insert(area, rect);
        }
        for (area, (x, y)) in physical {
            assert_eq!(rects[area], (x, y, 120., 40.), "physical {area} rtl={rtl}");
        }
        for (area, ltr_phys, rtl_phys) in logical {
            let twin = if rtl { rtl_phys } else { ltr_phys };
            assert_eq!(
                rects[area], rects[twin],
                "logical {area} != {twin} in rtl={rtl}"
            );
        }
    }
}

#[test]
fn changing_only_open_popovers_direction_keeps_plain_logical_area_in_place() {
    let source = r#"component App
  state popRtl = false
  action toggle
    popRtl = not popRtl
  view
    box width="100%" height="100%"
      button id="anchor" testId="anchor" popovertarget="pop" position="absolute" left=160 top=250 width=60 height=30 appearance="none" padding=0 border-width=0
      column id="pop" testId="pop" role="dialog" popover="manual" position-area="block-end span-inline-end" position-try-fallbacks="none" direction=(popRtl ? "rtl" : "ltr") width=120 height=40 margin=0 padding=0 border-width=0
        button testId="flip" press=toggle appearance="none" width=120 height=40 padding=0 border-width=0
"#;
    for (doc_rtl, expected_x) in [(false, 160.), (true, 100.)] {
        let mut p = boot_in(source, doc_rtl);
        assert!(p.resize(400., 600.).is_none());
        p.frame();
        tap(&mut p, "anchor");
        let pop = id(&p, "pop");
        assert_eq!(
            p.rect_of(pop),
            Some((expected_x, 280., 120., 40.)),
            "doc_rtl={doc_rtl}"
        );
        tap(&mut p, "flip");
        assert_eq!(
            p.host().kernel().node(pop).unwrap().style.direction,
            exact_kernel::Direction::Rtl
        );
        assert_eq!(
            p.rect_of(pop),
            Some((expected_x, 280., 120., 40.)),
            "popover direction alone must not move a plain logical area (doc_rtl={doc_rtl})"
        );
    }
}

#[test]
fn authored_none_keeps_viewport_sizing() {
    for area in ["none", "bottom span-right"] {
        let case = cases::Case {
            anchor: (300., 100.),
            area: area.into(),
            fallbacks: "none",
            rect: (100., 120., 300., 18.),
            boxes: 6,
            css: String::new(),
        };
        let state =
            format!("  state area = \"{area}\"\n  action unset\n    area = \"none\"\n  state at");
        let source = cases::source(&case, false, 1., false)
            .replace("  state at", &state)
            .replace(&format!("position-area=\"{area}\""), "position-area=area")
            .replace("row id=\"pop\"", "row id=\"pop\" role=\"dialog\"")
            .replacen(
                "box width=50 height=18 flex-shrink=0",
                concat!(
                    "button testId=\"unset\" press=unset appearance=\"none\" ",
                    "padding=0 border-width=0 width=50 height=18 flex-shrink=0"
                ),
                1,
            );
        let mut p = boot(&source);
        p.resize(400., 600.);
        p.frame();
        tap(&mut p, "anchor");
        let pop = id(&p, "pop");
        if area != "none" {
            assert_eq!(p.rect_of(pop), Some((300., 120., 100., 54.)));
            tap(&mut p, "unset");
        }
        assert_eq!(p.rect_of(pop), Some((100., 120., 300., 18.)));
        assert!(p.host().kernel().host_block_implied(pop));
    }
}

#[test]
fn sticky_popovers_keep_their_laid_out_size() {
    for position in ["sticky", "absolute"] {
        let source = format!(
            r#"component App
  state position = "{position}"
  action stick
    position = "sticky"
  view
    box
      button id="anchor" testId="anchor" popovertarget="pop" position="absolute" left=100 top=100 width=40 height=20 appearance="none" padding=0 border-width=0
      row id="pop" testId="pop" role="dialog" popover="manual" position=position position-area="bottom" width=80 height=32 margin=0 padding=0 border-width=0
        button testId="stick" press=stick appearance="none" width=80 height=32 padding=0 border-width=0
"#
        );
        let mut p = boot(&source);
        tap(&mut p, "anchor");
        let pop = id(&p, "pop");
        assert_eq!(p.rect_of(pop), Some((80., 120., 80., 32.)));
        if position != "sticky" {
            tap(&mut p, "stick");
        }
        assert_eq!(p.rect_of(pop), Some((80., 120., 80., 32.)));
        assert!(p.host().kernel().host_block(pop).is_none());
    }
}

#[test]
fn scrolling_moves_a_percentage_popover_without_resizing_it() {
    let source = r#"component App
  view
    scroll testId="page" height="100%"
      box height=1200
      button id="anchor" testId="anchor" popovertarget="pop" position="absolute" left=100 top=100 width=40 height=20 appearance="none" padding=0 border-width=0
      row id="pop" testId="pop" popover="manual" position-area="bottom span-right" width="50%" height="50%" margin=0 padding=0 border-width=0
"#;
    let mut p = boot(source);
    p.resize(400., 600.);
    p.frame();
    tap(&mut p, "anchor");
    let pop = id(&p, "pop");
    assert_eq!(p.rect_of(pop), Some((100., 120., 150., 240.)));
    p.scroll_to(id(&p, "page"), (0., 60.));
    p.frame();
    assert_eq!(p.rect_of(pop), Some((100., 60., 150., 240.)));
}

#[test]
fn open_popover_flip_start_updates_when_document_direction_changes_without_touching_nodes() {
    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = TempDir(std::env::temp_dir().join(format!(
        "exact-painted-flip-start-dir-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(dir.0.join("strings")).unwrap();
    std::fs::write(dir.0.join("strings/en.json"), r#"{"ok":"ok"}"#).unwrap();
    std::fs::write(dir.0.join("strings/ar.json"), r#"{"ok":"حسنا"}"#).unwrap();
    std::fs::write(
        dir.0.join("app.json"),
        r#"{"name":"FlipStartDir","lang":"en","strings":{"base":"en"},"app":{"id":"test.flipstart.dir","name":"FlipStartDir"}}"#,
    )
    .unwrap();
    // Explicitly LTR root, no text nodes, and `block-end` (which resolves to `bottom`
    // in both directions), so turning the document RTL touches no node and leaves the
    // kernel epoch unchanged; `flip-start` still moves from x=220 to x=100 as Chromium does.
    let source = r#"component App
  action toRtl
    setLocale("ar")
  action toLtr
    setLocale("en")
  view
    box width="100%" height="100%" direction="ltr"
      button id="anchor" testId="anchor" popovertarget="pop" position="absolute" left=180 top=560 width=40 height=20 appearance="none" padding=0 border-width=0
      button testId="rtl" press=toRtl position="absolute" left=0 top=0 width=20 height=20 appearance="none" padding=0 border-width=0
      button testId="ltr" press=toLtr position="absolute" left=24 top=0 width=20 height=20 appearance="none" padding=0 border-width=0
      column id="pop" testId="pop" role="dialog" popover="manual" position-area="block-end" position-try-fallbacks="flip-start" width=80 height=80 margin=0 padding=0 border-width=0
"#;
    let entry = dir.0.join("app.contract");
    std::fs::write(&entry, source).unwrap();
    let plan = contract::compile_path_source(&entry, source)
        .unwrap()
        .encode();
    let mut p = boot_plan(&plan);
    assert!(p.resize(400., 600.).is_none());
    p.frame();
    tap(&mut p, "anchor");
    let pop = id(&p, "pop");
    assert_eq!(p.rect_of(pop), Some((220., 520., 80., 80.)));
    let epoch_before = p.host().kernel().epoch();
    tap(&mut p, "rtl");
    assert_eq!(
        p.host().kernel().document_direction(),
        exact_kernel::Direction::Rtl
    );
    assert_eq!(
        p.host().kernel().epoch(),
        epoch_before,
        "explicit LTR root with no text nodes and block-end leaves epoch unchanged"
    );
    assert_eq!(p.rect_of(pop), Some((100., 520., 80., 80.)));
    tap(&mut p, "ltr");
    assert_eq!(p.rect_of(pop), Some((220., 520., 80., 80.)));
}

#[test]
fn open_popover_retains_fitting_fallback_when_document_direction_changes() {
    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = TempDir(std::env::temp_dir().join(format!(
        "exact-painted-retain-fallback-dir-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(dir.0.join("strings")).unwrap();
    std::fs::write(dir.0.join("strings/en.json"), r#"{"ok":"ok"}"#).unwrap();
    std::fs::write(dir.0.join("strings/ar.json"), r#"{"ok":"حسنا"}"#).unwrap();
    std::fs::write(
        dir.0.join("app.json"),
        r#"{"name":"RetainDir","lang":"en","strings":{"base":"en"},"app":{"id":"test.retain.dir","name":"RetainDir"}}"#,
    )
    .unwrap();
    // Open `block-end span-inline-end` + `flip-block` near the bottom (flips above),
    // move anchor to y=250 (stays above), then turn document RTL: stays above at
    // (140, 210) matching Chromium instead of resetting to base (140, 275).
    let source = r#"component App
  state ay = 565
  action lift
    ay = 250
  action toRtl
    setLocale("ar")
  view
    box width="100%" height="100%"
      button id="anchor" testId="anchor" popovertarget="pop" position="absolute" left=160 top=ay width=60 height=25 appearance="none" padding=0 border-width=0
      button testId="lift" press=lift position="absolute" left=0 top=0 width=20 height=20 appearance="none" padding=0 border-width=0
      button testId="rtl" press=toRtl position="absolute" left=24 top=0 width=20 height=20 appearance="none" padding=0 border-width=0
      column id="pop" testId="pop" role="dialog" popover="manual" position-area="block-end span-inline-end" position-try-fallbacks="flip-block" width=80 height=40 margin=0 padding=0 border-width=0
"#;
    let entry = dir.0.join("app.contract");
    std::fs::write(&entry, source).unwrap();
    let plan = contract::compile_path_source(&entry, source)
        .unwrap()
        .encode();
    let mut p = boot_plan(&plan);
    assert!(p.resize(400., 600.).is_none());
    p.frame();
    tap(&mut p, "anchor");
    let pop = id(&p, "pop");
    assert_eq!(p.rect_of(pop), Some((160., 525., 80., 40.)));
    tap(&mut p, "lift");
    assert_eq!(p.rect_of(pop), Some((160., 210., 80., 40.)));
    tap(&mut p, "rtl");
    assert_eq!(
        p.host().kernel().document_direction(),
        exact_kernel::Direction::Rtl
    );
    assert_eq!(p.rect_of(pop), Some((140., 210., 80., 40.)));
}

#[test]
fn mixed_direction_area_and_default_use_the_documents_direction() {
    for area in ["inline-end", "right"] {
        let source = format!(
            r#"component App
  view
    box width="100%" height="100%"
      button id="anchor" testId="anchor" popovertarget="pop" position="absolute" left=350 top=250 width=40 height=20 appearance="none" padding=0 border-width=0
      box id="pop" testId="pop" popover="manual" direction="rtl" position-area="{area}" position-try-fallbacks="flip-start" width=80 height=80 margin=0 padding=0 border-width=0
"#
        );
        let mut p = boot_in(&source, false);
        assert!(p.resize(400., 600.).is_none());
        p.frame();
        tap(&mut p, "anchor");
        assert_eq!(
            p.rect_of(id(&p, "pop")),
            Some((320., 270., 80., 80.)),
            "{area}"
        );
    }
    // Unauthored position-area on an RTL popover inside an LTR document uses the document's LTR default.
    let unauthored = r#"component App
  view
    box width="100%" height="100%"
      button id="anchor" testId="anchor" popovertarget="pop" position="absolute" left=160 top=250 width=60 height=30 appearance="none" padding=0 border-width=0
      box id="pop" testId="pop" popover="manual" direction="rtl" width=120 height=40 margin=0 padding=0 border-width=0
"#;
    let mut p = boot_in(unauthored, false);
    assert!(p.resize(400., 600.).is_none());
    p.frame();
    tap(&mut p, "anchor");
    assert_eq!(p.rect_of(id(&p, "pop")), Some((160., 280., 120., 40.)));
}
