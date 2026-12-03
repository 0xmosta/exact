use super::*;
use fixture::RustSource;
use std::fmt::Write as _;

#[test]
fn named_rust_preload_uses_its_own_language_when_a_declared_source_has_the_same_name() {
    let server = Server::responding(
        ["default", "fr"]
            .map(|body| {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .into_bytes()
            })
            .into(),
    );
    let request =
        Request::get(&format!("http://{}/items", server.address)).header("Accept-Language", "fr");
    let french = request.clone();
    let source = source(&server, move |ctx| {
        let mut preload = LaunchRequest::new("feed", french.clone());
        preload.when = PreloadWhen::Foreground;
        ctx.preload(preload).unwrap();
    });
    let launch = start_declared(&source, declared_plan(&server, 1));
    let automatic = server.request().to_ascii_lowercase();
    assert!(automatic.starts_with("get /items http/1.1"));
    assert!(!automatic.contains("\r\naccept-language: fr\r\n"));
    server.release(0);
    ready(&launch);
    definitions(&launch);
    let (name, automatic_mark) = launch.mark(0).unwrap();
    assert_eq!(name, "feed");
    assert!(automatic_mark.handed > 0. && automatic_mark.completed >= automatic_mark.handed);
    let (name, explicit_mark) = launch.mark(1).unwrap();
    assert_eq!(name, "feed");
    assert_eq!((explicit_mark.handed, explicit_mark.completed), (0., 0.));

    signal(&launch, &source, true);
    let explicit = server.request().to_ascii_lowercase();
    assert!(explicit.starts_with("get /items http/1.1"));
    assert!(explicit.contains("\r\naccept-language: fr\r\n"));
    server.release(1);
    launch.0.set.get().unwrap().control.wait_ready(2);
    let (_, automatic) = launch.mark(0).unwrap();
    let (_, explicit) = launch.mark(1).unwrap();
    assert_eq!(automatic.handed, automatic_mark.handed);
    assert_eq!(automatic.completed, automatic_mark.completed);
    assert!(explicit.handed >= automatic.completed && explicit.completed >= explicit.handed);

    let request = app_read(1, request.preload("feed").unwrap());
    let Some((Outcome::Response(reply), _)) = launch.answer(&request, &source.base.grants) else {
        panic!("the named French preload did not answer");
    };
    assert_eq!(
        String::from_utf8_lossy(&reply.body),
        "fr",
        "the named read must use the French response"
    );
    launch.committed(vec![launch.fulfilled(request.ticket).unwrap()], 1);
    let (_, explicit) = launch.mark(1).unwrap();
    assert!(explicit.committed >= explicit.completed);
    assert_eq!(explicit.sequence, 1);
    let (_, automatic) = launch.mark(0).unwrap();
    assert_eq!((automatic.committed, automatic.sequence), (0., 0));

    let automatic_read = app_read(
        2,
        Request::get(&format!("http://{}/items", server.address))
            .header("Accept", "application/json"),
    );
    let Some((Outcome::Response(reply), _)) = launch.answer(&automatic_read, &source.base.grants)
    else {
        panic!("the equal read did not take the automatic preload");
    };
    assert_eq!(reply.body, b"default");
    launch.committed(vec![launch.fulfilled(automatic_read.ticket).unwrap()], 2);
    let (_, automatic) = launch.mark(0).unwrap();
    assert!(automatic.committed >= automatic.completed);
    assert_eq!(automatic.sequence, 2);
    assert_eq!(launch.mark(1).unwrap().1.sequence, 1);
}

#[test]
fn a_rust_preload_accepted_at_the_automatic_limit_is_dispatched() {
    let server = Server::new(9);
    let url = format!("http://{}/explicit", server.address);
    let (report, reported) = channel();
    let source = source(&server, move |ctx| {
        let result = ctx.preload(LaunchRequest::new("explicit", Request::get(&url)));
        report.send(result).unwrap();
    });
    let launch = start_declared(&source, declared_plan(&server, 8));
    let result = reported.recv_timeout(HANG).unwrap();
    definitions(&launch);
    launch.0.set.get().unwrap().control.handed();

    let sent: Vec<_> = launch
        .journal()
        .into_iter()
        .filter(|fact| fact.outcome == PreloadEvent::Sent)
        .map(|fact| fact.name)
        .collect();
    assert!(
        sent.len() <= MAX_PRELOADS && match &result {
            Ok(()) => sent.iter().any(|name| name == "explicit"),
            Err(reason) => reason == "launch preload name or limit"
                && sent.len() == MAX_PRELOADS
                && sent.iter().all(|name| name.starts_with("feed")),
        },
        "Rust launch returned {result:?} for explicit. Only these preloads were dispatched: {sent:?}"
    );
}

#[test]
fn later_rust_preload_preserves_the_declared_grant_during_boot_settlement() {
    let automatic = Server::responding(vec![
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]".to_vec(),
    ]);
    let explicit = Server::new(1);
    let url = format!("http://{}/explicit", explicit.address);
    let source = source(&explicit, move |ctx| {
        let mut preload = LaunchRequest::new("explicit", Request::get(&url));
        preload.when = PreloadWhen::Foreground;
        ctx.preload(preload).unwrap();
    });
    let plan = declared_plan(&automatic, 1);
    let launch = start_declared(&source, plan);
    assert!(automatic.request().starts_with("GET /items HTTP/1.1"));
    automatic.release(0);
    ready(&launch);
    definitions(&launch);

    signal(&launch, &source, true);
    assert!(explicit.request().starts_with("GET /explicit HTTP/1.1"));
    explicit.release(0);

    let mut runner = Runner::boot(
        exact_plan::Plan::decode(plan).unwrap(),
        exact_runner::GrantsData::default(),
        exact_kernel::Kernel::with_monospace(),
        exact_runner::Viewport::default(),
        "/",
    )
    .unwrap();
    let (pending, fulfilled) = (&launch as &dyn LaunchWork).settle(&mut runner).unwrap();
    assert_eq!(
        (pending.len(), fulfilled),
        (0, vec![PreloadId(0)]),
        "boot should take the ready automatic reply using its declared grant"
    );
}

fn start_declared(source: &RustSource, plan: &'static [u8]) -> LaunchPreloads {
    let launch = fixture();
    let source = source.clone();
    launch.begin_with_plan(false, plan, move || composed(source));
    launch
}

fn declared_plan(server: &Server, count: usize) -> &'static [u8] {
    let mut plan = String::from("shape Row\n  title: string\n");
    let mut resources = String::from("component App\n");
    for index in 0..count {
        let suffix = if index == 0 {
            String::new()
        } else {
            index.to_string()
        };
        writeln!(
            plan,
            "source feed{suffix}() as shape Row[]\n  url \"http://{}/items{suffix}\"",
            server.address
        )
        .unwrap();
        writeln!(
            resources,
            "  resource items{suffix} = feed{suffix}() as shape Row[] else empty()"
        )
        .unwrap();
    }
    plan.push_str(&resources);
    plan.push_str("  view\n    text \"ok\"\n");
    contract::compile(&plan).unwrap().encode().leak()
}
