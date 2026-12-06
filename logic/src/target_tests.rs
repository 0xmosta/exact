use super::*;
use exact_runner::exact_canvas::{Context2d, Frame};
use std::{cell::Cell, rc::Rc};

#[path = "../tests/fixtures/targets.rs"]
mod fixture;

pub(super) fn paint_request() -> DrawRequest<'static> {
    DrawRequest {
        canvas: 7,
        generation: 0,
        seq: 1,
        surface: "dot",
        args: &[],
        names: &[],
        args_json: "[]",
        frame: Frame::default(),
        current_color: None,
        rtl: false,
        p3: false,
    }
}

pub(super) fn draw_now(
    data: &mut impl DataSource,
    request: &DrawRequest<'_>,
    ctx: &Context2d,
) -> DrawReply {
    let Drawn::Now(reply) = data.draw(request, ctx) else {
        panic!("the draw should complete synchronously");
    };
    reply
}

fn compare_draws(module: &mut Swappable<fixture::Targets>) {
    let mut embedded = Swappable::off(fixture::Targets::default());
    let module_ctx = Context2d::new();
    let compare = |module: &mut Swappable<_>,
                   embedded: &mut Swappable<_>,
                   request: &DrawRequest<'_>,
                   ctx: &Context2d| {
        let reply = draw_now(module, request, &module_ctx);
        assert_eq!(reply, draw_now(embedded, request, ctx));
        assert!(reply.wants_frame && reply.error.is_none());
        assert!(!reply.lists.is_empty());
        reply.lists
    };
    let embedded_ctx = Context2d::new();
    let mut request = paint_request();
    let first = compare(module, &mut embedded, &request, &embedded_ctx);
    request.seq += 1;
    let second = compare(module, &mut embedded, &request, &embedded_ctx);
    assert_ne!(second, first);
    let mut other = DrawRequest {
        canvas: 8,
        ..paint_request()
    };
    let other_ctx = Context2d::new();
    compare(module, &mut embedded, &other, &other_ctx);
    let retired = [(request.canvas, request.generation)];
    module.canvases_retired(&retired);
    embedded.canvases_retired(&retired);
    other.seq += 1;
    compare(module, &mut embedded, &other, &other_ctx);
}

fn drive(data: &mut impl DataSource) {
    let mut store = Store::default();
    let args = [Value::str("http://127.0.0.1/fixture")];
    assert_eq!(
        data.query("read", &args).unwrap(),
        Value::str("bake placeholder")
    );
    let targets = [
        Target::Resource(0),
        Target::Resource(u32::MAX as usize),
        Target::Mutation(0),
        Target::Mutation(17),
        Target::Sent(0, 1),
        Target::Sent(0, u64::MAX),
    ];
    for target in targets {
        assert!(matches!(
            data.answer_for(target, &mut store, "read", &args).unwrap(),
            Answer::Later(_)
        ));
    }
    for (i, target) in targets.into_iter().enumerate().rev() {
        for step in 0..2 {
            let outcome = Outcome::Response(exact_runner::Response {
                status: 200,
                headers: vec![],
                body: b"reply".to_vec(),
            });
            let answer = if step == 0 {
                data.parse_for(target, &mut store, "read", &args, outcome)
            } else {
                data.parse_fetch_for(target, None, &mut store, "read", &args, outcome)
                    .map(Option::unwrap)
            }
            .unwrap();
            if step == 0 {
                assert!(matches!(answer, Answer::Later(_)));
            } else {
                assert_eq!(
                    answer,
                    Answer::Now(Value::str(&format!("{}:{}:reply", target.text(), i + 1)))
                );
            }
        }
    }
    for (i, target) in targets.into_iter().enumerate() {
        assert!(matches!(
            data.answer_for(target, &mut store, "prefetch", &args)
                .unwrap(),
            Answer::Later(_)
        ));
        let message = "exactPrefetch requires a plain HTTP read";
        let outcome = Outcome::Failed {
            kind: exact_runner::FailureKind::Refused,
            message: message.into(),
        };
        assert_eq!(
            data.parse_for(target, &mut store, "prefetch", &args, outcome)
                .unwrap(),
            Answer::Now(Value::str(&format!(
                "{}:{}:{message}",
                target.text(),
                targets.len() + i + 1
            )))
        );
    }
    for (j, (source, expected_timeout, expected_idle, message)) in [
        (
            "timeout",
            Some(5_000),
            None,
            "the request timed out after 5000 ms",
        ),
        ("idle", None, Some(2_500), "nothing arrived for 2500 ms"),
    ]
    .into_iter()
    .enumerate()
    {
        let target = Target::Resource(j);
        let Answer::Later(req) = data.answer_for(target, &mut store, source, &args).unwrap() else {
            panic!("expected {source} request");
        };
        assert_eq!(req.timeout_ms, expected_timeout);
        assert_eq!(req.idle_timeout_ms, expected_idle);
        assert_eq!(req.stream, expected_idle.is_some());
        let outcome = Outcome::Failed {
            kind: exact_runner::FailureKind::Timeout,
            message: message.into(),
        };
        assert_eq!(
            data.parse_for(target, &mut store, source, &args, outcome)
                .unwrap(),
            Answer::Now(Value::str(&format!(
                "{}:{}:timeout:{message}",
                target.text(),
                2 * targets.len() + j + 1
            )))
        );
    }
}

struct Local {
    session: abi::Session<fixture::Targets>,
    draws: Rc<Cell<usize>>,
    fail_call: bool,
    fail_draw: Option<Vec<u8>>,
}

impl Default for Local {
    fn default() -> Self {
        Self {
            session: abi::Session::new(fixture::Targets::default()),
            draws: Rc::default(),
            fail_call: false,
            fail_draw: None,
        }
    }
}

impl Executor for Local {
    fn call(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        if self.fail_call {
            return Err("the call executor failed".into());
        }
        self.session.dispatch(bytes)?;
        Ok(self.session.output().to_vec())
    }
    fn draw_unavailable(&self) -> Option<&'static str> {
        None
    }
    fn draw(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        self.draws.set(self.draws.get() + 1);
        if self.fail_draw.as_deref() == Some(bytes) {
            return Err("the draw executor failed".into());
        }
        self.session.draw(bytes)?;
        Ok(self.session.output().to_vec())
    }
}

fn local_module(local: Local) -> Swappable<fixture::Targets> {
    let mut module = Swappable::configured(
        fixture::Targets::default(),
        "local",
        Some(|_| Ok(Box::<Local>::default())),
    );
    module.embedded = None;
    module.bytes = Some(Vec::new());
    module.executor = Some(Box::new(local));
    module
}

#[test]
fn target_aware_calls_survive_the_module_adapter() {
    drive(&mut Swappable::off(fixture::Targets::default()));
    let mut module = local_module(Local::default());
    drive(&mut module);
    compare_draws(&mut module);
}

#[test]
fn a_failed_call_or_draw_loses_the_other_canvases_recorders() {
    for fail_call in [false, true] {
        let mut request = paint_request();
        let other = DrawRequest {
            canvas: 8,
            ..paint_request()
        };
        let mut module = local_module(Local {
            fail_call,
            fail_draw: Some(abi::draw::draw_request(&other).unwrap()),
            ..Local::default()
        });
        let ctx = Context2d::new();
        let first = draw_now(&mut module, &request, &ctx);
        request.seq += 1;
        let second = draw_now(&mut module, &request, &ctx);
        assert_ne!(second.lists, first.lists);
        assert!(first.error.is_none() && second.error.is_none());

        if fail_call {
            assert_eq!(
                module.query("read", &[]).unwrap_err().to_string(),
                "the call executor failed"
            );
        } else {
            let reply = draw_now(&mut module, &other, &ctx);
            assert_eq!(reply.error.as_deref(), Some("the draw executor failed"));
        }

        request.seq += 1;
        // The fixture accepts only `dot`, so reaching it here would fail the test.
        assert!(matches!(
            module.draw(
                &DrawRequest {
                    surface: "unexpected",
                    ..request
                },
                &ctx
            ),
            Drawn::Lost
        ));
        request.generation += 1;
        let mut embedded = Swappable::off(fixture::Targets::default());
        assert_eq!(
            draw_now(&mut module, &request, &ctx),
            draw_now(&mut embedded, &request, &Context2d::new())
        );
    }
}

#[test]
fn a_failed_draw_reports_loss_only_for_a_generation_that_drew() {
    for drew in [false, true] {
        let request = paint_request();
        let failed = DrawRequest { seq: 2, ..request };
        let mut module = local_module(Local {
            fail_draw: Some(abi::draw::draw_request(&failed).unwrap()),
            ..Local::default()
        });
        let ctx = Context2d::new();
        if drew {
            assert!(draw_now(&mut module, &request, &ctx).error.is_none());
        }
        let reply = draw_now(&mut module, &failed, &ctx);
        assert_eq!(reply.error.as_deref(), Some("the draw executor failed"));
        let next = DrawRequest { seq: 3, ..request };
        if drew {
            assert!(matches!(module.draw(&next, &ctx), Drawn::Lost));
        } else {
            let reply = draw_now(&mut module, &next, &ctx);
            assert!(reply.error.is_none() && !reply.lists.is_empty());
        }
    }
}

#[test]
fn a_failed_draw_reports_a_failed_reactivation() {
    let request = paint_request();
    let failed = DrawRequest { seq: 2, ..request };
    let mut module = local_module(Local {
        fail_draw: Some(abi::draw::draw_request(&failed).unwrap()),
        ..Local::default()
    });
    module.loader = Some(|_| Err("the loader failed".into()));
    let ctx = Context2d::new();
    assert!(draw_now(&mut module, &request, &ctx).error.is_none());
    let reply = draw_now(&mut module, &failed, &ctx);
    assert_eq!(
        reply.error.as_deref(),
        Some("the draw executor failed; activating the module again failed: the loader failed")
    );
    assert!(module.executor.is_none());
    let next = DrawRequest { seq: 3, ..request };
    let reply = draw_now(&mut module, &next, &ctx);
    assert_eq!(reply.error.as_deref(), Some(AWAITS_ACTIVATION));
    assert_eq!(module.lost, [(request.canvas, request.generation)]);
}

#[test]
fn only_the_drawn_generation_can_retire_a_module_recorder() {
    let local = Local::default();
    let draws = local.draws.clone();
    let mut module = local_module(local);
    let mut request = DrawRequest {
        generation: 1,
        ..paint_request()
    };
    let ctx = Context2d::new();
    let first = draw_now(&mut module, &request, &ctx);
    module.canvases_retired(&[(request.canvas, 0)]);
    assert_eq!(draws.get(), 1);
    request.seq += 1;
    let second = draw_now(&mut module, &request, &ctx);
    assert_ne!(second.lists, first.lists);
    assert!(first.error.is_none() && second.error.is_none());
    module.canvases_retired(&[(request.canvas, 1)]);
    assert_eq!(draws.get(), 3);
    module.canvases_retired(&[(request.canvas, 1)]);
    assert_eq!(draws.get(), 3);
}

#[test]
#[ignore = "async lane: builds Rust logic modules"]
fn target_aware_calls_survive_wasm_and_native_modules() {
    use std::{fs, process::Command};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let dir = root.join("target/logic-target-fixture");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        format!(
            r#"[workspace]
[package]
name = "logic-target-fixture"
version = "0.1.0"
edition = "2021"
[lib]
path = "{}/logic/tests/fixtures/targets.rs"
crate-type = ["cdylib"]
[dependencies]
exact-runner = {{ path = "{}/runner" }}
exact-logic-abi = {{ path = "{}/logic/abi" }}
"#,
            root.display(),
            root.display(),
            root.display()
        ),
    )
    .unwrap();
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let patches = manifest
        .split("[patch.crates-io]")
        .nth(1)
        .unwrap()
        .lines()
        .take_while(|line| !line.starts_with('['))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("path = \"", &format!("path = \"{}/", root.display()));
    use std::io::Write;
    writeln!(
        fs::OpenOptions::new()
            .append(true)
            .open(dir.join("Cargo.toml"))
            .unwrap(),
        "[patch.crates-io]{patches}"
    )
    .unwrap();
    fs::copy(root.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    let target_dir = dir.join("target");
    let plan = exact_plan::builder::PlanBuilder::new(0, 0)
        .finish()
        .unwrap();
    fs::write(dir.join("app.bind.plan"), plan.encode()).unwrap();
    for target in ["wasm32-unknown-unknown", TARGET] {
        let built = Command::new("cargo")
            .args(["build", "--offline", "--manifest-path"])
            .arg(dir.join("Cargo.toml"))
            .args(["--target-dir"])
            .arg(&target_dir)
            .args(["--target", target])
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let filename = if target == "wasm32-unknown-unknown" {
            "logic_target_fixture.wasm"
        } else if cfg!(target_os = "macos") {
            "liblogic_target_fixture.dylib"
        } else if cfg!(target_os = "windows") {
            "logic_target_fixture.dll"
        } else {
            "liblogic_target_fixture.so"
        };
        let bytes = fs::read(target_dir.join(target).join("debug").join(filename)).unwrap();
        let mut module = if target == "wasm32-unknown-unknown" {
            Swappable::wasm(fixture::Targets::default())
        } else {
            Swappable::native(fixture::Targets::default())
        };
        module.embedded = None;
        module.bytes = Some(bytes);
        module.preloader = None;
        module.activate_module().unwrap();
        if target == "wasm32-unknown-unknown" {
            let reply = draw_now(&mut module, &paint_request(), &Context2d::new());
            assert_eq!(
                reply.error.as_deref(),
                Some("a replaced Rust module run as wasm, alone or tiered, does not draw Canvas 2D yet")
            );
        } else {
            compare_draws(&mut module);
        }
        drive(&mut module);
    }
}
