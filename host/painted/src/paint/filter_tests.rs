use super::island::{filter_island, fit_dimensions, FILTER_BUDGET};
use crate::canvas::{stream, FINISHED, IMAGE_DEF};
use crate::presenter::{PainterChoice, Presenter};
use exact_kernel::svg::filter::{Filter, Input, Op, Primitive};
use exact_runner::Event;
use std::path::PathBuf;
use tiny_skia::Transform;

fn canvas_image_defs() -> Vec<(u32, u32)> {
    let ops = FINISHED.with(|f| f.borrow_mut().take()).unwrap_or_default();
    let mut defs = Vec::new();
    let mut at = 0;
    while at < ops.len() {
        if ops[at] == IMAGE_DEF {
            defs.push((ops[at + 2], ops[at + 3]));
        }
        at = stream::end(&ops, at).expect("valid canvas op");
    }
    defs
}

fn find_by_test_id(p: &Presenter<()>, target: &str) -> exact_kernel::ViewId {
    let k = p.host().kernel();
    k.node_by_key(k.find_by_test_id(target)[0]).unwrap().id
}

#[test]
fn svg_filter_pixels_follow_inherited_color_and_appearance() {
    let app = r##"component App
  view
    svg width=100 height=100
      filter id="f"
        feFlood flood-color="light-dark(#ff0000, #ff00ff)"
      g color="light-dark(#ff0000, #ff00ff)"
        rect x=10 y=10 width=20 height=10 fill="blue" filter="drop-shadow(8px 8px 0px)"
        rect x=10 y=40 width=20 height=10 fill="blue" filter="drop-shadow(8px 8px 0px light-dark(#ff0000, #ff00ff))"
        rect x=60 y=10 width=20 height=10 filter="url(#f)"
"##;
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(app),
        (),
        (100.0, 100.0),
        1.0,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    for dark in [false, true, false] {
        p.set_system_scheme(dark);
        let frame = p.frame();
        let rgb = |x, y| {
            let c = frame.pixel(x, y).unwrap();
            (c.red(), c.green(), c.blue())
        };
        assert_eq!(rgb(15, 15), (0, 0, 255));
        let expected = if dark { (255, 0, 255) } else { (255, 0, 0) };
        for (x, y) in [(35, 25), (35, 55), (65, 15)] {
            assert_eq!(rgb(x, y), expected, "({x}, {y}), dark={dark}");
        }
    }
}

#[test]
fn svg_gallery_page_9_filter_islands_stay_bounded() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let gallery_dir = manifest.join("../../apps/svg-gallery");
    let source = std::fs::read_to_string(gallery_dir.join("app.contract")).unwrap();
    let plan = crate::test_plan(&source);

    for scale in [2.0f32, 3.0f32] {
        let (mut p, error) = Presenter::boot_with(
            &plan,
            (),
            (412.0, 915.0),
            scale,
            gallery_dir.clone(),
            PainterChoice::Canvas,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        p.frame();
        let _ = canvas_image_defs();

        let btn = find_by_test_id(&p, "page-9");
        p.host_mut().dispatch_at(btn, Event::Press, 100.0);
        p.frame();
        let defs = canvas_image_defs();
        assert!(
            !defs.is_empty(),
            "page-9 @ {scale}x should render filter and mask islands"
        );
        let max_px = defs
            .iter()
            .map(|&(w, h)| w as u64 * h as u64)
            .max()
            .unwrap_or(0);
        // Every tile on page 9 is 120×80 clipped; even at 3× with filter reach
        // margins, no single island should ever reach 1M pixels (~4 MiB RGBA8).
        assert!(
            max_px <= 1_000_000,
            "page-9 @ {scale}x emitted oversized island: max_px={max_px}, defs={defs:?}"
        );
    }
}

#[test]
fn fit_dimensions_bounds_sides_area_and_thin_slivers() {
    assert_eq!(fit_dimensions(0.0, 10.0, 4096, 1000), None);
    assert_eq!(fit_dimensions(f64::NAN, 10.0, 4096, 1000), None);
    assert_eq!(fit_dimensions(10.0, 10.0, 0, 1000), None);

    // Long thin sliver where clamping the short side up to 1 would exceed pixel_limit.
    let (w, h) = fit_dimensions(10_000.0, 0.2, 4096, 100).unwrap();
    assert_eq!((w, h), (100, 1));
    assert!(u64::from(w) * u64::from(h) <= 100);

    let (w, h) = fit_dimensions(0.2, 10_000.0, 4096, 100).unwrap();
    assert_eq!((w, h), (1, 100));
    assert!(u64::from(w) * u64::from(h) <= 100);
}

#[test]
fn filter_island_clips_to_visible_reach_and_respects_byte_budget() {
    let drop_shadow = Filter {
        region: (-2000.0, -2000.0, 4000.0, 4000.0),
        primitives: vec![Primitive {
            op: Op::DropShadow(2.0, 2.0, 2.0, 3.0, [0.0, 0.0, 0.0, 0.5]),
            inputs: [Input::SourceGraphic, Input::None],
            subregion: (-2000.0, -2000.0, 4000.0, 4000.0),
            linear: true,
        }],
    };
    let clipped = filter_island(
        &drop_shadow,
        Transform::identity(),
        3.0,
        Some((0.0, 0.0, 120.0, 80.0)),
        FILTER_BUDGET,
    )
    .unwrap();
    assert!(clipped.w < 500 && clipped.h < 400, "{clipped:?}");

    // Entirely outside the clip produces no island.
    assert_eq!(
        filter_island(
            &drop_shadow,
            Transform::identity(),
            3.0,
            Some((5000.0, 5000.0, 120.0, 80.0)),
            FILTER_BUDGET,
        ),
        None
    );

    // Unclipped huge region still stays within FILTER_BUDGET.
    let unclipped = filter_island(
        &drop_shadow,
        Transform::identity(),
        3.0,
        None,
        FILTER_BUDGET,
    )
    .unwrap();
    let per_px = exact_svg_raster::filter::working_bytes_per_pixel(&drop_shadow) as u64;
    assert!(
        u64::from(unclipped.w) * u64::from(unclipped.h) * per_px <= FILTER_BUDGET,
        "{unclipped:?} per_px={per_px}"
    );

    // Unbounded-reach filter (`feTile`) keeps its full user-space region and scales to budget.
    let tiled = Filter {
        region: (-2000.0, -2000.0, 4000.0, 4000.0),
        primitives: vec![Primitive {
            op: Op::Tile,
            inputs: [Input::SourceGraphic, Input::None],
            subregion: (-2000.0, -2000.0, 4000.0, 4000.0),
            linear: false,
        }],
    };
    let plan = filter_island(
        &tiled,
        Transform::identity(),
        3.0,
        Some((0.0, 0.0, 120.0, 80.0)),
        FILTER_BUDGET,
    )
    .unwrap();
    assert_eq!(plan.rect, tiled.region);
    let tile_per_px = exact_svg_raster::filter::working_bytes_per_pixel(&tiled) as u64;
    assert!(
        u64::from(plan.w) * u64::from(plan.h) * tile_per_px <= FILTER_BUDGET,
        "{plan:?} per_px={tile_per_px}"
    );
}
