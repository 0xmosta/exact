use super::*;
use std::io::Write;
use std::time::Duration;

const APP: &str = r#"component App
  state zoom = 1
  action zoomTo(value: number)
    zoom = value
  view
    column
      scroll testId="port" width=300 height=300 -exact-min-zoom=0.25 -exact-max-zoom=4 scrollZoom=zoom
        image "photo.png" testId="photo" width=200 height=200
      button "Four" testId="four" press=zoomTo(4)
      button "Two" testId="two" press=zoomTo(2)
      button "One" testId="one" press=zoomTo(1)
"#;

const INK: [u8; 4] = [20, 80, 160, 255];
const CENTRE: (f32, f32) = (150., 150.);

struct AssetsDir(PathBuf);

impl AssetsDir {
    fn new() -> Self {
        let token = getrandom::u64().unwrap();
        let root = std::env::temp_dir().join(format!("exact-zoom-picture-{token:x}"));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn png(&self, width: u32, height: u32) {
        let mut encoder = png::Encoder::new(
            std::fs::File::create(self.0.join("photo.png")).unwrap(),
            width,
            height,
        );
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        let row: Vec<_> = (0..width).flat_map(|_| INK).collect();
        let mut stream = writer.stream_writer().unwrap();
        for _ in 0..height {
            stream.write_all(&row).unwrap();
        }
        stream.finish().unwrap();
        writer.finish().unwrap();
    }

    fn boot(&self, source: &str, scale: f32) -> Presenter<()> {
        let (p, error) = Presenter::boot_with(
            &contract::compile(source).unwrap().encode(),
            (),
            (300., 400.),
            scale,
            self.0.clone(),
            PainterChoice::Cpu,
        )
        .unwrap();
        assert_eq!(error, None);
        p
    }
}

impl Drop for AssetsDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn named(p: &Presenter<()>, name: &str) -> ViewId {
    let k = p.host.kernel();
    k.node_by_key(k.find_by_test_id(name)[0]).unwrap().id
}

fn write_zoom(p: &mut Presenter<()>, button: &str) {
    let id = named(p, button);
    assert_eq!(p.host.dispatch_at(id, Event::Press, p.host.now()), None);
    assert_eq!(p.after_commit(), None);
}

fn size(p: &Presenter<()>) -> (u32, u32) {
    let bitmap = &p.images.bitmaps[&named(p, "photo")];
    (bitmap.width(), bitmap.height())
}

fn wait_for_picture(p: &mut Presenter<()>, expected: (u32, u32)) {
    if p.dirty() {
        p.frame();
    }
    p.wait_images(Duration::from_secs(30));
    assert!(!p.images.pending());
    assert_eq!(size(p), expected);
}

fn paint_picture(p: &mut Presenter<()>) {
    let frame = p.frame();
    let sample = frame
        .pixel(CENTRE.0 as u32, CENTRE.1 as u32)
        .unwrap()
        .demultiply();
    assert_eq!(
        [sample.red(), sample.green(), sample.blue(), sample.alpha()],
        INK
    );
}

fn paint_held(p: &mut Presenter<()>, side: u32, cancelled: u64) {
    paint_picture(p);
    assert_eq!(size(p), (side, side));
    assert_eq!(p.images.stats().cancelled, cancelled);
    assert!(!p.images.pending());
}

fn paint_rest(p: &mut Presenter<()>, side: u32, cancelled: u64) {
    assert!(p.dirty(), "a resting zoom owes a paint");
    paint_picture(p);
    wait_for_picture(p, (side, side));
    paint_picture(p);
    assert_eq!(p.images.stats().cancelled, cancelled);
}

#[test]
fn instant_zoom_writes_follow_raster_size_buckets() {
    let assets = AssetsDir::new();
    assets.png(2000, 2000);
    let mut p = assets.boot(APP, 1.);
    wait_for_picture(&mut p, (256, 256));
    for (button, side, drawn) in [("two", 512, 400.), ("four", 896, 800.)] {
        write_zoom(&mut p, button);
        wait_for_picture(&mut p, (side, side));
        let photo = named(&p, "photo");
        assert_eq!(p.rect_of(photo).unwrap().2, drawn);
    }
}

#[test]
fn a_zoom_at_boot_obeys_the_raster_size_caps() {
    let assets = AssetsDir::new();
    let zoomed = APP.replace("state zoom = 1", "state zoom = 4");
    assets.png(600, 600);
    let mut p = assets.boot(&zoomed, 1.);
    wait_for_picture(&mut p, (600, 600));
    assert_eq!(p.images.stats().cancelled, 0);
    drop(p);

    assets.png(2304, 1152);
    let wider = zoomed.replace("width=200 height=200", "width=600 height=300");
    let mut p = assets.boot(&wider, 1.);
    wait_for_picture(&mut p, (2048, 1024));
    assert_eq!(p.images.stats().cancelled, 0);
}

#[test]
fn a_zoom_below_one_uses_the_layout_box_for_scale_down() {
    let assets = AssetsDir::new();
    assets.png(240, 240);
    let source = APP.replace("state zoom = 1", "state zoom = 0.25").replace(
        "width=200 height=200",
        "width=400 height=400 object-fit=\"scale-down\"",
    );
    let mut p = assets.boot(&source, 2.);
    wait_for_picture(&mut p, (128, 128));
}

#[test]
fn nested_resting_zooms_multiply() {
    let assets = AssetsDir::new();
    assets.png(2000, 2000);
    let source = APP.replace("state zoom = 1", "state zoom = 2").replace(
        "        image",
        "        scroll width=200 height=200 -exact-max-zoom=4 scrollZoom=1.5\n          image",
    );
    let mut p = assets.boot(&source, 1.);
    wait_for_picture(&mut p, (640, 640));
    let photo = named(&p, "photo");
    assert_eq!(p.rect_of(photo).unwrap().2, 600.);
}

#[test]
fn a_fixed_picture_escapes_its_scrollers_zoom() {
    let assets = AssetsDir::new();
    assets.png(600, 600);
    let source = APP.replace("state zoom = 1", "state zoom = 4").replace(
        "width=200 height=200",
        "width=200 height=200 position=\"fixed\" top=0 left=0",
    );
    let mut p = assets.boot(&source, 1.);
    wait_for_picture(&mut p, (256, 256));
    let photo = named(&p, "photo");
    assert_eq!(p.rect_of(photo), Some((0., 0., 200., 200.)));
}

#[test]
fn a_picture_in_a_dialog_escapes_its_scrollers_zoom() {
    let assets = AssetsDir::new();
    assets.png(600, 600);
    let source = APP.replace("state zoom = 1", "state zoom = 4").replace(
        "        image \"photo.png\" testId=\"photo\" width=200 height=200",
        r#"        column
          box width=300 height=300
          dialog id="panel" testId="panel" width=200 height=200 padding=0
            image "photo.png" testId="photo" width=200 height=200"#,
    );
    let mut p = assets.boot(&source, 1.);
    p.serve_overlays();
    let panel = named(&p, "panel");
    let key = p.host.kernel().node(panel).unwrap().key;
    assert!(p.alert_present(Some(key), "panel", None, None, true, 0.));
    wait_for_picture(&mut p, (256, 256));
    let photo = named(&p, "photo");
    assert_eq!(p.rect_of(photo).unwrap().2, 200.);
    assert_eq!(
        p.zooms
            .picture_zoom(p.host.kernel(), &p.brush.alerts, photo),
        1.
    );
}

#[test]
fn a_pinch_keeps_the_picture_until_rest_and_obeys_hysteresis_on_the_way_out() {
    let assets = AssetsDir::new();
    assets.png(2000, 2000);
    let mut p = assets.boot(APP, 1.);
    wait_for_picture(&mut p, (256, 256));
    paint_picture(&mut p);
    let port = named(&p, "port");
    let cancelled = p.images.stats().cancelled;

    p.zoom_pinch_began(port);
    for factor in [2., 2.] {
        p.zoom_pinched(port, factor, CENTRE, CENTRE);
        paint_held(&mut p, 256, cancelled);
    }
    assert_eq!(p.reported_zoom(port), 4.);
    let (decoded, decoding) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel();
    let held = std::sync::Mutex::new(held);
    p.images.observe_decode(move |bitmap| {
        if bitmap.width() == 896 && decoded.send(()).is_ok() {
            let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(30));
        }
    });
    p.zoom_pinch_ended(port);
    assert!(p.dirty(), "a resting pinch owes a paint");
    paint_picture(&mut p);
    decoding.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(p.images.pending());
    paint_picture(&mut p);
    assert_eq!(size(&p), (256, 256));
    release.send(()).unwrap();
    wait_for_picture(&mut p, (896, 896));
    paint_picture(&mut p);
    assert_eq!(p.images.stats().cancelled, cancelled + 1);

    for (rest, side, requests) in [(2., 896, 1), (1., 256, 2)] {
        p.zoom_pinch_began(port);
        p.zoom_pinched(port, 0.5, CENTRE, CENTRE);
        assert_eq!(p.reported_zoom(port), rest);
        paint_held(&mut p, 896, cancelled + 1);
        p.zoom_pinch_ended(port);
        paint_rest(&mut p, side, cancelled + requests);
    }

    p.zoom_pinch_began(port);
    for factor in [4., 0.25] {
        p.zoom_pinched(port, factor, CENTRE, CENTRE);
        paint_held(&mut p, 256, cancelled + 2);
    }
    p.zoom_pinch_ended(port);
    paint_held(&mut p, 256, cancelled + 2);
}

#[test]
fn wheel_zoom_replaces_the_picture_at_the_last_ticks_deadline() {
    let assets = AssetsDir::new();
    assets.png(2000, 2000);
    let mut p = assets.boot(APP, 1.);
    wait_for_picture(&mut p, (256, 256));
    paint_picture(&mut p);
    let cancelled = p.images.stats().cancelled;
    let wall = std::rc::Rc::new(std::cell::Cell::new(0.));
    let sample = wall.clone();
    p.set_live_clock(Some(std::rc::Rc::new(move || sample.get())));
    for (at, dy) in [(100., -70.), (200., -100.)] {
        wall.set(at);
        assert!(p.wheel_zoom(CENTRE.0, CENTRE.1, dy));
        paint_held(&mut p, 256, cancelled);
        assert_eq!(p.wheel_zoom_due(), Some(at + WHEEL_QUIET_MS));
    }
    let port = named(&p, "port");
    assert_eq!(p.reported_zoom(port), 4.);
    wall.set(349.);
    assert_eq!(p.advance(349.), None);
    paint_held(&mut p, 256, cancelled);
    assert_eq!(p.wake_due_ms(), Some(350.));
    wall.set(350.);
    assert_eq!(p.pump(349.), None);
    assert_eq!(p.host.now(), 349.);
    assert_eq!(p.wheel_zoom_due(), None);
    paint_rest(&mut p, 896, cancelled + 1);
    assert!(p.wake_due_ms().is_none_or(|due| due > 350.));
}

#[test]
fn agent_clock_settle_waits_for_a_wheel_zoom() {
    let plan = crate::test_plan(
        "component App\n  view\n    scroll testId=\"port\" width=300 height=300 -exact-max-zoom=4\n      box width=200 height=200\n",
    );
    let (mut p, error) = Presenter::boot_with(
        &plan,
        (),
        (300., 400.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert_eq!(error, None);
    let port = named(&p, "port");
    let tap = format!(r#"{{"op":"tap","id":{port},"wheel":[0,-100],"modifiers":"Control"}}"#);
    let reply: serde_json::Value =
        serde_json::from_str(&crate::agent::handle(&mut p, &tap)).unwrap();
    assert_eq!(reply["tapped"], port, "{reply}");
    assert_eq!(p.wheel_zoom_due(), Some(WHEEL_QUIET_MS));
    let reply = crate::agent::handle(&mut p, r#"{"op":"clock","settle":true}"#);
    let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["settled"], true, "{reply}");
    assert_eq!(reply["clock"].as_f64(), Some(WHEEL_QUIET_MS), "{reply}");
    assert_eq!(p.wheel_zoom_due(), None);
}

#[test]
fn a_scroll_handlers_zoom_write_keeps_the_picture_until_the_wheel_rests() {
    let assets = AssetsDir::new();
    assets.png(2000, 2000);
    let source = APP
        .replace(
            "  view\n",
            "  action scrolled(x: number, y: number, e: ScrollEvent)\n    if e.scrollZoom == 2\n      zoom = 3\n  view\n",
        )
        .replace("scrollZoom=zoom", "scrollZoom=zoom scroll=scrolled");
    let mut p = assets.boot(&source, 1.);
    wait_for_picture(&mut p, (256, 256));
    let photo = named(&p, "photo");
    let original = p.images.bitmaps[&photo].clone();
    let port = named(&p, "port");
    let cancelled = p.images.stats().cancelled;
    p.hold_modifier("ControlLeft", true);
    for zoom in [3., 4.] {
        p.wheel_at(CENTRE.0, CENTRE.1, 0., -100. * 2f32.ln());
        assert_eq!(p.host.now(), 0.);
        assert_eq!(p.reported_zoom(port), zoom);
        assert_eq!(p.wheel_zoom_due(), Some(WHEEL_QUIET_MS));
        paint_held(&mut p, 256, cancelled);
        assert!(std::sync::Arc::ptr_eq(&p.images.bitmaps[&photo], &original));
    }
    p.hold_modifier("ControlLeft", false);
    assert_eq!(p.advance(WHEEL_QUIET_MS - 1.), None);
    paint_held(&mut p, 256, cancelled);
    assert!(std::sync::Arc::ptr_eq(&p.images.bitmaps[&photo], &original));
    assert_eq!(p.advance(WHEEL_QUIET_MS), None);
    assert_eq!(p.wheel_zoom_due(), None);
    paint_rest(&mut p, 896, cancelled + 1);
}

#[test]
fn an_animated_zoom_write_replaces_the_picture_only_on_its_final_frame() {
    let assets = AssetsDir::new();
    assets.png(2000, 2000);
    let source = APP.replace(
        "scrollZoom=zoom",
        "scrollZoom=zoom scroll-behavior=\"smooth\"",
    );
    let mut p = assets.boot(&source, 1.);
    wait_for_picture(&mut p, (256, 256));
    paint_picture(&mut p);
    p.set_live_clock(Some(std::rc::Rc::new(|| 0.)));
    let port = named(&p, "port");
    let cancelled = p.images.stats().cancelled;
    write_zoom(&mut p, "four");
    for now in [0., 75., 150., 225., ZOOM_MS - 1.] {
        p.tick(now);
        assert!(p.zooms_moving());
        paint_held(&mut p, 256, cancelled);
    }
    p.tick(ZOOM_MS);
    assert!(!p.zooms_moving());
    assert_eq!(p.reported_zoom(port), 4.);
    paint_rest(&mut p, 896, cancelled + 1);
}

/// Mounts under a live clock so the first authored zoom starts an animation.
#[test]
fn a_scroller_mounting_with_smooth_zoom_decodes_its_picture_once() {
    let assets = AssetsDir::new();
    assets.png(2000, 2000);
    let source = r#"component App
  state shown = false
  action mount
    shown = true
  view
    column
      if shown
        scroll testId="port" width=300 height=300 -exact-max-zoom=4 scrollZoom=4 scroll-behavior="smooth"
          image "photo.png" testId="photo" width=200 height=200
      button "Mount" testId="mount" press=mount
"#;
    let mut p = assets.boot(source, 1.);
    let (decoded, decodes) = std::sync::mpsc::channel();
    p.images.observe_decode(move |bitmap| {
        decoded.send((bitmap.width(), bitmap.height())).unwrap();
    });
    p.set_live_clock(Some(std::rc::Rc::new(|| 0.)));
    write_zoom(&mut p, "mount");
    let port = named(&p, "port");
    assert!(p.zooms_moving());
    assert_eq!(p.reported_zoom(port), 1.);
    wait_for_picture(&mut p, (896, 896));
    for now in [0., 75., 150., 225., ZOOM_MS - 1.] {
        p.tick(now);
        assert!(p.zooms_moving());
        paint_held(&mut p, 896, 0);
    }
    p.tick(ZOOM_MS);
    assert!(!p.zooms_moving());
    assert_eq!(p.reported_zoom(port), 4.);
    paint_held(&mut p, 896, 0);
    assert_eq!(decodes.try_iter().collect::<Vec<_>>(), [(896, 896)]);
}

#[test]
fn a_zoomed_svg_resolves_at_its_layout_size_and_paints_at_the_zoomed_size() {
    let assets = AssetsDir::new();
    std::fs::write(
        assets.0.join("photo.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
          <rect width="100" height="200" fill="#ff0000"/>
          <rect x="100" width="100" height="200" fill="#0000ff"/>
        </svg>"##,
    )
    .unwrap();
    let mut p = assets.boot(&APP.replace("photo.png", "photo.svg"), 1.);
    wait_for_picture(&mut p, (200, 200));
    write_zoom(&mut p, "four");
    wait_for_picture(&mut p, (800, 800));
    let frame = p.frame();
    let pixel = |x| {
        let c = frame.pixel(x, 150).unwrap().demultiply();
        [c.red(), c.green(), c.blue()]
    };
    assert_eq!(pixel(75), [255, 0, 0]);
    assert_eq!(pixel(225), [0, 0, 255]);
}

#[test]
fn a_capped_zoomed_svg_paints_both_halves_of_its_css_viewport() {
    let assets = AssetsDir::new();
    std::fs::write(
        assets.0.join("photo.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="800">
          <rect width="400" height="800" fill="#ff0000"/>
          <rect x="400" width="400" height="800" fill="#0000ff"/>
        </svg>"##,
    )
    .unwrap();
    let source = APP
        .replace("photo.png", "photo.svg")
        .replace("width=200 height=200", "width=800 height=800");
    let mut p = assets.boot(&source, 1.);
    wait_for_picture(&mut p, (800, 800));
    // At 1× pan to the middle of the picture, where the 4× write keeps it.
    let port = named(&p, "port");
    p.wheel(port, 250., 250.).unwrap();
    write_zoom(&mut p, "four");
    wait_for_picture(&mut p, (1600, 1600));
    let frame = p.frame();
    for (x, expected) in [(75, [255, 0, 0]), (225, [0, 0, 255])] {
        let c = frame.pixel(x, 150).unwrap().demultiply();
        assert_eq!([c.red(), c.green(), c.blue()], expected);
    }
}
