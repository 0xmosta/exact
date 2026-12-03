use super::*;
use exact_runner::{DataError, Value};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn desktop_presenter<D: DataSource>(source: &str, data: D) -> Presenter<D> {
    let plan = contract::compile(source).unwrap().encode();
    desktop_plan(&plan, data)
}

fn desktop_plan<D: DataSource>(plan: &[u8], data: D) -> Presenter<D> {
    let (mut presenter, warning) = Presenter::boot_with(
        plan,
        data,
        (320.0, 240.0),
        1.0,
        std::path::PathBuf::new(),
        exact_painted::presenter::PainterChoice::Cpu,
    )
    .unwrap();
    assert_eq!(warning, None);
    presenter.presents_pictures(true);
    assert_eq!(apply_initial_desktop_page(&mut presenter), None);
    presenter
}

const LAUNCH_DOCUMENT: &str = r#"component App
  state focused = "before focus"
  state opened = ""
  action onFocus
    focused = "after focus"
  action moveFocus
    focus("editor")
  action open(path: string)
    opened = focused
  task idle mount
    after(10, moveFocus, wait=idle)
  view
    column
      input testId="open-file" change=open
      input id="editor" focus=onFocus
      text opened testId="opened"
"#;

fn hidden_with_launch_document<D: DataSource>(
    source: &str,
    data: D,
) -> (Presenter<D>, Rc<Cell<f64>>) {
    let mut presenter = desktop_presenter(source, data);
    let wall_ms = hide_before_first_paint(&mut presenter, 9.0, Some("launch.md"));
    (presenter, wall_ms)
}

fn hide_before_first_paint<D: DataSource>(
    presenter: &mut Presenter<D>,
    hide_ms: f64,
    document: Option<&str>,
) -> Rc<Cell<f64>> {
    let wall_ms = Rc::new(Cell::new(0.0));
    let clock = wall_ms.clone();
    presenter.set_live_clock(Some(Rc::new(move || clock.get())));
    assert_eq!(presenter.data_state(), 0);
    if let Some(path) = document {
        presenter.open_document_when_active(path.into());
    }
    wall_ms.set(hide_ms);
    assert_eq!(apply_hide_page(presenter), None);
    assert!(!presenter.first_pixel_told());
    wall_ms
}

fn opened<D: DataSource>(presenter: &Presenter<D>) -> Option<&str> {
    presenter
        .host()
        .runner()
        .slot("opened")
        .and_then(Value::as_str)
}

fn timer_arms_change(action: &str) -> String {
    LAUNCH_DOCUMENT.replace(
        "  task idle mount\n    after(10, moveFocus, wait=idle)",
        &format!(
            "  state armed = false
  action arm
    armed = true
  task start mount
    after(10, arm)
  task next when armed key=armed
    change({action})"
        ),
    )
}

#[test]
fn hidden_first_paint_dispatches_idle_commands_before_opening_the_launch_document() {
    let (mut presenter, wall_ms) = hidden_with_launch_document(LAUNCH_DOCUMENT, ());
    assert!(!presenter.host().runner().waits().idle.held);
    wall_ms.set(10.0);
    assert_eq!(
        desktop_turn(&mut presenter, wall_ms.get(), true, || ()),
        None
    );
    assert_eq!(opened(&presenter), Some("after focus"));
}

#[test]
fn hidden_first_paint_dispatches_frame_timer_commands_before_opening_the_launch_document() {
    let source = LAUNCH_DOCUMENT.replace("wait=idle", "wait=frame");
    let (mut presenter, wall_ms) = hidden_with_launch_document(&source, ());
    wall_ms.set(10.0);
    assert_eq!(
        desktop_turn(&mut presenter, wall_ms.get(), true, || ()),
        None
    );
    assert_eq!(opened(&presenter), Some("after focus"));
}

#[test]
fn hidden_launch_document_waits_for_idle_enabled_by_focus() {
    let source = LAUNCH_DOCUMENT
        .replace(
            "  task idle mount",
            "  state blocking = true
  action block
    focused = \"blocker fired\"
  action unblock
    blocking = false
  action focusBlocker
    focus(\"blocker\")
  task blocked when blocking
    after(20, block)
  task cancel mount
    after(10, focusBlocker)
  task idle mount",
        )
        .replace(
            "      input id=\"editor\"",
            "      input id=\"blocker\" focus=unblock\n      input id=\"editor\"",
        );
    let (mut presenter, wall_ms) = hidden_with_launch_document(&source, ());
    wall_ms.set(10.0);
    assert_eq!(desktop_turn(&mut presenter, 10.0, true, || ()), None);
    assert_eq!(opened(&presenter), Some("after focus"));
}

#[test]
fn hidden_launch_document_matches_delivery_one_turn_later() {
    // Generate in one order so the cases stay fixed regardless of thread order.
    let mut seed = 2660_u32;
    let mut draw = |bound| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % bound
    };
    let waits = ["", ", wait=frame", ", wait=idle"];
    let plans: Vec<_> = (0..32)
        .map(|_| {
            let act_ms = 6 + draw(7);
            let act_wait = waits[draw(3) as usize];
            let move_ms = 6 + draw(7);
            let move_wait = waits[draw(3) as usize];
            let block_ms = 14 + draw(12);
            let armed_timer =
                ["change(moveFocus)", "after(1, moveFocus, wait=frame)"][draw(2) as usize];
            let source = format!(
                r#"component App
  state trace = "start"
  state opened = ""
  state blocking = true
  state armed = false
  action unblock
    trace = trace + " U"
    blocking = false
    armed = true
  action act
    trace = trace + " A"
    focus("blocker")
  action moveFocus
    trace = trace + " M"
    focus("first")
  action redirect
    trace = trace + " R"
    focus("editor")
  action onFocus
    trace = trace + " F"
  action block
    trace = trace + " B"
  action open(path: string)
    opened = trace
  task actTimer mount
    after({act_ms}, act{act_wait})
  task moveTimer mount
    after({move_ms}, moveFocus{move_wait})
  task blocked when blocking
    after({block_ms}, block)
  task armedTimer when armed key=armed
    {armed_timer}
  view
    column
      input testId="open-file" change=open
      input id="blocker" focus=unblock
      input id="first" focus=redirect
      input id="editor" focus=onFocus
"#
            );
            let plan = contract::compile(&source).unwrap().encode();
            let times: Vec<_> = (0..64)
                .map(|_| {
                    let hide_ms = draw(13);
                    (hide_ms, hide_ms + draw(13))
                })
                .collect();
            (source, plan, times)
        })
        .collect();

    std::thread::scope(|scope| {
        for plans in plans.chunks(8) {
            scope.spawn(move || {
                for (source, plan, times) in plans {
                    for &(hide_ms, turn_ms) in times {
                        let (hide_ms, turn_ms) = (f64::from(hide_ms), f64::from(turn_ms));
                        let mut early = desktop_plan(plan, ());
                        let wall_ms =
                            hide_before_first_paint(&mut early, hide_ms, Some("launch.md"));
                        wall_ms.set(turn_ms);
                        let turn = (1..=4)
                            .find(|_| {
                                assert_eq!(desktop_turn(&mut early, turn_ms, true, || ()), None);
                                opened(&early) != Some("")
                            })
                            .expect("the launch document opens within four turns");

                        let mut late = desktop_plan(plan, ());
                        let wall_ms = hide_before_first_paint(&mut late, hide_ms, None);
                        wall_ms.set(turn_ms);
                        for _ in 0..=turn {
                            assert_eq!(desktop_turn(&mut late, turn_ms, true, || ()), None);
                        }
                        assert_eq!(late.data_state(), 1);
                        late.open_document_when_active("launch.md".into());
                        assert_eq!(
                            opened(&early),
                            opened(&late),
                            "hide at {hide_ms} ms, turn {turn} at {turn_ms} ms\n{source}",
                        );
                    }
                }
            });
        }
    });
}

#[test]
fn hidden_preload_completion_dispatches_idle_commands_before_opening_the_launch_document() {
    type Wake = Box<dyn FnOnce() + Send>;

    #[derive(Default)]
    struct LoadingData {
        preloaded: Rc<Cell<bool>>,
        wake: Rc<RefCell<Option<Wake>>>,
    }
    impl DataSource for LoadingData {
        fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(source.into()))
        }
        fn preload(&self) -> Result<bool, DataError> {
            Ok(self.preloaded.get())
        }
        fn when_preloaded(&self, wake: Wake) {
            *self.wake.borrow_mut() = Some(wake);
        }
    }

    let data = LoadingData::default();
    let (preloaded, wake) = (data.preloaded.clone(), data.wake.clone());
    let (mut presenter, wall_ms) = hidden_with_launch_document(LAUNCH_DOCUMENT, data);
    wall_ms.set(10.0);
    presenter.timer_observation(false, false, true);
    assert_eq!(
        desktop_turn(&mut presenter, wall_ms.get(), true, LoadingData::default),
        None
    );
    assert!(presenter.first_pixel_told());
    assert!(presenter.last_frame_succeeded());
    assert!(presenter.data_activating());
    assert!(presenter.host().runner().waits().idle.held);
    assert_eq!(opened(&presenter), Some(""));

    preloaded.set(true);
    wake.borrow_mut().take().expect("preload wake registered")();
    presenter.timer_observation(false, false, false);
    assert_eq!(
        desktop_turn(&mut presenter, wall_ms.get(), true, LoadingData::default),
        None
    );
    assert_eq!(opened(&presenter), Some("after focus"));
}

#[test]
fn hidden_launch_document_waits_for_a_change_action_armed_by_a_due_timer() {
    let source = timer_arms_change("moveFocus");
    let (mut presenter, wall_ms) = hidden_with_launch_document(&source, ());
    wall_ms.set(10.0);
    assert_eq!(presenter.host().runner().timer_due_ms(), Some(10.0));
    assert_eq!(desktop_turn(&mut presenter, 10.0, true, || ()), None);
    assert_eq!(opened(&presenter), Some("after focus"));
}

#[test]
fn hidden_launch_document_waits_for_focus_redirected_by_an_idle_timer() {
    let source = LAUNCH_DOCUMENT
        .replace(
            "  action moveFocus\n    focus(\"editor\")",
            "  action redirect
    focus(\"editor\")
  action moveFocus
    focus(\"first\")",
        )
        .replace(
            "      input id=\"editor\"",
            "      input id=\"first\" focus=redirect\n      input id=\"editor\"",
        );
    let (mut presenter, wall_ms) = hidden_with_launch_document(&source, ());
    wall_ms.set(10.0);
    assert_eq!(desktop_turn(&mut presenter, 10.0, true, || ()), None);
    assert_eq!(opened(&presenter), Some("after focus"));
}

#[test]
fn hidden_launch_document_waits_after_the_command_drain_reaches_its_bound() {
    let source = LAUNCH_DOCUMENT
        .replace(
            "  action moveFocus\n    focus(\"editor\")",
            "  state moves = 0
  action first
    moves = moves + 1
    if moves < 17
      focus(\"second\")
    else
      focus(\"editor\")
  action second
    moves = moves + 1
    focus(\"first\")
  action moveFocus
    focus(\"first\")",
        )
        .replace(
            "      input id=\"editor\"",
            "      input id=\"first\" focus=first
      input id=\"second\" focus=second
      input id=\"editor\"",
        );
    let (mut presenter, wall_ms) = hidden_with_launch_document(&source, ());
    wall_ms.set(10.0);
    assert_eq!(desktop_turn(&mut presenter, 10.0, true, || ()), None);
    assert!(!presenter.first_pixel_told());
    assert_eq!(
        presenter.host().runner().slot("moves"),
        Some(&Value::Number(16.0))
    );
    assert_eq!(opened(&presenter), Some(""));
    assert_eq!(presenter.host().runner().timer_due_ms(), None);
    let fd = presenter.executor_fd();
    assert!(crate::event_loop::poll(&[fd], fd, 0).expect("poll deferred turn wake"));

    assert_eq!(desktop_turn(&mut presenter, 10.0, true, || ()), None);
    assert_eq!(opened(&presenter), Some("after focus"));
}

#[test]
fn active_hidden_window_does_not_draw_for_a_held_update() {
    use exact_runner::{exact_canvas::Context2d, DrawReply, DrawRequest, Drawn};

    #[derive(Default)]
    struct CanvasData {
        draws: usize,
    }
    impl DataSource for CanvasData {
        fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(source.into()))
        }
        fn canvas_surfaces(&self) -> Vec<(String, usize)> {
            vec![("ink".into(), 0)]
        }
        fn draw(&mut self, _: &DrawRequest<'_>, _: &Context2d) -> Drawn {
            self.draws += 1;
            Drawn::Now(DrawReply {
                wants_frame: true,
                ..Default::default()
            })
        }
    }

    let mut presenter = desktop_presenter(
        r#"component App
  action apply
    deliveryActivate()
  task update mount
    after(10, apply)
  view
    column deliveryHold=true
      canvas surface=ink() width=80 height=80
"#,
        CanvasData::default(),
    );
    let wall_ms = Rc::new(Cell::new(0.0));
    let clock = wall_ms.clone();
    presenter.set_live_clock(Some(Rc::new(move || clock.get())));
    let first = presenter.display_frame().expect("initial visible frame");
    assert!(presenter.display_complete(&first));
    assert_eq!(presenter.data_state(), 1);
    presenter.frame();
    assert!(presenter.host().canvas_wants_frame());
    assert!(presenter.host().runner().delivery_held());
    assert_eq!(apply_hide_page(&mut presenter), None);
    let shown_draws = presenter.host().runner().data_ref().draws;

    for now_ms in [10.0, 20.0, 30.0] {
        wall_ms.set(now_ms);
        assert_eq!(
            desktop_turn(&mut presenter, now_ms, true, CanvasData::default),
            None
        );
        assert!(presenter.delivery_pending());
    }
    assert_eq!(presenter.host().runner().data_ref().draws - shown_draws, 0);
}
