//! LLP 1145 D6 on the painted host: read-only geometry walk, ready-pixel
//! delivery, bounded 4 ms discrete-input waits for `decoding="sync"`, shared
//! per-frame allowance, caps/exclusions, and expired reveal slot release.
use super::*;
use crate::image::reveal::RevealCause;
use crate::presenter::PainterChoice;
use crate::Presenter;
use exact_kernel::{Op, PropId, StyleId, StyleProps};
use exact_raster::PENDING_JOBS;

fn encoded_png(w: u32, h: u32) -> Arc<[u8]> {
    let mut pix = tiny_skia::Pixmap::new(w, h).unwrap();
    pix.fill(tiny_skia::Color::from_rgba8(24, 152, 188, 255));
    pix.encode_png().unwrap().into()
}

fn data_png(w: u32, h: u32) -> String {
    use base64::Engine;
    let bytes = encoded_png(w, h);
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    )
}

fn data_svg() -> String {
    use base64::Engine;
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="red"/></svg>"#;
    format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg)
    )
}

fn data_animated_gif() -> String {
    use base64::Engine;
    // Minimal 1x1 2-frame GIF89a.
    let gif: &[u8] = &[
        b'G', b'I', b'F', b'8', b'9', b'a', 1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255, 0x21,
        0xF9, 4, 0, 10, 0, 0, 0, 0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x21, 0xF9, 4,
        0, 10, 0, 0, 0, 0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B,
    ];
    format!(
        "data:image/gif;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(gif)
    )
}

fn assets_from(f: impl Fn(&str) -> Arc<[u8]> + Send + Sync + 'static) -> Assets {
    Assets::selected(PathBuf::new(), Arc::new(move |name| Ok(Some(f(name)))))
}

fn find_id(p: &Presenter<()>, test_id: &str) -> ViewId {
    let k = p.host().kernel();
    let roots = p.host().roots();
    k.preorder_where(&roots, |_, props| {
        props.str(PropId::TestId) == Some(test_id)
    })
    .into_iter()
    .next()
    .unwrap_or_else(|| panic!("missing testId {test_id}"))
}

#[test]
fn discrete_press_reveal_waits_and_paints_sync_thumbnail_in_same_frame() {
    let thumb = data_png(4, 4);
    let source = format!(
        r#"component App
  state shown = false
  action reveal
    shown = true
  view
    column width=300 height=300
      button "Show" press=reveal testId="show" width=100 height=40
      box display=(shown ? "flex" : "none") width=200 height=200
        image "{thumb}" decoding="sync" width=48 height=48 testId="pic"
"#
    );
    let (mut p, err) = Presenter::boot_with_fixture_fonts(
        &crate::test_plan(&source),
        (),
        (300., 300.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(err.is_none(), "{err:?}");

    // First frame (boot) never waits.
    let _ = p.frame();
    let diag0 = p.images().diagnostics();
    assert_eq!(diag0["reveal"]["waits"], 0, "boot frame must not wait");

    // Discrete press reveals the `decoding="sync"` thumbnail: ready pixels or
    // the bounded 4 ms wait land it before paint so the very first frame draws it.
    let btn = find_id(&p, "show");
    p.tap(btn).unwrap();
    let frame = p.frame();
    let pic = find_id(&p, "pic");
    let diag1 = p.images().diagnostics();
    assert!(
        p.images().bitmaps.contains_key(&pic),
        "sync thumbnail should have pixels in the reveal frame; diag={diag1}"
    );
    let px = frame.pixel(24, 64).expect("painted thumbnail pixel");
    assert_eq!(
        (px.red(), px.green(), px.blue(), px.alpha()),
        (24, 152, 188, 255),
        "painted frame itself should contain the sync thumbnail pixels; diag={diag1}"
    );

    // Cold-start direct reveal wait (no prior sync_images head start) must arm
    // the 4 ms barrier, decode on workers, and land pixels in-frame.
    let mut k = Kernel::with_monospace();
    let mut fixed = StyleProps::default();
    fixed.width = exact_kernel::Dimension::Points(16.);
    fixed.height = exact_kernel::Dimension::Points(16.);
    fixed.mask.set(StyleId::Width);
    fixed.mask.set(StyleId::Height);
    k.apply(
        0,
        1,
        &[
            Op::CreateView {
                id: 1,
                node_type: NodeType::View,
            },
            Op::CreateView {
                id: 2,
                node_type: NodeType::Image,
            },
            Op::SetProp {
                id: 2,
                prop: PropId::ImageSource,
                value: "cold-sync.png".into(),
            },
            Op::SetProp {
                id: 2,
                prop: PropId::Decoding,
                value: "sync".into(),
            },
            Op::SetStyle {
                id: 2,
                patch: Box::new(fixed),
            },
            Op::SetChildren {
                id: 1,
                children: vec![2],
            },
            Op::AttachRoot { id: 1 },
        ],
    )
    .unwrap();
    k.compute_layout(1, exact_kernel::Offer::definite(200., 200.))
        .unwrap();
    let tiny = encoded_png(4, 4);
    let mut images = Images::local(assets_from(move |_| tiny.clone()));
    images.frame_submitted();
    images.begin_reveal(RevealCause::Key);
    let walk = crate::paint::reveal_walk::RevealWalk {
        pictures: vec![crate::paint::reveal_walk::VisiblePicture {
            id: 2,
            rect: (0., 0., 16., 16.),
            clip: None,
            on_screen: true,
            rank: 1,
            zoom: 1.0,
            decoding_sync: true,
            depends_on_natural_size: false,
        }],
        walk_us: 4.0,
    };
    let (_, _) = images.prepare_reveal_before_paint(&k, &walk, 1.0, false, false, false);
    assert!(
        images.bitmaps.contains_key(&2),
        "cold sync thumbnail must decode within 4 ms reveal wait; diag={}",
        images.diagnostics()
    );
    assert_eq!(images.reveal.waits, 1);
    assert_eq!(images.reveal.last_landed, 1);
}

#[test]
fn first_frame_geometry_screenshot_timer_and_scroll_never_wait() {
    let thumb = data_png(32, 32);
    let source = format!(
        r#"component App
  state shown = false
  action reveal
    shown = true
  view
    column width=300 height=300
      button "Show" press=reveal testId="show" width=100 height=40
      image "{thumb}" decoding="sync" width=32 height=32 testId="boot_pic"
      box display=(shown ? "flex" : "none") width=100 height=100
        image "{thumb}" decoding="sync" width=32 height=32 testId="late_pic"
"#
    );
    let (mut p, err) = Presenter::boot_with_fixture_fonts(
        &crate::test_plan(&source),
        (),
        (300., 300.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(err.is_none(), "{err:?}");

    // Geometry query never waits and never marks first visible frame painted.
    let _ = p.frame_for(crate::paint::FrameTarget::Geometry);
    assert_eq!(p.images().diagnostics()["reveal"]["waits"], 0);
    assert!(!p.images().reveal.first_visible_frame_painted);

    // Screenshot on first frame takes ready pixels only and never waits.
    let tmp = std::env::temp_dir().join(format!("exact-d6-shot-{}.png", std::process::id()));
    let _ = p.screenshot(tmp.to_str().unwrap()).unwrap();
    let _ = std::fs::remove_file(&tmp);
    assert_eq!(p.images().diagnostics()["reveal"]["waits"], 0);

    // First real frame never waits.
    let _ = p.frame();
    assert_eq!(p.images().diagnostics()["reveal"]["waits"], 0);
    assert!(p.images().reveal.first_visible_frame_painted);

    // Press followed by scroll start cancels the unpresented reveal before paint.
    let btn = find_id(&p, "show");
    p.tap(btn).unwrap();
    p.wheel_at(150., 150., 0., 20.);
    let _ = p.frame();
    assert_eq!(
        p.images().diagnostics()["reveal"]["waits"],
        0,
        "starting a scroll cancels an unpresented reveal"
    );
}

#[test]
fn read_only_walk_respects_display_none_clip_and_transform_without_mutating_painter() {
    let thumb = data_png(24, 24);
    let source = format!(
        r#"component App
  view
    column width=200 height=200
      image "{thumb}" decoding="sync" width=24 height=24 testId="vis"
      box display="none" width=24 height=24
        image "{thumb}" decoding="sync" width=24 height=24 testId="none"
      box width=40 height=40 overflow="hidden"
        box width=40 height=200
          image "{thumb}" decoding="sync" width=24 height=24 margin-top=100 testId="clipped"
      box transform="translateX(500px)" width=24 height=24
        image "{thumb}" decoding="sync" width=24 height=24 testId="offscreen_tx"
"#
    );
    let (p, err) = Presenter::boot_with_fixture_fonts(
        &crate::test_plan(&source),
        (),
        (200., 200.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(err.is_none(), "{err:?}");

    let rank_passes_before = p.brush.rank_passes;
    let roots = p.host().roots();
    let scroll = BTreeMap::new();
    let host = p.host();
    let hidden = |id: ViewId| host.route_visibility(id).0;
    let presented = |id: ViewId| host.presented(id);
    let clips = |id: ViewId| host.presented_clip(id);
    let scene = crate::paint::reveal_walk::RevealScene {
        kernel: host.kernel(),
        hidden: &hidden,
        roots: &roots,
        presented: &presented,
        clips: &clips,
        scroll: &scroll,
        page: (0.0, 0.0),
        viewport: (200.0, 200.0),
    };
    let walked = crate::paint::reveal_walk::walk(&p.brush, &scene);
    assert_eq!(
        p.brush.rank_passes, rank_passes_before,
        "read-only walk mutates no painter state"
    );

    let vis = find_id(&p, "vis");
    let none = find_id(&p, "none");
    let clipped = find_id(&p, "clipped");
    let offscreen_tx = find_id(&p, "offscreen_tx");

    let by_id: BTreeMap<ViewId, _> = walked.pictures.iter().map(|pic| (pic.id, *pic)).collect();
    assert!(by_id
        .get(&vis)
        .is_some_and(|pic| pic.on_screen && pic.decoding_sync));
    assert!(!by_id.contains_key(&none), "display:none skipped by walk");
    assert!(
        by_id.get(&clipped).is_some_and(|pic| !pic.on_screen),
        "overflow-clipped image is off screen"
    );
    assert!(
        by_id.get(&offscreen_tx).is_some_and(|pic| !pic.on_screen),
        "translated off-viewport image is off screen"
    );
}

#[test]
fn exclusions_caps_shared_allowance_and_expired_reserve_release() {
    // 1. Ineligible formats & size limits + 16-picture cap + shared per-frame allowance.
    let mut k = Kernel::with_monospace();
    let mut ops = vec![Op::CreateView {
        id: 1,
        node_type: NodeType::View,
    }];
    let mut children = Vec::new();
    let mut fixed = StyleProps::default();
    fixed.width = exact_kernel::Dimension::Points(32.);
    fixed.height = exact_kernel::Dimension::Points(32.);
    fixed.mask.set(StyleId::Width);
    fixed.mask.set(StyleId::Height);

    let svg_src = data_svg();
    let gif_src = data_animated_gif();
    let http_src = "https://example.invalid/not-on-device.png".to_owned();
    let mut pic_walk = Vec::new();

    // Node 2: SVG, Node 3: animated GIF, Node 4: remote in-flight, Node 5: depends on natural size.
    for (id, src, dep_nat) in [
        (2u32, svg_src.as_str(), false),
        (3u32, gif_src.as_str(), false),
        (4u32, http_src.as_str(), false),
        (5u32, "a.png", true),
    ] {
        ops.push(Op::CreateView {
            id,
            node_type: NodeType::Image,
        });
        ops.push(Op::SetProp {
            id,
            prop: PropId::ImageSource,
            value: src.into(),
        });
        ops.push(Op::SetProp {
            id,
            prop: PropId::Decoding,
            value: "sync".into(),
        });
        ops.push(Op::SetStyle {
            id,
            patch: Box::new(fixed.clone()),
        });
        children.push(id);
        pic_walk.push(crate::paint::reveal_walk::VisiblePicture {
            id,
            rect: (0., 0., 32., 32.),
            clip: None,
            on_screen: true,
            rank: id,
            zoom: 1.0,
            decoding_sync: true,
            depends_on_natural_size: dep_nat,
        });
    }
    // Nodes 10..27: 17 small eligible sync pictures -> 17th must record "over 16 pictures".
    for i in 0..17u32 {
        let id = 10 + i;
        let name = format!("small-{i}.png");
        ops.push(Op::CreateView {
            id,
            node_type: NodeType::Image,
        });
        ops.push(Op::SetProp {
            id,
            prop: PropId::ImageSource,
            value: name.as_str().into(),
        });
        ops.push(Op::SetProp {
            id,
            prop: PropId::Decoding,
            value: "sync".into(),
        });
        ops.push(Op::SetStyle {
            id,
            patch: Box::new(fixed.clone()),
        });
        children.push(id);
        pic_walk.push(crate::paint::reveal_walk::VisiblePicture {
            id,
            rect: (0., 0., 32., 32.),
            clip: None,
            on_screen: true,
            rank: id,
            zoom: 1.0,
            decoding_sync: true,
            depends_on_natural_size: false,
        });
    }
    ops.push(Op::SetChildren { id: 1, children });
    ops.push(Op::AttachRoot { id: 1 });
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, exact_kernel::Offer::definite(400., 400.))
        .unwrap();

    let png = encoded_png(16, 16);
    let mut images = Images::local(assets_from(move |_| png.clone()));
    images.frame_submitted(); // past first frame
    images.begin_reveal(RevealCause::Key);
    let walk = crate::paint::reveal_walk::RevealWalk {
        pictures: pic_walk,
        walk_us: 12.0,
    };
    let (_, _) = images.prepare_reveal_before_paint(&k, &walk, 1.0, false, false, false);
    let misses = &images.reveal.misses;
    assert!(
        misses
            .iter()
            .any(|(v, r)| *v == 4 && r == "download in flight"),
        "expected download-in-flight miss: {misses:?}"
    );
    assert!(
        misses
            .iter()
            .any(|(v, r)| *v == 5 && r == "depends on natural size"),
        "expected depends-on-natural-size miss: {misses:?}"
    );
    assert!(
        misses
            .iter()
            .any(|(v, r)| *v == 26 && r == "over 16 pictures"),
        "expected 17th picture cap miss: {misses:?}"
    );

    // Second reveal in the SAME unsubmitted frame with spent allowance skips waiting.
    images.reveal.misses.clear();
    images.set_frame_deadline(Some(Instant::now() - Duration::from_millis(1)));
    images.frame_submitted();
    images.set_frame_deadline(Some(Instant::now() - Duration::from_millis(1)));
    images.begin_reveal(RevealCause::Press);
    let walk2 = crate::paint::reveal_walk::RevealWalk {
        pictures: vec![crate::paint::reveal_walk::VisiblePicture {
            id: 26,
            rect: (0., 0., 32., 32.),
            clip: None,
            on_screen: true,
            rank: 1,
            zoom: 1.0,
            decoding_sync: true,
            depends_on_natural_size: false,
        }],
        walk_us: 1.0,
    };
    let (_, _) = images.prepare_reveal_before_paint(&k, &walk2, 1.0, false, false, false);
    assert!(
        images
            .reveal
            .misses
            .iter()
            .any(|(v, r)| *v == 26 && r == "allowance spent"),
        "spent allowance must record miss: {:?}",
        images.reveal.misses
    );

    // 2. Expired reveal while ordinary header admission is full frees reveal slots for next reveal.
    let gate_png = encoded_png(8, 8);
    let backend = Backend::local();
    let assets = Arc::new(assets_from(move |_| gate_png.clone()));
    let mut ordinary = Vec::new();
    for i in 0..PENDING_JOBS {
        if let Ok(owner) = backend.source_ranked_with_reveal(
            1,
            &format!("ord-{i}.png"),
            &assets,
            false,
            100,
            false,
        ) {
            ordinary.push(owner);
        }
    }
    // Reveal reserve admits even when ordinary queue has 64 pending entries.
    let r1 = backend
        .source_ranked_with_reveal(1, "rev-1.png", &assets, false, 1, true)
        .expect("reveal reserve must admit when ordinary queue is full");
    let ejected = backend.detach_all_reveals();
    // Unstarted reveal entry either moved or was ejected cleanly, freeing the 16-slot reserve.
    let _ = (r1, ejected);
    let r2 = backend
        .source_ranked_with_reveal(1, "rev-2.png", &assets, false, 1, true)
        .expect("next reveal must admit after previous expired reveal detached");
    drop((r2, ordinary));
}
