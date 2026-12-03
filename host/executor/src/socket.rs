//! A resource's two-way socket, natively (LLP 1016.000 D7), over ibex2's
//! WebSocket transport (URLSession on Apple, the portable one elsewhere).
//! Its reader delivers `open`, then every frame in arrival order, text or
//! binary, never coalesced, and ends with the closing handshake's code and
//! reason. Frames wait for the runner in the stream's own queue, bounded at
//! 256 frames and 1 MiB beyond the per-message ceiling; overflow ends the
//! stream refused after the frames already queued. A mutation's or a
//! mapper call's batch ([`exact_runner::SocketSend`]) is checked whole,
//! then sent in order.
use super::super::{complete, failed, has_ready, wake, Completed, Core, Quiet, Shared};
use exact_runner::{
    FailureKind, Message, Outcome, SocketBuffer, SocketOp, SocketPublished, SocketSend,
};
use ibex2::stdlib::{
    abort::AbortController,
    websocket::{Event, MessageSender, MessageSource},
};
use std::sync::Arc;

/// Undelivered frames a socket may hold (D7).
const RECEIVE_FRAMES: usize = 256;
/// Bytes allowed beyond the stream's per-message ceiling (D7).
const RECEIVE_BYTES: usize = 1 << 20;
/// What one batch and the transport's buffer may hold together:
/// bytes (D7), and frames, the bound past which both ibex2 transports close
/// the connection rather than queue (WHATWG's "full").
const SEND_BYTES: usize = 1 << 20;
const SEND_FRAMES: usize = 256;

/// An open socket's sending half, while its reader runs.
pub(crate) struct Socket {
    sender: Arc<dyn MessageSender>,
    abort: AbortController,
    /// A close or forced failure was sent: nothing more is accepted.
    closing: bool,
    /// Terminal error latched when accepted data frames were discarded (#3003).
    forced_error: Option<(FailureKind, String)>,
    /// Armed one-shot `notifyWhenLow(threshold)` bytes ceiling (#3003).
    low_water: Option<u32>,
    /// Negotiated subprotocol, echoed on `bufferedamountlow` messages.
    protocol: String,
}

fn fail_socket_locked(
    sockets: &mut std::collections::HashMap<u64, Socket>,
    ticket: u64,
    kind: FailureKind,
    message: String,
) -> Option<(Arc<dyn MessageSender>, AbortController)> {
    let socket = sockets.get_mut(&ticket)?;
    if socket.closing {
        return None;
    }
    socket.closing = true;
    socket.low_water = None;
    socket.forced_error = Some((kind, message));
    Some((Arc::clone(&socket.sender), socket.abort.clone()))
}

fn finish_failed_socket(target: Option<(Arc<dyn MessageSender>, AbortController)>) {
    if let Some((sender, abort)) = target {
        let _ = sender.close(Some(1000), "");
        abort.abort();
    }
}

fn check_low_water(shared: &Shared, ticket: u64, bytes: usize, messages: usize) {
    let fire = {
        let mut sockets = shared.sockets.lock().unwrap();
        let Some(socket) = sockets.get_mut(&ticket) else {
            return;
        };
        if socket.closing {
            return;
        }
        let Some(threshold) = socket.low_water else {
            return;
        };
        if bytes > threshold as usize || messages >= SEND_FRAMES {
            return;
        }
        socket.low_water = None;
        socket.protocol.clone()
    };
    queue_low_water(shared, ticket, bytes, fire);
}

/// Queue a coalesced `bufferedamountlow` notification outside the 256-frame
/// receive ceiling and without resetting `exactIdleTimeout` (#3003).
fn queue_low_water(shared: &Shared, ticket: u64, bytes: usize, protocol: String) {
    let mut state = shared.state.lock().unwrap();
    if state.retired {
        return;
    }
    let Some(run) = state.running.iter().find(|run| run.ticket == ticket) else {
        return;
    };
    if run.forgotten {
        return;
    }
    let lane = run.lane;
    let elapsed_ms = run.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    let payload = bytes.to_string();
    for done in state.completed[lane].iter_mut() {
        if done.ticket == ticket && done.message {
            if let Outcome::Message(m) = &mut done.outcome {
                if m.event == "bufferedamountlow" {
                    m.data = payload;
                    return;
                }
            }
        }
    }
    state.completed[lane].push_back(Completed {
        cached: false,
        finished_at: std::time::Instant::now(),
        elapsed_ms,
        ticket,
        outcome: Outcome::Message(Message {
            event: "bufferedamountlow".into(),
            data: payload,
            protocol: protocol.into(),
            ..Message::default()
        }),
        bytes: 0,
        message: true,
        stream: Some(crate::StreamKind::Network),
        light: false,
        again: false,
        reply: false,
    });
    if has_ready(&state) {
        wake(&mut state);
    }
}

/// Close the sockets of `tickets` (every one, for `None`) with 1000 before
/// their streams are aborted, as the web JS target's release does: the far
/// side sees a closing handshake, not a dropped connection. The tickets of
/// the sockets it closed.
pub(crate) fn close(shared: &Shared, tickets: Option<&[u64]>) -> Vec<u64> {
    let mut sockets = shared.sockets.lock().unwrap();
    let mut closed = Vec::new();
    for (ticket, socket) in sockets.iter_mut() {
        if !socket.closing && tickets.is_none_or(|t| t.contains(ticket)) {
            socket.closing = true;
            let _ = socket.sender.close(Some(1000), "");
            closed.push(*ticket);
        }
    }
    closed
}

/// A released socket gets one bounded opportunity to finish its close. A host
/// about to suspend waits on the same transport confirmation before returning.
const CLOSE_GRACE: std::time::Duration = std::time::Duration::from_millis(250);

pub(crate) fn release(
    shared: &Shared,
    aborts: Vec<(Option<u64>, AbortController)>,
    suspending: bool,
) {
    let streams: Vec<u64> = aborts.iter().filter_map(|(t, _)| *t).collect();
    // Retain senders before close: the reader may finish and remove its socket
    // while URLSession is still completing the handshake.
    let senders: Vec<_> = {
        let sockets = shared.sockets.lock().unwrap();
        streams
            .iter()
            .filter_map(|ticket| {
                sockets
                    .get(ticket)
                    .map(|socket| (*ticket, socket.sender.clone()))
            })
            .collect()
    };
    let _ = close(shared, Some(&streams));
    let mut later = Vec::new();
    for (ticket, abort) in aborts {
        if let Some((_, sender)) = senders.iter().find(|(t, _)| Some(*t) == ticket) {
            later.push((sender.clone(), abort));
        } else {
            abort.abort();
        }
    }
    if later.is_empty() {
        return;
    }
    let fallback: Vec<_> = later.iter().map(|(_, abort)| abort.clone()).collect();
    let deadline = std::time::Instant::now() + CLOSE_GRACE;
    let finish = move || {
        for (sender, abort) in later {
            let _ =
                sender.wait_close(deadline.saturating_duration_since(std::time::Instant::now()));
            abort.abort();
        }
    };
    if suspending {
        finish();
    } else {
        // A normal gate change does not block the owner's thread on network I/O.
        if std::thread::Builder::new()
            .name("exact-socket-close".into())
            .spawn(finish)
            .is_err()
        {
            fallback.iter().for_each(AbortController::abort);
        }
    }
}

/// What became of one frame.
enum Frame {
    Queued,
    /// Forgotten: release owns the close and its bounded abort, even before
    /// it has marked the socket closing or submitted the close frame.
    Released,
    /// Retired or ended.
    Gone,
    /// The queue is full.
    Overflow,
}

/// Read the open socket `ticket` to its end. Its sender is registered for
/// batches until then.
pub(super) fn read(
    shared: &Arc<Shared>,
    ticket: u64,
    mut socket: Box<dyn MessageSource>,
    limit: usize,
    abort: AbortController,
    quiet: Option<Quiet>,
) {
    let registered_sender = socket.sender();
    if let Some(sender) = registered_sender.clone() {
        let cb_shared = Arc::clone(shared);
        sender.set_drain_callback(Some(Arc::new(move |bytes, messages| {
            check_low_water(&cb_shared, ticket, bytes, messages);
        })));
        let entry = Socket {
            sender,
            abort: abort.clone(),
            closing: false,
            forced_error: None,
            low_water: None,
            protocol: socket.protocol().into(),
        };
        shared.sockets.lock().unwrap().insert(ticket, entry);
    }
    let gone = || failed(FailureKind::Aborted, "the stream was let go");
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let open = Message {
            event: "open".into(),
            protocol: socket.protocol().into(),
            ..Message::default()
        };
        if matches!(frame(shared, ticket, open, limit), Frame::Gone) {
            return gone();
        }
        loop {
            let m = match socket.next_event() {
                Ok(Event::Message(ibex2::stdlib::websocket::Message::Text(data))) => Message {
                    data,
                    protocol: socket.protocol().into(),
                    ..Message::default()
                },
                Ok(Event::Message(ibex2::stdlib::websocket::Message::Binary(bytes))) => Message {
                    protocol: socket.protocol().into(),
                    binary: Some(bytes),
                    ..Message::default()
                },
                Ok(Event::Close {
                    code,
                    reason,
                    was_clean,
                }) => {
                    let mut sockets = shared.sockets.lock().unwrap();
                    if let Some(s) = sockets.get_mut(&ticket) {
                        if let Some((kind, msg)) = s.forced_error.take() {
                            return failed(kind, msg);
                        }
                        s.closing = true;
                        s.low_water = None;
                    }
                    return Outcome::Closed {
                        code,
                        reason,
                        was_clean,
                    };
                }
                Ok(Event::Open { .. } | Event::Error(_)) => continue,
                Err(_) if abort.signal().aborted() => {
                    let forced = shared
                        .sockets
                        .lock()
                        .unwrap()
                        .get_mut(&ticket)
                        .and_then(|s| s.forced_error.take());
                    return match forced {
                        Some((kind, msg)) => failed(kind, msg),
                        None => failed(FailureKind::Aborted, "native request aborted"),
                    };
                }
                // Both transports word a frame over the ceiling so (ibex2
                // `MessageSource::next_event`); the frames before it are queued.
                Err(e) if e.to_string().contains("exceeded its configured limit") => {
                    return failed(
                        FailureKind::Refused,
                        "a message exceeds the response ceiling",
                    )
                }
                Err(e) => {
                    let forced = shared
                        .sockets
                        .lock()
                        .unwrap()
                        .get_mut(&ticket)
                        .and_then(|s| s.forced_error.take());
                    return match forced {
                        Some((kind, msg)) => failed(kind, msg),
                        None => failed(FailureKind::Network, e.to_string()),
                    };
                }
            };
            if let Some(quiet) = &quiet {
                quiet.heard();
            }
            match frame(shared, ticket, m, limit) {
                Frame::Queued | Frame::Released => {}
                // Released, its close on the way: frames are dropped, and the
                // socket is kept until the far side answers or the abort comes,
                // so the close is not cut off.
                Frame::Gone if closing(shared, ticket) => {}
                Frame::Gone => return gone(),
                Frame::Overflow => {
                    return failed(
                        FailureKind::Refused,
                        "socket receive queue exceeds 256 frames or 1 MiB",
                    )
                }
            }
        }
    }))
    .unwrap_or_else(|_| failed(FailureKind::Aborted, "the stream reader panicked"));
    // Its end is settled before the socket is taken down, which may take a while.
    let removed = shared.sockets.lock().unwrap().remove(&ticket);
    if let Some(sender) = registered_sender {
        sender.set_drain_callback(None);
    }
    let run = match (&run, removed.and_then(|s| s.forced_error)) {
        (Outcome::Closed { .. }, _) => run,
        (_, Some((kind, msg))) => failed(kind, msg),
        _ => run,
    };
    let run = Quiet::finish(quiet.as_ref(), run);
    drop(socket);
    complete(shared, ticket, run);
}

/// Whether `ticket`'s socket has sent its close.
fn closing(shared: &Shared, ticket: u64) -> bool {
    let sockets = shared.sockets.lock().unwrap();
    sockets.get(&ticket).is_some_and(|socket| socket.closing)
}

/// Queue one frame behind the ones the runner has not taken: never
/// coalesced. The stream's reservation covers one message up to its ceiling;
/// `RECEIVE_BYTES` is the additional byte allowance.
fn frame(shared: &Shared, ticket: u64, message: Message, limit: usize) -> Frame {
    let mut state = shared.state.lock().unwrap();
    if state.retired {
        return Frame::Gone;
    }
    let Some(run) = state.running.iter().find(|run| run.ticket == ticket) else {
        return Frame::Gone;
    };
    if run.forgotten {
        return Frame::Released;
    }
    let lane = run.lane;
    let elapsed_ms = run.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    let size = |m: &Message| m.binary.as_ref().map_or(m.data.len(), Vec::len);
    let (frames, bytes) = state.completed[lane]
        .iter()
        .filter(|done| done.ticket == ticket && done.message)
        .fold((0, 0usize), |(n, bytes), done| match &done.outcome {
            // `open` and `bufferedamountlow` are not protocol frames.
            Outcome::Message(m) if m.event != "open" && m.event != "bufferedamountlow" => {
                (n + 1, bytes.saturating_add(size(m)))
            }
            _ => (n, bytes),
        });
    if frames >= RECEIVE_FRAMES
        || bytes.saturating_add(size(&message)) > RECEIVE_BYTES.saturating_add(limit)
    {
        return Frame::Overflow;
    }
    exact_runner::stream_timing::received(ticket);
    state.completed[lane].push_back(Completed {
        cached: false,
        finished_at: std::time::Instant::now(),
        elapsed_ms,
        ticket,
        outcome: Outcome::Message(message),
        bytes: 0,
        message: true,
        stream: Some(crate::StreamKind::Network),
        light: false,
        again: false,
        reply: false,
    });
    if has_ready(&state) {
        wake(&mut state);
    }
    Frame::Queued
}

impl Core {
    /// Each listener's address and open connections, by its stream ticket,
    /// read live (LLP 1133.005 D12).
    pub fn listen_reader(&self) -> exact_runner::listen::ListenReader {
        super::listen::reader(self.shared.clone())
    }

    /// Each open socket's buffered bytes and outbound data-frame count, by
    /// stream ticket, read live from its transport: the runner's snapshot at
    /// each turn's start.
    pub fn socket_reader(&self) -> exact_runner::SocketReader {
        let shared = self.shared.clone();
        std::sync::Arc::new(move |ticket| {
            let sockets = shared.sockets.lock().unwrap();
            (sockets.get(&ticket))
                .map(|socket| SocketBuffer {
                    bytes: socket.sender.buffered_amount() as u64,
                    messages: socket.sender.buffered_messages().min(u32::MAX as usize) as u32,
                })
                // A child's stdin queue (LLP 1133.007 D2).
                .or_else(|| {
                    super::super::process::queued(&shared, ticket)
                        .map(|bytes| SocketBuffer { bytes, messages: 0 })
                })
        })
    }

    /// Close and fail open socket `ticket` with terminal `Outcome::Failed`
    /// because accepted data frames were discarded (e.g. a refused commit;
    /// LLP 1016.000 D7, #3003). Preserves a pre-existing peer or app close.
    pub fn fail_socket(&self, ticket: u64, kind: FailureKind, message: String) {
        let target = {
            let mut sockets = self.shared.sockets.lock().unwrap();
            fail_socket_locked(&mut sockets, ticket, kind, message)
        };
        finish_failed_socket(target);
    }

    /// Send one mutation's, mapper's, or answer's socket batch whose commit
    /// stood (LLP 1016.000 D7, #3003). Each socket in a multi-socket batch is
    /// validated and published independently: a full, closed, or errored socket
    /// is latched closed and fails with a terminal `error` event while healthy
    /// sibling sockets still send.
    pub fn socket(&self, batch: &SocketSend) -> SocketPublished {
        // A listener's, by connection (LLP 1133.005 D6).
        if batch.ops.iter().any(|(_, _, op)| op.connection().is_some()) {
            return match super::listen::send(&self.shared, batch) {
                Ok(sent) => SocketPublished::ok(sent),
                Err(why) => {
                    let mut tickets = Vec::new();
                    for (t, ..) in &batch.ops {
                        if !tickets.contains(t) {
                            tickets.push(*t);
                        }
                    }
                    SocketPublished {
                        sent: Vec::new(),
                        refused: tickets.into_iter().map(|t| (t, why.clone())).collect(),
                    }
                }
            };
        }
        let not_open = || "InvalidStateError: the socket is not open".to_string();
        let mut published = SocketPublished::default();
        let (children, ops): (Vec<_>, Vec<_>) = (batch.ops.iter())
            .map(|(ticket, _, op)| (*ticket, op))
            .partition(|(_, op)| matches!(op, SocketOp::Process { .. }));
        if !children.is_empty() {
            let mut tickets = Vec::new();
            for &(t, _) in &children {
                if !tickets.contains(&t) {
                    tickets.push(t);
                }
            }
            let children_wanted = {
                let state = self.shared.state.lock().unwrap();
                !state.retired
                    && tickets
                        .iter()
                        .all(|t| state.running.iter().any(|r| r.ticket == *t && !r.forgotten))
            };
            if !children_wanted {
                for t in tickets {
                    published.refused.push((t, not_open()));
                }
            } else if let Err(why) = super::super::process::check(&self.shared, &children) {
                for t in tickets {
                    published.refused.push((t, why.clone()));
                }
            } else {
                published
                    .sent
                    .extend(super::super::process::send(&self.shared, &children));
            }
        }
        if ops.is_empty() {
            return published;
        }
        // Group WebSocket ops by ticket in first-appearance order for per-socket isolation.
        let mut groups: Vec<(u64, Vec<&SocketOp>)> = Vec::new();
        for (ticket, op) in ops {
            if let Some((_, list)) = groups.iter_mut().find(|(t, _)| *t == ticket) {
                list.push(op);
            } else {
                groups.push((ticket, vec![op]));
            }
        }
        let wanted: Vec<bool> = {
            let state = self.shared.state.lock().unwrap();
            groups
                .iter()
                .map(|(t, _)| {
                    !state.retired
                        && state
                            .running
                            .iter()
                            .any(|run| run.ticket == *t && !run.forgotten)
                })
                .collect()
        };
        let mut to_fail = Vec::new();
        let mut low_water_ready = Vec::new();
        {
            let mut sockets = self.shared.sockets.lock().unwrap();
            for ((ticket, ticket_ops), is_wanted) in groups.into_iter().zip(wanted) {
                if !is_wanted {
                    published.refused.push((ticket, not_open()));
                    continue;
                }
                let Some(socket) = sockets.get(&ticket).filter(|s| !s.closing) else {
                    published.refused.push((ticket, not_open()));
                    continue;
                };
                let data_bytes: usize = ticket_ops
                    .iter()
                    .filter(|op| op.is_data_frame())
                    .map(|op| op.size())
                    .sum();
                let data_frames = ticket_ops.iter().filter(|op| op.is_data_frame()).count();
                if data_frames > 0 {
                    let over = if socket.sender.buffered_amount() + data_bytes > SEND_BYTES {
                        Some("QuotaExceededError: socket buffer exceeds 1 MiB".to_string())
                    } else if socket.sender.buffered_messages() + data_frames > SEND_FRAMES {
                        Some("QuotaExceededError: socket buffer exceeds 256 frames".to_string())
                    } else {
                        None
                    };
                    if let Some(why) = over {
                        published.refused.push((ticket, why.clone()));
                        if let Some(target) =
                            fail_socket_locked(&mut sockets, ticket, FailureKind::Refused, why)
                        {
                            to_fail.push(target);
                        }
                        continue;
                    }
                }
                let mut sent_frames: u64 = 0;
                let mut failed_why: Option<(FailureKind, String)> = None;
                for (done, op) in ticket_ops.iter().enumerate() {
                    let Some(socket) = sockets.get_mut(&ticket) else {
                        failed_why = Some((FailureKind::Refused, not_open()));
                        break;
                    };
                    let sent = match op {
                        SocketOp::Text(text) => socket.sender.send_text(text),
                        SocketOp::Binary(bytes) => socket.sender.send_binary(bytes),
                        SocketOp::Close { code, reason } => {
                            socket.closing = true;
                            socket.low_water = None;
                            socket.sender.close(Some(*code), reason)
                        }
                        SocketOp::NotifyWhenLow(threshold) => {
                            if !socket.closing {
                                socket.low_water = Some(
                                    socket
                                        .low_water
                                        .map_or(*threshold, |cur| cur.max(*threshold)),
                                );
                            }
                            Ok(())
                        }
                        SocketOp::Line { .. } | SocketOp::End { .. } => {
                            failed_why = Some((FailureKind::Refused, not_open()));
                            break;
                        }
                        SocketOp::Process { .. } => Ok(()),
                    };
                    if let Err(e) = sent {
                        let why = format!("{e} (after {done} of {} operations)", ticket_ops.len());
                        failed_why = Some((FailureKind::Network, why));
                        break;
                    }
                    if op.is_data_frame() {
                        sent_frames += 1;
                    }
                }
                if let Some((kind, why)) = failed_why {
                    published.refused.push((ticket, why.clone()));
                    if let Some(target) = fail_socket_locked(&mut sockets, ticket, kind, why) {
                        to_fail.push(target);
                    }
                    continue;
                }
                if let Some(socket) = sockets.get_mut(&ticket) {
                    let buffered = socket.sender.buffered_amount();
                    published.sent.push((ticket, sent_frames, buffered as u64));
                    if !socket.closing {
                        if let Some(threshold) = socket.low_water {
                            if buffered <= threshold as usize
                                && socket.sender.buffered_messages() < SEND_FRAMES
                            {
                                socket.low_water = None;
                                low_water_ready.push((ticket, buffered, socket.protocol.clone()));
                            }
                        }
                    }
                }
            }
        }
        for target in to_fail {
            finish_failed_socket(Some(target));
        }
        for (ticket, bytes, protocol) in low_water_ready {
            queue_low_water(&self.shared, ticket, bytes, protocol);
        }
        published
    }
}

#[cfg(test)]
#[path = "socket_tests.rs"]
mod tests;
