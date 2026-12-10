//! LLP 1145 D6 on the painted host: read-only geometry walk, ready-pixel
//! delivery, bounded 4 ms discrete-input waits for `decoding="sync"`, shared
//! per-frame allowance, caps/exclusions, and expired reveal slot release.
use super::*;
use crate::image::reveal::RevealCause;
use crate::image::workers::Workers;
use crate::presenter::PainterChoice;
use crate::Presenter;
use exact_kernel::{Op, PropId, StyleId, StyleProps};
use exact_raster::{PENDING_JOBS, REVEAL_PENDING_JOBS, REVEAL_WAIT_LIMIT_MS};

/// The allowance of a reveal whose test waits for a picture to land: the wait ends
/// when it lands, and this stops only a hang. The process's decoders serve every test
/// running beside it, so whether one lands a picture within 4 ms depends on the
/// machine's load.
const HANG: Duration = Duration::from_secs(60);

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

    // Discrete press reveals the `decoding="sync"` thumbnail: the reveal's wait
    // lands it before paint, so the very first frame draws it.
    p.images_mut().reveal.wait_limit = Some(HANG);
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
    // the barrier, decode on workers, and land pixels in-frame.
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
    images.reveal.wait_limit = Some(HANG);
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
            on_pixel_grid: true,
            decoding_sync: true,
            depends_on_natural_size: false,
        }],
        walk_us: 4.0,
    };
    let (_, _) = images.prepare_reveal_before_paint(&k, &walk, 1.0, false, false, false);
    assert!(
        images.bitmaps.contains_key(&2),
        "the reveal wait must take a cold sync thumbnail's pixels; diag={}",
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
    // No thread reads a header or decodes for this test's sessions, so what a reveal
    // finds unread stays unread until the test reads it. The process's decoders would
    // read headers while the reveal still asks for them, each read freeing a header
    // place, at a pace that depends on the machine's load.
    let workers = Workers::isolated(Gate::with_limits(1, exact_raster::DELIVERY_CELLS));

    // 1. Ineligible formats, the 16-picture cap and the frame's one allowance.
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
            on_pixel_grid: true,
            decoding_sync: true,
            depends_on_natural_size: dep_nat,
        });
    }
    // Nodes 10..27: 17 small eligible sync pictures.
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
            on_pixel_grid: true,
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
    let backend = Backend::for_workers_local(&workers);
    let mut images = Images::make(assets_from(move |_| png.clone()), backend.clone());
    // Nothing lands for these reveals. Their clock stands still until a wait would
    // block, which moves it to that wait's deadline.
    let start = Instant::now();
    images.reveal.clock = Some(start);
    images.frame_submitted(); // past first frame
    let walk_of = |keep: fn(ViewId) -> bool| crate::paint::reveal_walk::RevealWalk {
        pictures: pic_walk
            .iter()
            .copied()
            .filter(|pic| keep(pic.id))
            .collect(),
        walk_us: 12.0,
    };
    // The whole walk: with headers unread, the picture sized by its header (view 5)
    // neither steals one of the 16 reveal header places nor counts toward the 16-picture
    // waited cap, so views 2, 3 and 10..24 wait and views 24..27 hit the cap.
    let all = walk_of(|_| true);
    // Its PNGs of a fixed size.
    let pngs = walk_of(|id| (10..24).contains(&id));
    // The walk without the picture sized by its header. Once the SVG's and the GIF's
    // headers are read, it has 17 pictures for a frame to wait for.
    let sized = walk_of(|id| id != 5);
    // A reveal's misses by view: the order a host records them in is its own.
    let reveal = |images: &mut Images, walk: &crate::paint::reveal_walk::RevealWalk| {
        images.begin_reveal(RevealCause::Key);
        let _ = images.prepare_reveal_before_paint(&k, walk, 1.0, false, false, false);
        let mut misses = std::mem::take(&mut images.reveal.misses);
        misses.sort();
        misses
    };
    let missed = |refused: &[(ViewId, &str)], waited: &[ViewId]| -> Vec<(ViewId, String)> {
        let refused = refused.iter().map(|(view, why)| (*view, (*why).to_owned()));
        let waited = waited.iter().map(|view| (*view, "deadline".to_owned()));
        let mut misses: Vec<_> = refused.chain(waited).collect();
        misses.sort();
        misses
    };
    let without_svg_and_gif = |mut misses: Vec<(ViewId, String)>| {
        misses.retain(|(view, _)| *view > 3);
        misses
    };

    // Headers unread: the frame does not wait for the download in flight or for the
    // picture sized by its header, and all 16 waited pictures (2, 3, and 10..24) get
    // reveal header places; views 24..27 miss on the 16-picture cap, not a full queue.
    let waited: Vec<ViewId> = (10..24).collect();
    let unread = missed(
        &[
            (4, "download in flight"),
            (5, "depends on natural size"),
            (24, "over 16 pictures"),
            (25, "over 16 pictures"),
            (26, "over 16 pictures"),
        ],
        &waited,
    );
    assert_eq!(without_svg_and_gif(reveal(&mut images, &all)), unread);
    assert!(
        images.views[&5].source_id.is_some(),
        "a picture sized by its header still asks for its header on the ordinary queue when 16 waited pictures fill the cap"
    );

    // That wait ran to the end of the frame's allowance, 4 ms from its start, and spent
    // it: a second reveal before the frame is submitted waits for nothing. Nor does one
    // in a frame whose deadline has come.
    let allowance_end = start + Duration::from_millis(REVEAL_WAIT_LIMIT_MS);
    assert_eq!(images.reveal.clock, Some(allowance_end));
    let waits = images.reveal.waits;
    let spent: Vec<_> = pngs
        .pictures
        .iter()
        .map(|pic| (pic.id, "allowance spent".to_owned()))
        .collect();
    assert_eq!(reveal(&mut images, &pngs), spent);
    images.frame_submitted();
    images.set_frame_deadline(Some(allowance_end));
    assert_eq!(reveal(&mut images, &pngs), spent);
    assert_eq!(images.reveal.clock, Some(allowance_end));
    assert_eq!(images.reveal.waits, waits);

    // Headers read: they say which pictures are never waited for, and the 17th picture
    // to wait for is over the cap.
    while backend.prepare() {}
    images.frame_submitted();
    let waited: Vec<ViewId> = (10..26).collect();
    assert_eq!(
        reveal(&mut images, &sized),
        missed(
            &[
                (2, "svg"),
                (3, "animated"),
                (4, "download in flight"),
                (26, "over 16 pictures"),
            ],
            &waited,
        )
    );

    // 2. While ordinary header admission is full, a reveal has its header places, and
    //    gives them up to the next reveal as it ends.
    let backend = Backend::for_workers_local(&workers);
    let generation = backend.generation();
    let png = encoded_png(8, 8);
    let assets = Arc::new(assets_from(move |_| png.clone()));
    let ask = |name: String, for_reveal: bool| {
        backend.source_ranked_with_reveal(generation, &name, &assets, false, 1, for_reveal)
    };
    let ordinary: Vec<_> = (0..PENDING_JOBS)
        .map(|i| ask(format!("ordinary-{i}.png"), false).unwrap())
        .collect();
    assert!(matches!(
        ask("ordinary-over.png".to_owned(), false),
        Err(Refusal::QueueFull)
    ));
    // The reveal's places are apart from the ordinary queue's, and as bounded.
    let first: Vec<_> = (0..REVEAL_PENDING_JOBS)
        .map(|i| ask(format!("first-{i}.png"), true).unwrap())
        .collect();
    assert!(matches!(
        ask("first-over.png".to_owned(), true),
        Err(Refusal::QueueFull)
    ));
    // No ordinary place is free for its unread headers, so each goes back to ordinary
    // admission.
    let mut asked: Vec<_> = first.iter().map(|source| source.id).collect();
    asked.sort_unstable();
    let mut ejected = backend.detach_all_reveals();
    ejected.sort_unstable();
    assert_eq!(ejected, asked);
    // A frame's reveal waits for the same pictures as with room in the ordinary queue.
    let png = encoded_png(16, 16);
    let mut images = Images::make(assets_from(move |_| png.clone()), backend.clone());
    images.reveal.clock = Some(start);
    images.frame_submitted();
    assert_eq!(without_svg_and_gif(reveal(&mut images, &all)), unread);
    let second: Vec<_> = (0..REVEAL_PENDING_JOBS)
        .map(|i| ask(format!("second-{i}.png"), true).unwrap())
        .collect();
    drop((ordinary, first, second));
}

#[test]
fn new_natural_size_view_of_already_read_source_keeps_walk_place_and_lands_pixels() {
    // A new `depends_on_natural_size` view pointing at a source another view has already
    // read must find that source before sorting so it stays in walk order ahead of 16
    // unread fixed-size pictures and lands its decoded pixels in the reveal frame.
    let workers = Workers::isolated(Gate::with_limits(1, exact_raster::DELIVERY_CELLS));
    let mut k = Kernel::with_monospace();
    let mut ops = vec![Op::CreateView {
        id: 1,
        node_type: NodeType::View,
    }];
    let mut children = Vec::new();
    let mut fixed = StyleProps::default();
    fixed.width = exact_kernel::Dimension::Points(16.);
    fixed.height = exact_kernel::Dimension::Points(16.);
    fixed.mask.set(StyleId::Width);
    fixed.mask.set(StyleId::Height);

    // View 2 reads `shared.png` first; view 3 is a new natural-size view of `shared.png`;
    // views 10..26 are 16 unread fixed-size pictures.
    let specs: Vec<(u32, String, bool)> = std::iter::once((2, "shared.png".into(), false))
        .chain(std::iter::once((3, "shared.png".into(), true)))
        .chain((0..16u32).map(|i| (10 + i, format!("unread-{i}.png"), false)))
        .collect();
    for (id, src, _) in &specs {
        ops.push(Op::CreateView {
            id: *id,
            node_type: NodeType::Image,
        });
        ops.push(Op::SetProp {
            id: *id,
            prop: PropId::ImageSource,
            value: src.as_str().into(),
        });
        ops.push(Op::SetProp {
            id: *id,
            prop: PropId::Decoding,
            value: "sync".into(),
        });
        ops.push(Op::SetStyle {
            id: *id,
            patch: Box::new(fixed.clone()),
        });
        children.push(*id);
    }
    ops.push(Op::SetChildren { id: 1, children });
    ops.push(Op::AttachRoot { id: 1 });
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, exact_kernel::Offer::definite(400., 400.))
        .unwrap();

    let png = encoded_png(16, 16);
    let backend = Backend::for_workers_local(&workers);
    let mut images = Images::make(assets_from(move |_| png.clone()), backend.clone());
    // Pre-read `shared.png`'s header for this `Images` generation, leaving view 3 unseen.
    let shared_owner = backend
        .source_ranked_with_reveal(
            images.generation,
            "shared.png",
            &images.assets,
            false,
            1,
            false,
        )
        .unwrap();
    while backend.prepare() {}
    assert!(matches!(
        backend.prepared(shared_owner.id),
        Some(Prepared::Ready(_))
    ));

    images.frame_submitted();
    let walk = crate::paint::reveal_walk::RevealWalk {
        pictures: std::iter::once(crate::paint::reveal_walk::VisiblePicture {
            id: 3,
            rect: (0., 0., 16., 16.),
            clip: None,
            on_screen: true,
            rank: 3,
            zoom: 1.0,
            on_pixel_grid: true,
            decoding_sync: true,
            depends_on_natural_size: true,
        })
        .chain(
            (0..16u32).map(|i| crate::paint::reveal_walk::VisiblePicture {
                id: 10 + i,
                rect: (0., 0., 16., 16.),
                clip: None,
                on_screen: true,
                rank: 10 + i,
                zoom: 1.0,
                on_pixel_grid: true,
                decoding_sync: true,
                depends_on_natural_size: false,
            }),
        )
        .collect(),
        walk_us: 5.0,
    };
    let start = Instant::now();
    images.reveal.clock = Some(start);
    images.begin_reveal(RevealCause::Key);
    let _ = images.prepare_reveal_before_paint(&k, &walk, 1.0, false, false, false);
    assert!(
        images.views[&3].request.is_some(),
        "view 3 must attach the already-read source before sorting and submit its decode; misses={:?}",
        images.reveal.misses
    );
    assert!(
        images
            .reveal
            .misses
            .iter()
            .any(|(id, why)| *id == 3 && why == "deadline"),
        "view 3 must enter the barrier in walk order, not sort behind 16 unread pictures: {:?}",
        images.reveal.misses
    );
    // 15 of the 16 unread fixed views joined the barrier alongside view 3 (total 16); the 16th hit the cap.
    assert!(
        images
            .reveal
            .misses
            .iter()
            .any(|(id, why)| *id == 25 && why == "over 16 pictures"),
        "expected view 25 to hit 16-picture cap: {:?}",
        images.reveal.misses
    );
    drop(shared_owner);

    // Live workers: once view 2 has decoded `shared.png`, a new natural-size view 3 of
    // `shared.png` ahead of 16 unread fixed views lands `shared.png`'s pixels in-frame.
    let live_png = encoded_png(16, 16);
    let mut live = Images::local(assets_from(move |_| live_png.clone()));
    live.frame_submitted();
    live.reveal.wait_limit = Some(HANG);
    let warm_walk = crate::paint::reveal_walk::RevealWalk {
        pictures: vec![crate::paint::reveal_walk::VisiblePicture {
            id: 2,
            rect: (0., 0., 16., 16.),
            clip: None,
            on_screen: true,
            rank: 2,
            zoom: 1.0,
            on_pixel_grid: true,
            decoding_sync: true,
            depends_on_natural_size: false,
        }],
        walk_us: 5.0,
    };
    live.begin_reveal(RevealCause::Key);
    let _ = live.prepare_reveal_before_paint(&k, &warm_walk, 1.0, false, false, false);
    assert!(live.bitmaps.contains_key(&2), "view 2 warmed shared.png");

    live.frame_submitted();
    live.begin_reveal(RevealCause::Key);
    let _ = live.prepare_reveal_before_paint(&k, &walk, 1.0, false, false, false);
    assert!(
        live.bitmaps.contains_key(&3),
        "new natural-size view of already-read source must land its pixels in-frame; misses={:?}",
        live.reveal.misses
    );
}

fn deliver_gate(g: &Gate) -> bool {
    g.next_decode().is_some_and(|p| {
        let (px, n, output) = (p.key().pixels, p.metadata().natural, p.cost().output_bytes);
        let pix = tiny_skia::Pixmap::new(px.width, px.height).unwrap();
        let bmp = Arc::new(Bitmap::new(pix, (n.width, n.height), p.allocation_charge()));
        p.complete(bmp, exact_raster::ResidentBytes { output, copy: 0 })
            .unwrap()
    })
}

#[test]
fn reveal_shares_covering_whole_decode_without_a_second_decode() {
    let mut k = Kernel::with_monospace();
    let box_style = |w: f32, h: f32| {
        let mut s = StyleProps::default();
        s.width = exact_kernel::Dimension::Points(w);
        s.height = exact_kernel::Dimension::Points(h);
        s.mask.set(StyleId::Width);
        s.mask.set(StyleId::Height);
        s
    };
    let mut ops = vec![Op::CreateView {
        id: 1,
        node_type: NodeType::View,
    }];
    for (id, w, h) in [(2u32, 320.0f32, 106.0f32), (3u32, 200.0f32, 66.0f32)] {
        ops.push(Op::CreateView {
            id,
            node_type: NodeType::Image,
        });
        ops.push(Op::SetProp {
            id,
            prop: PropId::ImageSource,
            value: "banner.png".into(),
        });
        ops.push(Op::SetProp {
            id,
            prop: PropId::Decoding,
            value: "sync".into(),
        });
        ops.push(Op::SetStyle {
            id,
            patch: Box::new(box_style(w, h)),
        });
    }
    ops.push(Op::SetChildren {
        id: 1,
        children: vec![2, 3],
    });
    ops.push(Op::AttachRoot { id: 1 });
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, exact_kernel::Offer::definite(400., 400.))
        .unwrap();

    let png = encoded_png(1536, 512);
    let gate = Gate::new();
    let workers = Workers::isolated(gate.clone());
    let mut images = Images::make(
        assets_from(move |_| png.clone()),
        Backend::for_workers_local(&workers),
    );
    // Warm view 2 at 384x128 through ordinary admission.
    images.sync_visible(&k, &[2], 1.0, |_| true);
    while images.backend.prepare() || deliver_gate(&gate) {
        images.poll();
    }
    assert_eq!(
        (images.bitmaps[&2].width(), images.bitmaps[&2].height()),
        (384, 128)
    );
    assert!(gate.next_decode().is_none());

    // Reveal smaller view 3 (planned 256x86, covered by 384x128 within 2.5x area).
    images.frame_submitted();
    let walk = crate::paint::reveal_walk::RevealWalk {
        pictures: vec![crate::paint::reveal_walk::VisiblePicture {
            id: 3,
            rect: (0., 0., 200., 66.),
            clip: None,
            on_screen: true,
            rank: 3,
            zoom: 1.0,
            on_pixel_grid: true,
            decoding_sync: true,
            depends_on_natural_size: false,
        }],
        walk_us: 5.0,
    };
    images.begin_reveal(RevealCause::Key);
    let _ = images.prepare_reveal_before_paint(&k, &walk, 1.0, false, false, false);
    assert!(
        gate.next_decode().is_none(),
        "reveal must share the resident 384x128 picture instead of queueing a second decode"
    );
    assert_eq!(
        (images.bitmaps[&3].width(), images.bitmaps[&3].height()),
        (384, 128)
    );
}

#[cfg(windows)]
#[test]
fn windows_reveal_shares_resident_streamed_baseline_jpeg() {
    use exact_raster::variant;
    use png_decode::DecodePlan;
    use std::io::Cursor;

    // 3-component 1536x512 baseline JPEG (786,432 px <= 1 MP, 64 KiB <= 512 KiB):
    // reveal-eligible, with a WIC 2x DCT reduction at 384x128 (768x256 >= 2 * 384x128).
    let mut j = b"\xff\xd8\xff\xc0\0\x11\x08\x02\x00\x06\x00\x03\x01\x22\0\x02\x11\x01\x03\x11\x01\xff\xda\0\x0c\x03\x01\0\x02\x11\x03\x11\0\x3f\0".to_vec();
    j.resize(64 << 10, 0);
    let jpeg: Arc<[u8]> = j.into();
    let header = png_decode::inspect(&mut Cursor::new(&jpeg), jpeg.len() as u64).unwrap();
    let preferred = DecodePlan::new(header, (384, 128)).unwrap();
    let streamed = preferred.streamed().unwrap();
    assert_eq!(preferred.storage(), variant::SRGB8);
    assert_eq!(streamed.storage(), variant::WIC_STREAMED_SRGB8);
    assert!(streamed.peak_bytes() < preferred.peak_bytes());

    let mut k = Kernel::with_monospace();
    let box_style = |w: f32, h: f32| {
        let mut s = StyleProps::default();
        s.width = exact_kernel::Dimension::Points(w);
        s.height = exact_kernel::Dimension::Points(h);
        s.mask.set(StyleId::Width);
        s.mask.set(StyleId::Height);
        s
    };
    let mut ops = vec![Op::CreateView {
        id: 1,
        node_type: NodeType::View,
    }];
    // View 2 warms 384x128 as WIC_STREAMED_SRGB8; view 3 reveals at exact 384x128;
    // view 4 reveals smaller at 256x86 (covered by 384x128 within 2.5x area).
    for (id, w, h) in [
        (2u32, 320.0f32, 106.0f32),
        (3u32, 320.0f32, 106.0f32),
        (4u32, 200.0f32, 66.0f32),
    ] {
        ops.push(Op::CreateView {
            id,
            node_type: NodeType::Image,
        });
        ops.push(Op::SetProp {
            id,
            prop: PropId::ImageSource,
            value: "photo.jpg".into(),
        });
        ops.push(Op::SetProp {
            id,
            prop: PropId::Decoding,
            value: "sync".into(),
        });
        ops.push(Op::SetStyle {
            id,
            patch: Box::new(box_style(w, h)),
        });
    }
    ops.push(Op::SetChildren {
        id: 1,
        children: vec![2, 3, 4],
    });
    ops.push(Op::AttachRoot { id: 1 });
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, exact_kernel::Offer::definite(400., 400.))
        .unwrap();

    let gate = Gate::new();
    let workers = Workers::isolated(gate.clone());
    let mut images = Images::make(
        assets_from(move |_| jpeg.clone()),
        Backend::for_workers_local(&workers),
    );
    // Hold enough budget so view 2 parks under DCT and falls back to WIC_STREAMED_SRGB8.
    let pin_bytes = images.backend.session.budget() - streamed.peak_bytes();
    let pin = images
        .backend
        .session
        .reserve_allocation(pin_bytes)
        .unwrap()
        .commit(pin_bytes)
        .unwrap();
    images.sync_visible(&k, &[2], 1.0, |_| true);
    while images.backend.prepare() {}
    images.poll();
    assert!(gate.next_decode().is_none());
    images.poll();
    assert!(deliver_gate(&gate));
    images.poll();
    assert_eq!(
        (images.bitmaps[&2].width(), images.bitmaps[&2].height()),
        (384, 128)
    );
    assert_eq!(
        images.views[&2].requested_demand.unwrap().key.variant,
        variant::WIC_STREAMED_SRGB8
    );
    // Release the pin so reveal plans under the full session budget (preferring SRGB8).
    drop(pin);

    let smaller = DecodePlan::new(header, (256, 86)).unwrap();
    assert_eq!(smaller.storage(), variant::SRGB8);
    let source_id = images.views[&2].source_id.as_ref().unwrap().id;
    let (adopted, covered) = sizing::share_covering(
        &images.backend.session,
        source_id,
        images.generation,
        header,
        smaller,
        images.backend.session.budget(),
    );
    assert!(covered);
    assert_eq!(adopted.storage(), variant::WIC_STREAMED_SRGB8);
    assert_eq!((adopted.pixels.width, adopted.pixels.height), (384, 128));

    images.frame_submitted();
    let walk = crate::paint::reveal_walk::RevealWalk {
        pictures: vec![
            crate::paint::reveal_walk::VisiblePicture {
                id: 3,
                rect: (0., 0., 320., 106.),
                clip: None,
                on_screen: true,
                rank: 3,
                zoom: 1.0,
                on_pixel_grid: true,
                decoding_sync: true,
                depends_on_natural_size: false,
            },
            crate::paint::reveal_walk::VisiblePicture {
                id: 4,
                rect: (0., 120., 200., 66.),
                clip: None,
                on_screen: true,
                rank: 4,
                zoom: 1.0,
                on_pixel_grid: true,
                decoding_sync: true,
                depends_on_natural_size: false,
            },
        ],
        walk_us: 5.0,
    };
    images.begin_reveal(RevealCause::Key);
    let _ = images.prepare_reveal_before_paint(&k, &walk, 1.0, false, false, false);
    assert!(
        gate.next_decode().is_none(),
        "reveal must share the resident WIC_STREAMED_SRGB8 picture without queueing a DCT decode"
    );
    for id in [3u32, 4u32] {
        assert_eq!(
            (images.bitmaps[&id].width(), images.bitmaps[&id].height()),
            (384, 128)
        );
        assert_eq!(
            images.views[&id].requested_demand.unwrap().key.variant,
            variant::WIC_STREAMED_SRGB8
        );
    }
}

#[test]
fn presenter_frame_deadline_clamps_reveal_allowance_and_clears_after_frame() {
    let pic_a = data_png(16, 16);
    let pic_b = data_png(20, 20);
    let source = format!(
        r#"component App
  state step = 0
  action first
    step = 1
  action second
    step = 2
  view
    column width=300 height=300
      button "First" press=first testId="first" width=100 height=40
      button "Second" press=second testId="second" width=100 height=40
      box display=(step == 1 ? "flex" : "none") width=100 height=100
        image "{pic_a}" decoding="sync" width=32 height=32 testId="pic-a"
      box display=(step == 2 ? "flex" : "none") width=100 height=100
        image "{pic_b}" decoding="sync" width=32 height=32 testId="pic-b"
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

    // Swap in a gated worker backend so reveal waits run deterministically to their deadline.
    let workers = Workers::isolated(Gate::with_limits(1, exact_raster::DELIVERY_CELLS));
    *p.images_mut() = Images::make(
        Assets::embedded(PathBuf::new()),
        Backend::for_workers_local(&workers),
    );

    // First frame sets `first_visible_frame_painted` without waiting.
    let _ = p.frame();
    assert_eq!(p.images().reveal.waits, 0);

    // Reveal 1: frame deadline is 1 ms away (< 4 ms REVEAL_WAIT_LIMIT_MS).
    let start = Instant::now();
    let near_deadline = start + Duration::from_millis(1);
    p.images_mut().reveal.clock = Some(start);
    let first_btn = find_id(&p, "first");
    p.tap(first_btn).unwrap();
    p.set_frame_deadline(Some(near_deadline));
    let _ = p.frame();
    assert_eq!(
        p.images().reveal.clock,
        Some(near_deadline),
        "reveal wait must stop at the 1 ms frame deadline instead of the 4 ms limit"
    );
    assert_eq!(p.images().reveal.waits, 1);
    assert!(
        p.images()
            .reveal
            .misses
            .iter()
            .any(|(_, r)| r == "deadline"),
        "expected deadline miss; misses={:?}",
        p.images().reveal.misses
    );
    assert!(
        p.images().reveal.frame_deadline.is_none(),
        "frame submission must clear the frame deadline"
    );

    // Reveal 2: frame deadline has already passed -> allowance spent, zero wait.
    let start2 = near_deadline + Duration::from_millis(10);
    p.images_mut().reveal.clock = Some(start2);
    p.images_mut().reveal.misses.clear();
    let second_btn = find_id(&p, "second");
    p.tap(second_btn).unwrap();
    p.set_frame_deadline(Some(start2));
    let _ = p.frame();
    assert_eq!(
        p.images().reveal.clock,
        Some(start2),
        "an elapsed frame deadline must not wait"
    );
    assert_eq!(p.images().reveal.waits, 1);
    assert!(
        p.images()
            .reveal
            .misses
            .iter()
            .any(|(_, r)| r == "allowance spent"),
        "expected allowance spent miss; misses={:?}",
        p.images().reveal.misses
    );
    assert!(p.images().reveal.frame_deadline.is_none());
}

#[test]
fn deadline_from_monotonic_ns_maps_unset_future_and_elapsed_timestamps() {
    let now = Instant::now();
    assert_eq!(Images::deadline_from_monotonic_ns(0, 1_000, now), None);
    assert_eq!(Images::deadline_from_monotonic_ns(-5, 1_000, now), None);
    assert_eq!(
        Images::deadline_from_monotonic_ns(1_000 + 2_500_000, 1_000, now),
        Some(now + Duration::from_nanos(2_500_000))
    );
    assert_eq!(
        Images::deadline_from_monotonic_ns(1_000, 1_000, now),
        Some(now)
    );
    let past = Images::deadline_from_monotonic_ns(500, 1_000, now).unwrap();
    assert!(past <= now);
}
