//! LLP 1057 §10.6 on Linux: a pan that began ends with one `panrelease`, its
//! velocity the contact tracker's; a tap releases nothing; a cancel at rest.
use super::super::*;

const SOURCE: &str = r#"component App
  state x = 0
  state vx = 0
  state vy = 0
  state releases = 0
  state presses = 0
  action moved(dx: number, dy: number)
    x = x + dx
  action released(sx: number, sy: number)
    vx = sx
    vy = sy
    releases = releases + 1
  action pressed
    presses = presses + 1
  view
    column width=400 height=500
      box testId="card" width=400 height=300 pan=moved panrelease=released press=pressed touch-action="none"
        text "drag me"
      text `${x} ${vx} ${vy} ${releases} ${presses}` testId="out"
"#;
fn boot(source: &str) -> Presenter<()> {
    let (p, error) = Presenter::boot_with(
        &crate::test_plan(source),
        (),
        (400., 500.),
        1.,
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/caltrain")),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    p
}
fn out(p: &Presenter<()>) -> Vec<f64> {
    let k = p.host.kernel();
    let id = k.node_by_key(k.find_by_test_id("out")[0]).unwrap().id;
    k.node(id)
        .unwrap()
        .props
        .str(PropId::Text)
        .unwrap()
        .split(' ')
        .map(|s| s.parse().unwrap())
        .collect()
}

#[test]
fn a_flick_releases_once_at_the_trackers_velocity() {
    let mut p = boot(SOURCE);
    assert!(p.pointer_down(100., 100., 0.).unwrap());
    for i in 1..=5 {
        p.pointer_move(100. + 20. * i as f32, 100., 16. * i as f64)
            .unwrap();
    }
    p.pointer_up(200., 100., 80.).unwrap();
    let [x, vx, vy, releases, presses] = out(&p)[..] else {
        panic!()
    };
    assert_eq!((x, releases, presses), (100., 1., 0.));
    assert!((vx - 1250.).abs() <= 1., "{vx}");
    assert_eq!(vy, 0.);
}

#[test]
fn a_tap_presses_and_releases_nothing() {
    let mut p = boot(SOURCE);
    assert!(p.pointer_down(100., 100., 0.).unwrap());
    p.pointer_move(102., 101., 10.).unwrap();
    p.pointer_up(102., 101., 20.).unwrap();
    assert_eq!(out(&p), vec![0., 0., 0., 0., 1.]);
}

#[test]
fn a_wheel_before_pan_recognition_preserves_the_press() {
    let mut p = boot(SOURCE);
    assert!(p.pointer_down(100., 100., 0.).unwrap());
    p.pointer_move(102., 101., 10.).unwrap();
    p.wheel_at(102., 101., 0., 40.);
    assert_eq!(out(&p), vec![0., 0., 0., 0., 0.]);
    p.pointer_up(102., 101., 20.).unwrap();
    assert_eq!(out(&p), vec![0., 0., 0., 0., 1.]);
}

#[test]
fn a_wheel_cancels_a_recognized_pan_with_one_release_at_rest() {
    let mut p = boot(SOURCE);
    assert!(p.pointer_down(100., 100., 0.).unwrap());
    p.pointer_move(150., 100., 16.).unwrap();
    p.pointer_move(200., 100., 32.).unwrap();
    p.wheel_at(200., 100., 0., 40.);
    assert_eq!(out(&p), vec![100., 0., 0., 1., 0.]);
    p.pointer_up(200., 100., 50.).unwrap();
    assert_eq!(out(&p), vec![100., 0., 0., 1., 0.]);
}

#[test]
fn a_cancelled_pan_releases_at_rest() {
    let mut p = boot(
        r#"component App
  state x = 0
  state origin = 0
  state drops = 0
  state releases = 0
  state releasedAt = 0
  state speed = 0
  action begin
    origin = x
  action moved(dx: number, dy: number)
    x = x + dx
  action rollback(e: PointerEvent)
    x = origin
  action drop
    drops = drops + 1
  action release(vx: number, vy: number)
    releasedAt = x
    speed = vx
    releases = releases + 1
  view
    column
      box width=400 height=300 pan=moved panrelease=release pointerdown=begin pointercancel=rollback pointerup=drop
      text `${x} ${releasedAt} ${speed} ${releases} ${drops}` testId="out"
"#,
    );
    assert!(p.pointer_down(100., 100., 0.).unwrap());
    p.pointer_move(150., 100., 16.).unwrap();
    p.pointer_move(200., 100., 32.).unwrap();
    p.pointer_cancel(40.).unwrap();
    assert_eq!(out(&p), vec![0., 0., 0., 1., 0.]);
    // A held contact that stops before lifting releases at rest too.
    assert!(p.pointer_down(100., 100., 100.).unwrap());
    p.pointer_move(160., 100., 116.).unwrap();
    p.pointer_up(160., 100., 500.).unwrap();
    assert_eq!(out(&p), vec![60., 60., 0., 2., 1.]);
}

#[test]
fn batched_pan_samples_release_at_the_velocity_every_move_gives() {
    const SOURCE: &str = r#"component App
  state x = 0
  state moves = 0
  state vx = 0
  state releases = 0
  action moved(dx: number, dy: number)
    x = x + dx
    moves = moves + 1
  action released(sx: number, sy: number)
    vx = sx
    releases = releases + 1
  view
    column width=400 height=500
      box testId="card" width=400 height=300 pan=moved panrelease=released touch-action="none"
      text `${x} ${moves} ${vx} ${releases}` testId="out"
"#;
    // Every 16 ms; the speed changes, so the release velocity depends on the points between the ends.
    let trace = [120., 140., 190., 270., 300., 310.];
    let release = |batched: bool| {
        let mut p = boot(SOURCE);
        assert!(p.pointer_down(100., 100., 0.).unwrap());
        // Before the pan is recognized, a sample is a full move: recognition needs it.
        if batched {
            assert!(!p.record_pan_sample(trace[0], 100., 16.));
        }
        p.pointer_move(trace[0], 100., 16.).unwrap();
        let last = trace.len() - 1;
        for (i, &x) in trace.iter().enumerate().take(last).skip(1) {
            let at = 16. * (i + 1) as f64;
            if batched {
                assert!(p.record_pan_sample(x, 100., at));
            } else {
                p.pointer_move(x, 100., at).unwrap();
            }
        }
        let at = 16. * (last + 1) as f64;
        p.pointer_move(trace[last], 100., at).unwrap();
        p.pointer_up(trace[last], 100., at).unwrap();
        let [x, moves, vx, releases] = out(&p)[..] else {
            panic!()
        };
        assert_eq!((x, releases), (210., 1.));
        (moves, vx)
    };
    let (moves, vx) = release(false);
    assert_eq!(moves, 6.);
    let (batched_moves, batched_vx) = release(true);
    assert_eq!(batched_moves, 2.);
    assert!((batched_vx - vx).abs() < 1e-6, "{batched_vx} vs {vx}");
}
