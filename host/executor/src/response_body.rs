//! Hand an ordinary TypeScript fetch its head while the transport still owns the bytes.
use super::*;
use exact_runner::response_body::{BodyDelivery, BodyReader, PullMode, ResponseBody};
use ibex2::stdlib::fetch::{Body, StreamingResponse};
use std::sync::mpsc::{channel, Sender};

pub(super) fn eligible(r: &Request) -> bool {
    r.fetch.is_some()
        && r.is_plain_http()
        && r.method.eq_ignore_ascii_case("GET")
        && r.preload.is_none()
        && !r.prefetch
        && !r.held
}

// Completed headers can wait through a whole HTTP admission window before JS
// gets its next turn. Long-lived subscriptions have their own smaller limit.
pub(super) const OPEN_BODIES: usize = super::asynch::IN_FLIGHT;

/// Pull threads open at once across the process: two executors' full windows.
/// Body threads have their own bound, so open bodies never refuse an executor's
/// startup, which reserves its workers once for its whole life.
pub(super) const BODY_WORKERS: usize = 2 * OPEN_BODIES;

/// An executor's open bodies, and the pull threads they count against.
pub(super) struct Budget {
    pub(super) open: AtomicUsize,
    pub(super) workers: Arc<AtomicUsize>,
    #[cfg(test)]
    pub(super) hooks: Mutex<tests::Hooks>,
}

impl Budget {
    pub(super) fn new(mode: WorkerBudget) -> Arc<Self> {
        let workers = match mode {
            WorkerBudget::Thread => {
                thread_local! {
                    static BUDGET: Arc<AtomicUsize> = Arc::default();
                }
                BUDGET.with(Arc::clone)
            }
            WorkerBudget::Process => {
                static BUDGET: std::sync::LazyLock<Arc<AtomicUsize>> =
                    std::sync::LazyLock::new(Arc::default);
                Arc::clone(&BUDGET)
            }
        };
        Arc::new(Self {
            open: AtomicUsize::new(0),
            workers,
            #[cfg(test)]
            hooks: Mutex::default(),
        })
    }
}

fn take(count: &AtomicUsize, maximum: usize) -> bool {
    count
        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < maximum).then_some(n + 1)
        })
        .is_ok()
}

/// A body's place in its executor's window.
struct Open(Arc<Budget>);
impl Drop for Open {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::Release);
    }
}

/// A pull thread's slot in the process: its reader holds it until the thread
/// starts, and the thread until it exits.
struct Slot(Arc<Budget>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.workers.fetch_sub(1, Ordering::Release);
    }
}

/// What an admitted body holds before it connects.
pub(super) struct Place(Open, Slot);

pub(super) fn admit(shared: &Shared, request: &Request) -> Result<Option<Place>, Outcome> {
    if !eligible(request) {
        return Ok(None);
    }
    let budget = &shared.bodies;
    // The executor's own window first, so one that is full never takes the
    // process's last pull thread from another.
    if !take(&budget.open, OPEN_BODIES) {
        #[cfg(test)]
        tests::run(budget, |hooks| &mut hooks.refusing);
        return Err(failed(
            FailureKind::Refused,
            "too many open fetch response bodies",
        ));
    }
    let open = Open(budget.clone());
    // Reserve before opening the socket so an admitted body can always start its reader.
    if !take(&budget.workers, BODY_WORKERS) {
        return Err(failed(
            FailureKind::Refused,
            "no native worker available for a fetch body",
        ));
    }
    Ok(Some(Place(open, Slot(budget.clone()))))
}

/// Admit a read from a body this executor opened. It hands the read to the
/// body's own thread, so it needs no lane worker and no lane bytes. As a
/// stream is, it is counted apart from the lane's independent requests, in
/// a window of pulls bounded by the open bodies.
pub(super) fn admit_pull(
    core: &Core,
    r: RequestOut,
    work: Option<OwnedWork>,
    forgotten: bool,
) -> Result<(), (String, Option<OwnedWork>)> {
    let ours = r.request.fetch_body_pull.as_ref().is_some_and(|pull| {
        (&*pull.body as &dyn std::any::Any)
            .downcast_ref::<Reader>()
            .is_some_and(|reader| Arc::ptr_eq(&reader.budget, &core.shared.bodies))
    });
    if !ours {
        return Err(("fetch body opened by another executor".into(), work));
    }
    let Some(OwnedWork::Later(hand)) = work else {
        return Err((
            "a fetch body pull must hand its read to the body".into(),
            work,
        ));
    };
    type Hand = Box<dyn FnOnce(Reply) + Send>;
    let refuse = |why: String, hand: Hand| Err((why, Some(OwnedWork::Later(hand))));
    let limit = match reads::reservation(&r.request, false) {
        Ok((_, _, limit)) => limit,
        Err(why) => return refuse(why, hand),
    };
    let mut state = core.shared.state.lock().unwrap();
    state.dispatched = true;
    if state.retired {
        return refuse("native executor retired".into(), hand);
    }
    if let Err(why) = state.streams.admit(StreamKind::Pull) {
        return refuse(why, hand);
    }
    state.streams.take(Some(StreamKind::Pull));
    state.counts[1] += 1;
    state.running.push(Running {
        started: std::time::Instant::now(),
        ticket: r.ticket,
        lane: 1,
        transport_lane: 1,
        charge: 0,
        limit,
        abort: None,
        exchange: None,
        forgotten,
        fixture_stream: false,
        stream: Some(StreamKind::Pull),
        waiting: false,
        read: false,
        overlap: false,
        class: r.class,
        terminal: false,
        live: 0,
        drained: false,
        blocking: false,
        generation: 0,
        claim: asynch::Claim::None,
        cached: false,
        independent_continuation: false,
        cache_exchange: None,
        cache_replacing: None,
        refresh: None,
        cache_barrier: false,
        invalidates: None,
    });
    drop(state);
    let (shared, ticket) = (core.shared.clone(), r.ticket);
    let reply = Reply::new(move |outcome| complete(&shared, ticket, outcome));
    // Reply's drop publishes Aborted if the handoff panics.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hand(reply)));
    Ok(())
}

/// How a pull reaches the body's thread.
enum Puller {
    /// No pull yet: the thread's slot, reserved before connecting.
    Idle(Slot),
    Running(Sender<(PullMode, Reply)>),
    /// After an abort, EOF or a failure: no thread, and no slot.
    Ended,
}

/// What an abort lets go: the window's place at once, and the thread's way
/// in, so a thread waiting for a pull exits. A retired executor never
/// delivers a read, so the JS side may hold the body forever.
struct Held {
    open: Option<Open>,
    puller: Puller,
}

/// What the body's thread reads from.
struct Source {
    body: Mutex<(Body, Option<cache::StreamStore>)>,
    control: AbortController,
    deadline: Option<Deadline>,
}

struct Reader {
    source: Arc<Source>,
    budget: Arc<Budget>,
    held: Arc<Mutex<Held>>,
    _retiring: ibex2::stdlib::abort::AbortRegistration,
    _aborted: ibex2::stdlib::abort::AbortRegistration,
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.source.control.abort();
    }
}
impl BodyReader for Reader {
    fn read(&self, mode: PullMode) -> Outcome {
        self.source.read(mode)
    }
    fn pull(&self, mode: PullMode, reply: Reply) {
        let sender = {
            let mut held = self.held.lock().unwrap();
            let sender = match std::mem::replace(&mut held.puller, Puller::Ended) {
                Puller::Running(sender) => Some(sender),
                Puller::Idle(slot) => self.start(slot),
                Puller::Ended => {
                    drop(held);
                    self.source.ended(reply);
                    return;
                }
            };
            if let Some(sender) = &sender {
                held.puller = Puller::Running(sender.clone());
            }
            sender
        };
        // No thread could start: the reply drops unsent, settling the read aborted.
        let Some(sender) = sender else { return };
        // The thread has exited.
        if let Err(unsent) = sender.send((mode, reply)) {
            self.source.ended(unsent.0 .1);
        }
    }
    fn cancel(&self) {
        self.source.control.abort();
    }
}

impl Reader {
    /// The body's thread holds its slot until it exits: after EOF, a
    /// failure, or any read made after an abort.
    fn start(&self, slot: Slot) -> Option<Sender<(PullMode, Reply)>> {
        let (send, receive) = channel::<(PullMode, Reply)>();
        let source = self.source.clone();
        std::thread::Builder::new()
            .name("exact-fetch-body".into())
            .spawn(move || {
                while let Ok((mode, reply)) = receive.recv() {
                    if source.control.signal().aborted() {
                        source.ended(reply);
                        break;
                    }
                    let outcome = source.read(mode);
                    let more = !source.control.signal().aborted()
                        && matches!(
                            &outcome,
                            Outcome::FetchBody(BodyDelivery::Chunk(bytes)) if !bytes.is_empty()
                        );
                    reply.send(outcome);
                    if !more {
                        break;
                    }
                }
                // Settle the pulls still queued, which takes the executor's
                // lock, before the slot goes.
                for (_, reply) in receive.try_iter() {
                    source.ended(reply);
                }
                drop(receive);
                #[cfg(test)]
                tests::run(&slot.0, |hooks| &mut hooks.exiting);
                drop(slot);
            })
            .ok()?;
        Some(send)
    }
}

impl Source {
    /// Settles a pull the body's reads have ended for: timed out if the
    /// deadline has passed, as a read the deadline interrupts is, and
    /// otherwise aborted as `reply` drops unsent.
    fn ended(&self, reply: Reply) {
        if self.deadline.as_ref().is_some_and(Deadline::passed) {
            reply.send(failed(FailureKind::Timeout, "the response body timed out"));
        }
    }

    fn read(&self, mode: PullMode) -> Outcome {
        let mut bytes = Vec::new();
        let mut body = self.body.lock().unwrap();
        loop {
            let used = bytes.len();
            bytes.resize((used + 16 * 1024).min(mode.max_bytes() as usize), 0);
            match body.0.read(&mut bytes[used..]) {
                Ok(n) => {
                    bytes.truncate(used + n);
                    if n == 0 {
                        if let Some(store) = body.1.take() {
                            if !self.control.signal().aborted() {
                                store.finish();
                            }
                        }
                        break;
                    }
                    if let Some(store) = &mut body.1 {
                        store.append(&bytes[used..]);
                    }
                    if mode == PullMode::Available || bytes.len() == mode.max_bytes() as usize {
                        break;
                    }
                }
                Err(_) if self.deadline.as_ref().is_some_and(Deadline::passed) => {
                    return failed(FailureKind::Timeout, "the response body timed out");
                }
                Err(e) if e == ibex2::stdlib::fetch::over_limit(MAX_BODY) => {
                    return failed(FailureKind::Refused, "HTTP response exceeds limit");
                }
                Err(e) => return fetch_failure(e, &self.control),
            }
        }
        Outcome::FetchBody(BodyDelivery::Chunk(bytes))
    }
}

pub(super) fn open(
    place: Place,
    r: StreamingResponse,
    job: (&Arc<Shared>, u64, RequestClass),
    abort: &AbortController,
    deadline: Option<Deadline>,
) -> Outcome {
    let head = Response {
        status: r.status,
        headers: r.headers.entries().to_vec(),
        body: Vec::new(),
    };
    let shared = job.0;
    let store = cache::StreamStore::begin(shared, job.1, &head, r.redirected);
    #[cfg(test)]
    let r = tests::transport(&shared.bodies, r, abort);
    let Place(open, slot) = place;
    let held = Arc::new(Mutex::new(Held {
        open: Some(open),
        puller: Puller::Idle(slot),
    }));
    let body: ResponseBody = Arc::new(Reader {
        _retiring: shared.abort.signal().register({
            let control = abort.clone();
            move || control.abort()
        }),
        _aborted: abort.signal().register({
            let held = held.clone();
            move || {
                let mut held = held.lock().unwrap();
                held.open = None;
                held.puller = Puller::Ended;
            }
        }),
        source: Arc::new(Source {
            body: Mutex::new((r.body, store)),
            control: abort.clone(),
            deadline,
        }),
        budget: shared.bodies.clone(),
        held,
    });
    Outcome::FetchBody(BodyDelivery::Head(head, body))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use ibex2::stdlib::abort::AbortSignal;
    use ibex2::stdlib::fetch::BodySource;

    type Hook = Option<Box<dyn FnOnce() + Send>>;
    type Transport = Box<dyn FnOnce(AbortSignal) -> Box<dyn BodySource> + Send>;

    /// Test points in a body's life.
    #[derive(Default)]
    pub(in super::super) struct Hooks {
        /// Runs as the executor's own window refuses a body.
        pub(in super::super) refusing: Hook,
        /// Runs on a body's thread as it exits, before its slot goes.
        pub(in super::super) exiting: Hook,
        /// Replaces the next opened body's transport.
        pub(in super::super) transport: Option<Transport>,
    }

    /// Runs a hook outside the lock, so it may wait on the test.
    pub(super) fn run(budget: &Budget, which: fn(&mut Hooks) -> &mut Hook) {
        let hook = which(&mut budget.hooks.lock().unwrap()).take();
        if let Some(hook) = hook {
            hook();
        }
    }

    fn reader(body: &ResponseBody) -> &Reader {
        (&**body as &dyn std::any::Any).downcast_ref().unwrap()
    }

    /// Whether an abort has ended `body`'s reads.
    pub(in super::super) fn ended(body: &ResponseBody) -> bool {
        matches!(reader(body).held.lock().unwrap().puller, Puller::Ended)
    }

    /// Passes `body`'s deadline now.
    pub(in super::super) fn expire(body: &ResponseBody) {
        reader(body).source.deadline.as_ref().unwrap().expire();
    }

    pub(super) fn transport(
        budget: &Budget,
        mut r: StreamingResponse,
        abort: &AbortController,
    ) -> StreamingResponse {
        if let Some(source) = budget.hooks.lock().unwrap().transport.take() {
            r.body = Body::new(source(abort.signal()), MAX_BODY, abort.signal());
        }
        r
    }
}
