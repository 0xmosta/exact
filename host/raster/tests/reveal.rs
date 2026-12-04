//! LLP 1145 D6 core raster policy: reveal priority, 16-slot reserve, demotion
//! on expiry, cold eviction, delivery snapshots, and sequence-checked waits.
use exact_raster::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread;
use std::time::{Duration, Instant};

fn demand(view: u64, source: u64, side: u32, priority: Priority, rank: u32) -> Demand {
    let stride = u64::from(side) * 4;
    Demand {
        view: ViewKey {
            view,
            generation: 1,
        },
        key: RasterKey {
            source,
            generation: 1,
            pixels: PixelSize {
                width: side,
                height: side,
            },
            variant: variant::SRGB8,
            crop: Crop::default(),
        },
        metadata: Metadata {
            natural: PixelSize {
                width: side,
                height: side,
            },
            encoded_bytes: 1024,
            header_bytes: 64,
        },
        cost: DecodeCost::checked(stride, side, stride, 0).unwrap(),
        priority,
        rank,
    }
}

#[test]
fn reveal_preempts_ordinary_work_across_sessions_within_running_limit() {
    let gate = Gate::with_limits(2, DELIVERY_CELLS);
    let a = gate.session();
    let b = gate.session();

    let ord_a = a.request(demand(1, 1, 64, Priority::Visible, 0)).unwrap();
    let _ord_a2 = a.request(demand(2, 2, 64, Priority::Visible, 0)).unwrap();
    let rev_b = b
        .request_reveal(demand(3, 3, 64, Priority::Visible, 50))
        .unwrap();

    // First permit goes to session B's reveal even though session A has rank-0 visible work.
    let p1 = gate.next_decode().unwrap();
    assert_eq!(p1.session_id(), b.id());
    assert_eq!(p1.key().source, 3);
    assert_eq!(b.status(rev_b), Some(RequestStatus::Decoding));

    // Second permit fills remaining running slot with session A's ordinary work.
    let p2 = gate.next_decode().unwrap();
    assert_eq!(p2.session_id(), a.id());
    assert_eq!(p2.key().source, 1);
    assert_eq!(a.status(ord_a), Some(RequestStatus::Decoding));

    // Running limit (2) is strictly preserved even if another reveal arrives.
    let _rev_b2 = b
        .request_reveal(demand(4, 4, 64, Priority::Visible, 0))
        .unwrap();
    assert!(gate.next_decode().is_none());

    // As soon as a running permit completes, the queued reveal runs ahead of A's remaining ordinary job.
    let bytes = p2.cost().output_bytes;
    p2.complete(
        (),
        ResidentBytes {
            output: bytes,
            copy: 0,
        },
    )
    .unwrap();
    let p3 = gate.next_decode().unwrap();
    assert_eq!(p3.session_id(), b.id());
    assert_eq!(p3.key().source, 4);
    p1.fail();
    p3.fail();
}

#[test]
fn new_reveal_succeeds_after_expired_reveal_while_ordinary_admission_is_full() {
    let gate = Gate::with_limits(2, DELIVERY_CELLS);
    let session = gate.session();

    // Fill all 64 ordinary pending places.
    for i in 1..=(PENDING_JOBS as u64) {
        session
            .request(demand(i, i, 32, Priority::Visible, i as u32))
            .unwrap();
    }
    assert_eq!(
        session.request(demand(999, 999, 32, Priority::Visible, 0)),
        Err(Refusal::QueueFull)
    );

    // Admit all 16 reveal reserve places despite ordinary being full.
    let mut first_reveal = Vec::new();
    for i in 0..(REVEAL_PENDING_JOBS as u64) {
        let id = 1000 + i;
        first_reveal.push(
            session
                .request_reveal(demand(id, id, 32, Priority::Visible, i as u32))
                .unwrap(),
        );
    }
    assert_eq!(
        session.request_reveal(demand(1999, 1999, 32, Priority::Visible, 0)),
        Err(Refusal::QueueFull)
    );

    // Expire the first reveal: ordinary is full, so all 16 queued reveal
    // entries are ejected back to ordinary admission, freeing the reserve.
    let ejected = session.detach_all_reveals();
    assert_eq!(ejected.len(), REVEAL_PENDING_JOBS);
    for req in &first_reveal {
        assert_eq!(
            session.status(*req),
            Some(RequestStatus::Failed(Refusal::QueueFull))
        );
    }

    // A brand-new reveal succeeds immediately while ordinary is still full.
    let mut second_reveal = Vec::new();
    for i in 0..(REVEAL_PENDING_JOBS as u64) {
        let id = 2000 + i;
        second_reveal.push(
            session
                .request_reveal(demand(id, id, 32, Priority::Visible, i as u32))
                .unwrap(),
        );
    }
    assert_eq!(second_reveal.len(), REVEAL_PENDING_JOBS);
    // Clean up requeued entries via cancel.
    for req in first_reveal {
        assert!(session.cancel(req));
        assert_eq!(session.status(req), None);
    }
}

#[test]
fn expired_reveal_takes_ordinary_slot_when_room_exists_and_keeps_subscribers() {
    let gate = Gate::with_limits(2, DELIVERY_CELLS);
    let session = gate.session();

    let rev = session
        .request_reveal(demand(1, 100, 32, Priority::Visible, 10))
        .unwrap();
    // An ordinary subscriber joins the reveal entry.
    let ord = session
        .request(demand(2, 100, 32, Priority::Overscan, 50))
        .unwrap();

    // Detaching reveal interest demotes the entry to Ordinary since ordinary < 64.
    let ejected = session.detach_reveal(rev);
    assert!(ejected.is_empty());
    assert_eq!(session.status(rev), Some(RequestStatus::Queued));
    assert_eq!(session.status(ord), Some(RequestStatus::Queued));

    // Reveal reserve is completely free again (all 16 slots available).
    for i in 0..(REVEAL_PENDING_JOBS as u64) {
        let id = 500 + i;
        session
            .request_reveal(demand(id, id, 32, Priority::Visible, i as u32))
            .unwrap();
    }
}

#[test]
fn reveal_joins_existing_queued_and_running_work_without_duplicating() {
    let gate = Gate::with_limits(2, DELIVERY_CELLS);
    let session = gate.session();

    let ord_low = session
        .request(demand(1, 1, 32, Priority::Overscan, 100))
        .unwrap();
    let _ord_high = session
        .request(demand(2, 2, 32, Priority::Visible, 0))
        .unwrap();

    // Reveal joins source 1 (currently low-priority ordinary) and promotes it.
    let rev_join = session
        .request_reveal(demand(3, 1, 32, Priority::Visible, 0))
        .unwrap();
    assert_ne!(ord_low, rev_join);

    let p = gate.next_decode().unwrap();
    assert_eq!(p.key().source, 1);

    // Another reveal joins the already-running decode without starting a second job.
    let _rev_running = session
        .request_reveal(demand(4, 1, 32, Priority::Visible, 0))
        .unwrap();
    let bytes = p.cost().output_bytes;
    p.complete(
        42u32,
        ResidentBytes {
            output: bytes,
            copy: 0,
        },
    )
    .unwrap();

    // Take delivery snapshot frees cell; all subscribers can take leases.
    let (taken_req, _, lease1) = session.take_next_delivery().unwrap();
    assert_eq!(lease1.payload::<u32>(), Some(&42));
    assert_eq!(session.stats().delivery_cells, 0);
    assert!(session.take_next_delivery().is_none());
    for req in [ord_low, rev_join] {
        if req != taken_req {
            assert!(session.take_ready(req).is_some());
        }
    }
}

#[test]
fn running_reveal_keeps_its_class_until_released_and_evicts_cold_off_presenter() {
    let gate = Gate::with_limits(2, DELIVERY_CELLS);
    let session = gate.session_with_budget(SESSION_BYTES);

    // Fill almost all 32 MiB budget with cold 16 MiB entries (2048x2048x4 = 16 MiB).
    let d1 = demand(1, 1, 2048, Priority::Visible, 0);
    let r1 = session.request(d1).unwrap();
    let p1 = gate.next_decode().unwrap();
    let b1 = p1.cost().output_bytes;
    let dropped_on_worker = Arc::new(AtomicBool::new(false));
    let flag_c = dropped_on_worker.clone();
    let gate_c = gate.clone();
    let session_c = session.clone();

    // Put payload in p1 on main, then cancel r1 so it becomes cold.
    // We check eviction happens on the spawned worker thread.
    let main_tid = thread::current().id();
    struct NotMain(Arc<AtomicBool>, thread::ThreadId);
    impl Drop for NotMain {
        fn drop(&mut self) {
            if thread::current().id() != self.1 {
                self.0.store(true, Ordering::SeqCst);
            }
        }
    }
    p1.complete(
        NotMain(flag_c, main_tid),
        ResidentBytes {
            output: b1,
            copy: 0,
        },
    )
    .unwrap();
    assert!(session.take_ready(r1).is_some());
    assert!(session.cancel(r1));
    assert_eq!(session.stats().cold_bytes, b1);

    // Reveal wants 16 MiB output + 16 MiB scratch = 32 MiB peak -> must evict cold entry!
    let _rev = session
        .request_reveal(demand(2, 2, 2048, Priority::Visible, 0))
        .unwrap();

    let handle = thread::spawn(move || {
        let permit = gate_c.next_decode().unwrap();
        assert_eq!(permit.key().source, 2);
        // Detaching reveal while running keeps its Reveal admission class until released.
        assert!(session_c.detach_all_reveals().is_empty());
        let out = permit.cost().output_bytes;
        permit
            .complete(
                99u32,
                ResidentBytes {
                    output: out,
                    copy: 0,
                },
            )
            .unwrap();
    });
    handle.join().unwrap();
    assert!(dropped_on_worker.load(Ordering::SeqCst));
    assert_eq!(session.stats().cold_bytes, 0);
}

#[test]
fn sequence_wait_wakes_on_completion_budget_wait_and_host_notify() {
    let gate = Gate::with_limits(2, DELIVERY_CELLS);
    let session = gate.session();

    // 1. Host notify wakes wait immediately.
    let seen = session.session_sequence();
    let s2 = session.clone();
    let t = thread::spawn(move || {
        s2.notify_session();
    });
    let next = session.wait_session_since(seen, Duration::from_millis(500));
    t.join().unwrap();
    assert_ne!(next, seen);

    // 2. Timeout returns cleanly on monotonic clock when nothing wakes.
    let seen = session.session_sequence();
    let start = Instant::now();
    let same = session.wait_session_since(seen, Duration::from_millis(4));
    assert_eq!(same, seen);
    assert!(start.elapsed() >= Duration::from_millis(3));

    // 3. Budget park wakes presenter immediately.
    let big = demand(1, 1, 2048, Priority::Visible, 0); // 16 MiB output
    let r_pin = session.request(big).unwrap();
    let p_pin = gate.next_decode().unwrap();
    let b_pin = p_pin.cost().output_bytes;
    p_pin
        .complete(
            1u32,
            ResidentBytes {
                output: b_pin,
                copy: 0,
            },
        )
        .unwrap();
    let _held_lease = session.take_ready(r_pin).unwrap(); // 16 MiB pinned (non-evictable)

    // Reveal needing 32 MiB peak (16 MiB out + 16 MiB scratch) cannot fit -> parks WaitingBudget.
    let r_rev = session
        .request_reveal(demand(2, 2, 2048, Priority::Visible, 0))
        .unwrap();
    let seen = session.session_sequence();
    assert!(gate.next_decode().is_none());
    assert_eq!(session.status(r_rev), Some(RequestStatus::WaitingBudget));
    assert_ne!(session.session_sequence(), seen);
}
