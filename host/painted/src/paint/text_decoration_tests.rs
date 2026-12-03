use crate::presenter::{PainterChoice, Presenter};

fn program(source: &str) -> Presenter<()> {
    let plan = contract::compile(source).unwrap();
    let (presenter, error) = Presenter::boot_with_fixture_fonts(
        &plan.encode(),
        (),
        (360.0, 240.0),
        1.0,
        std::path::PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    presenter
}

/// Counts pixels matching the target RGB channel predominance (non-white, non-black).
fn count_colored_pixels<F: Fn(u8, u8, u8) -> bool>(
    pixmap: &tiny_skia::Pixmap,
    y_range: std::ops::Range<u32>,
    pred: F,
) -> (usize, Option<(u32, u32)>) {
    let (w, h) = (pixmap.width(), pixmap.height());
    let data = pixmap.data();
    let mut count = 0;
    let mut min_y = u32::MAX;
    let mut max_y = 0;
    for y in y_range.start..y_range.end.min(h) {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let (r, g, b, a) = (data[i], data[i + 1], data[i + 2], data[i + 3]);
            if a > 40 && pred(r, g, b) {
                count += 1;
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    (count, (count > 0).then_some((min_y, max_y)))
}

#[test]
fn reproducer_2903_dotted_colored_thick_offset_underline_paints_at_offset() {
    let render = |offset: &str| {
        let src = format!(
            r##"
component App
  view
    column width="100%" padding=20 box-sizing="border-box" background-color="#ffffff"
      text "saved" font-size=28 color="#000000" text-decoration="underline dotted #2f6bff 2px" text-underline-offset={offset}
"##
        );
        let mut p = program(&src);
        p.frame().clone()
    };
    let near = render("\"0px\"");
    let far = render("6");
    let is_blue = |r: u8, g: u8, b: u8| b > 180 && r < 140 && b > g + 30;
    let (n_near, span_near) = count_colored_pixels(&near, 0..140, is_blue);
    let (n_far, span_far) = count_colored_pixels(&far, 0..140, is_blue);
    assert!(
        n_near > 20,
        "expected blue dotted underline at offset 0px, got {n_near}"
    );
    assert!(
        n_far > 20,
        "expected blue dotted underline at offset 6px, got {n_far}"
    );
    let (min_near, _) = span_near.unwrap();
    let (min_far, _) = span_far.unwrap();
    assert!(
        min_far >= min_near + 5,
        "text-underline-offset=6 must shift underline downward: near={min_near}, far={min_far}"
    );
}

#[test]
fn all_five_decoration_styles_produce_distinct_painted_rasters() {
    let render = |style: &str| {
        let src = format!(
            r##"
component App
  view
    column width="100%" padding=20 box-sizing="border-box" background-color="#ffffff"
      text "MMMMMMMM" font-size=28 color="#000000" text-decoration="underline {style} #e02020 3px" text-underline-offset="4px"
"##
        );
        let mut p = program(&src);
        p.frame().clone()
    };
    let is_red = |r: u8, g: u8, b: u8| r > 170 && g < 110 && b < 110;
    let styles = ["solid", "double", "dotted", "dashed", "wavy"];
    let mut rasters = Vec::new();
    for style in styles {
        let pixmap = render(style);
        let (count, span) = count_colored_pixels(&pixmap, 0..160, is_red);
        assert!(
            count > 40,
            "style `{style}` should paint visible red pixels, got {count}"
        );
        let (y0, y1) = span.unwrap();
        if style == "double" || style == "wavy" {
            assert!(
                y1 - y0 >= 6,
                "style `{style}` should span vertically beyond a single 3px bar: {y0}..={y1}"
            );
        }
        rasters.push((style, pixmap.data().to_vec()));
    }
    for i in 0..rasters.len() {
        for j in (i + 1)..rasters.len() {
            assert_ne!(
                rasters[i].1, rasters[j].1,
                "styles `{}` and `{}` must render distinctly",
                rasters[i].0, rasters[j].0
            );
        }
    }
}

#[test]
fn thickness_from_font_percent_and_out_of_flow_propagation_stop_behave_per_css() {
    let src = r##"
component App
  view
    column width="100%" padding=20 box-sizing="border-box" background-color="#ffffff" text-decoration="underline wavy #00a000 10%" font-size=30
      text "in-flow" color="#000000"
      text "out-of-flow" color="#000000" position="absolute" top=90 left=20
      button "atomic" color="#000000"
"##;
    let mut p = program(src);
    let pixmap = p.frame().clone();
    let is_green = |r: u8, g: u8, b: u8| g > 110 && r < 90 && b < 90;
    let (top_green, _) = count_colored_pixels(&pixmap, 0..85, is_green);
    let (abs_green, _) = count_colored_pixels(&pixmap, 85..150, is_green);
    assert!(
        top_green > 30,
        "in-flow child must inherit ancestor's green wavy decoration, got {top_green}"
    );
    assert_eq!(
        abs_green, 0,
        "out-of-flow child must not receive ancestor's decoration, got {abs_green}"
    );
}
