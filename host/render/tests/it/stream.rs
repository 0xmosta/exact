//! An open stream through the renderer (LLP 1016.000 D4–D5): its first delivery maps every
//! message waiting together and commits once. The render completes with that answer shown,
//! and the checkpoint lists the stream as open for the client to subscribe again (LLP 1048.000 D6).
use super::{warm_transport, SITE};
use exact_plan::{ActivatePolicy, Value};
use exact_render::{render_as, render_with_at, Ids, Projection, Settled};
use exact_runner::{Answer, DataError, DataSource, Outcome, Request, Store};
use exact_web::document::read_checkpoint;
use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// A stream of server-sent events from a server on this machine.
struct Feed {
    url: String,
    grants: String,
    asks: Arc<AtomicUsize>,
}
impl DataSource for Feed {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }
    fn answer(&mut self, _: &mut Store, _: &str, _: &[Value]) -> Result<Answer, DataError> {
        self.asks.fetch_add(1, Ordering::SeqCst);
        Ok(Answer::stream(Request::get(&self.url)))
    }
    fn parse(
        &mut self,
        _: &mut Store,
        source: &str,
        _: &[Value],
        outcome: Outcome,
    ) -> Result<Answer, DataError> {
        match outcome {
            Outcome::Message(message) => Ok(Answer::Now(Value::str(&message.data))),
            _ => Err(DataError::UnknownSource(source.into())),
        }
    }
    fn grants(&self) -> &str {
        &self.grants
    }
}

#[test]
fn a_stream_completes_the_render_at_its_first_delivery_and_is_listed_open() {
    // A hang bound, not a deadline: on a loaded Mac the platform transport
    // has taken over ten seconds to open a loopback connection.
    let bound = Duration::from_secs(60);
    warm_transport();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // The server sends events without a pause until the client closes the
    // stream. Messages waiting together map in one delivery (LLP 1016.000 D4),
    // so their count depends on transport scheduling. The render completes
    // after that delivery and lets the stream go.
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(bound)).unwrap();
        stream.set_write_timeout(Some(bound)).unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
        let mut written = stream.write_all(head);
        while written.is_ok() {
            written = stream.write_all(b"data: first\n\n");
        }
        written.unwrap_err().kind()
    });
    let plan = contract::compile(
        "component App\n  resource feed = feed() as shape string\n  view\n    text feed\n",
    )
    .unwrap();
    let url = format!("http://127.0.0.1:{port}/feed");
    let feed = || Feed {
        url: url.clone(),
        grants: format!("net.fetch {url}\n"),
        asks: Default::default(),
    };
    // Render a JavaScript page, whose activation the render infers
    let rendered = render_as(&plan, feed, Default::default(), "/", &SITE, bound, Ids::Any).unwrap();
    assert_eq!(rendered.settled, Settled::Complete, "not its deadline");
    assert_eq!(rendered.status(false), 200);
    assert!(
        rendered.document.root.contains(">first<"),
        "{}",
        rendered.document.root
    );
    assert_eq!(rendered.state.open, [0], "`feed`'s answer is still open");
    assert!(
        rendered.state.pending.is_empty(),
        "{:?}",
        rendered.state.pending
    );
    assert_eq!(
        read_checkpoint(&rendered.checkpoint).unwrap(),
        rendered.state
    );
    // The runtime has a stream to subscribe again, so the page doesn't wait for the reader
    assert_eq!(rendered.activate, ActivatePolicy::Inferred);
    let ended = server.join().unwrap();
    assert!(
        matches!(ended, ErrorKind::BrokenPipe | ErrorKind::ConnectionReset),
        "the render let the stream go: {ended:?}"
    );
}

/// Send events on every connection until its client closes it.
fn feed_server(bound: Duration) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            std::thread::spawn(move || {
                stream.set_read_timeout(Some(bound)).unwrap();
                stream.set_write_timeout(Some(bound)).unwrap();
                let (mut request, mut byte) = (Vec::new(), [0]);
                while !request.ends_with(b"\r\n\r\n") && stream.read_exact(&mut byte).is_ok() {
                    request.push(byte[0]);
                }
                let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
                let mut written = stream.write_all(head);
                while written.is_ok() {
                    written = stream.write_all(b"data: first\n\n");
                }
            });
        }
    });
    port
}

#[test]
fn a_tree_the_fold_does_not_cover_shows_an_open_streams_answer() {
    // The answered branch has a `rem` length, which the fold leaves to a
    // kernel (LLP 1048.004 D6). The page is the one a kernel render writes,
    // view ids apart: the stream's answer, asked once.
    let bound = Duration::from_secs(60);
    warm_transport();
    let url = format!("http://127.0.0.1:{}/feed", feed_server(bound));
    let plan = contract::compile(
        r#"component App
  resource feed = feed() as shape string
  view
    column
      if pending(feed)
        text "loading"
      else
        text feed font-size="1.5rem"
"#,
    )
    .unwrap();
    let render = |projection| {
        let asks = Arc::new(AtomicUsize::new(0));
        let feed = || Feed {
            url: url.clone(),
            grants: format!("net.fetch {url}\n"),
            asks: asks.clone(),
        };
        let page = render_with_at(
            plan.clone(),
            &feed,
            Default::default(),
            "/",
            &SITE,
            bound,
            Ids::Any,
            projection,
            0.0,
            &Default::default(),
        )
        .unwrap();
        (page, asks.load(Ordering::SeqCst))
    };
    let (kernel, kernel_asks) = render(Projection::Kernel);
    assert!(
        kernel.document.root.contains(">first<"),
        "{}",
        kernel.document.root
    );
    assert_eq!(kernel_asks, 1);
    let (page, asks) = render(Projection::Auto);
    let unnumbered = |page: &exact_render::Rendered| super::strip_view_ids(&page.document.root);
    assert_eq!(unnumbered(&page), unnumbered(&kernel));
    assert_eq!(asks, 1);
    assert_eq!(page.state.open, [0], "`feed` is still open for the runtime");
}
