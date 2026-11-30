use exact_raster::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

const MIB: u64 = 1024 * 1024;

fn ranked_demand(view: u64, source: u64, output_mib: u64, priority: Priority, rank: u32) -> Demand {
    let pixels = PixelSize {
        width: 256,
        height: (output_mib * 1024) as u32,
    };
    Demand {
        view: ViewKey {
            view,
            generation: 1,
        },
        key: RasterKey {
            source,
            generation: 1,
            pixels,
            variant: variant::SRGB8,
            crop: Crop::default(),
        },
        metadata: Metadata {
            natural: PixelSize {
                width: 4000,
                height: 2000,
            },
            encoded_bytes: 100,
            header_bytes: 33,
        },
        cost: DecodeCost::checked(1024, pixels.height, 0, 0).unwrap(),
        priority,
        rank,
    }
}

struct Backing {
    _charge: AllocationCharge,
    drops: Arc<AtomicUsize>,
}
impl Drop for Backing {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

fn complete(permit: DecodePermit, drops: &Arc<AtomicUsize>) {
    let bytes = permit.cost().output_bytes;
    let payload = Arc::new(Backing {
        _charge: permit.allocation_charge(),
        drops: drops.clone(),
    });
    assert!(permit
        .complete(
            payload,
            ResidentBytes {
                output: bytes,
                copy: 0,
            },
        )
        .unwrap());
}

#[test]
fn visible_and_overscan_entries_admit_in_rank_order_regardless_of_creation_order() {
    let gate = Gate::with_limits(1, DELIVERY_CELLS);
    let session = gate.session();
    let specs = [
        (1, Priority::Overscan, 0),
        (2, Priority::Visible, 500),
        (3, Priority::Visible, 10),
        (4, Priority::Visible, 10),
        (5, Priority::Overscan, 200),
        (6, Priority::Overscan, 5),
    ];
    for (id, priority, rank) in specs {
        session
            .request(ranked_demand(id, id, 1, priority, rank))
            .unwrap();
    }
    let mut order = Vec::new();
    while let Some(permit) = gate.next_decode() {
        order.push(permit.key().source);
        drop(permit);
    }
    assert_eq!(
        order,
        [3, 4, 2, 1, 6, 5],
        "Visible beats Overscan, lower rank beats higher rank, ties break by creation order"
    );
}

#[test]
fn updating_demand_promotes_queued_request_in_place_without_cancelling_active_decode() {
    let gate = Gate::with_limits(2, DELIVERY_CELLS);
    let session = gate.session();
    let d1 = ranked_demand(1, 1, 1, Priority::Visible, 100);
    let d2 = ranked_demand(2, 2, 1, Priority::Visible, 500);
    let d3 = ranked_demand(3, 3, 1, Priority::Overscan, 900);
    let r1 = session.request(d1).unwrap();
    let _r2 = session.request(d2).unwrap();
    let r3 = session.request(d3).unwrap();

    // Start decoding source 1 (lowest rank currently).
    let active = gate.next_decode().unwrap();
    assert_eq!(active.key().source, 1);

    // Demoting the in-flight request updates its demand in place without cancelling it.
    let updated_active = session
        .request(Demand {
            priority: Priority::Overscan,
            rank: 800,
            ..d1
        })
        .unwrap();
    assert_eq!(updated_active, r1);
    assert!(!active.is_cancelled());
    assert_eq!(session.status(r1), Some(RequestStatus::Decoding));

    // Promoting queued source 3 keeps its RequestId and moves it ahead of source 2.
    let updated_queued = session
        .request(Demand {
            priority: Priority::Visible,
            rank: 5,
            ..d3
        })
        .unwrap();
    assert_eq!(updated_queued, r3);

    // Deduplicated key inherits the best (priority, rank) across subscribers,
    // and reverts when the higher-priority subscriber cancels.
    let d4_far = ranked_demand(4, 4, 1, Priority::Overscan, 400);
    let d4_near = ranked_demand(5, 4, 1, Priority::Visible, 20);
    session.request(d4_far).unwrap();
    let near = session.request(d4_near).unwrap();

    let second = gate.next_decode().unwrap();
    assert_eq!(second.key().source, 3, "promoted queued view wins");
    drop(second);

    // Cancel the near subscriber on source 4 before admission: source 4 falls back
    // to Overscan and yields to source 2 (Visible, rank 500).
    assert!(session.cancel(near));
    let third = gate.next_decode().unwrap();
    assert_eq!(third.key().source, 2);
    drop(third);

    let fourth = gate.next_decode().unwrap();
    assert_eq!(fourth.key().source, 4);
    drop(fourth);
    drop(active);
}

#[test]
fn reclaimed_cold_bytes_admit_lower_rank_visible_before_smaller_higher_rank_and_overscan() {
    let gate = Gate::with_limits(2, DELIVERY_CELLS);
    let session = gate.session();
    let drops = Arc::new(AtomicUsize::new(0));
    let old = session
        .request(ranked_demand(1, 1, 28, Priority::Visible, 0))
        .unwrap();
    complete(gate.next_decode().unwrap(), &drops);
    drop(session.take_ready(old).unwrap());
    assert!(session.cancel(old));
    assert_eq!(session.stats().cold_bytes, 28 * MIB);

    // Source 2 (Visible, rank 500, 4 MiB) and source 4 (Overscan, rank 0, 2 MiB)
    // both fit in the 4 MiB free space, while source 3 (Visible, rank 10, 8 MiB)
    // requires evicting the cold entry.
    let higher_rank = session
        .request(ranked_demand(2, 2, 4, Priority::Visible, 500))
        .unwrap();
    let lower_rank = session
        .request(ranked_demand(3, 3, 8, Priority::Visible, 10))
        .unwrap();
    let overscan = session
        .request(ranked_demand(4, 4, 2, Priority::Overscan, 0))
        .unwrap();

    let first = gate.next_decode().unwrap();
    assert_eq!(
        first.key().source,
        3,
        "evict cold bytes for lower-rank visible before admitting smaller higher-rank or overscan"
    );
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    assert_eq!(session.stats().evicted, 1);
    assert_eq!(session.status(lower_rank), Some(RequestStatus::Decoding));
    assert_eq!(session.status(higher_rank), Some(RequestStatus::Queued));
    assert_eq!(session.status(overscan), Some(RequestStatus::Queued));

    let second = gate.next_decode().unwrap();
    assert_eq!(second.key().source, 2);
    drop(first);
    drop(second);
    let third = gate.next_decode().unwrap();
    assert_eq!(third.key().source, 4);
    drop(third);
}
