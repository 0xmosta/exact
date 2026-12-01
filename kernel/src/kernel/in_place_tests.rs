//! `Kernel::hold_in_place`: a route a commit shows in place of another waits for its block (LLP 1123, "A route in
//! place of another").
use super::super::owner::tests::{children, create};
use super::*;
use crate::id::Offer;
use crate::kernel::{BlockAxis, HostBlock};
use crate::txn::CommitReceipt;
use crate::wire::Op;

/// 1 the navigation root, 2 its stack's root route (the list), 3 the route above it (the detail), 4 a box in 3;
/// the owner layout `on`, and the stack showing its detail in place.
fn stack(on: bool) -> Kernel {
    let mut k = Kernel::with_monospace();
    k.set_owner_layout(on);
    let mut ops = create(1..=4);
    ops.extend([route(2), route(3)]);
    ops.extend([children(1, &[2, 3]), children(3, &[4])]);
    ops.push(Op::AttachRoot { id: 1 });
    k.apply(1, 0, &ops).unwrap();
    assert!(!k.set_stack_in_place(2, true).unwrap());
    k
}

fn route(id: ViewId) -> Op {
    Op::SetProp {
        id,
        prop: PropId::NavigationKey,
        value: id.to_string().as_str().into(),
    }
}

/// A commit that puts `detail` (made anew, with a box `inner` in it) above the list in 3's place, or above 3.
fn commit(k: &mut Kernel, stack: &[ViewId], detail: ViewId, inner: ViewId) -> CommitReceipt {
    let mut ops = create([detail, inner]);
    ops.extend([
        route(detail),
        children(detail, &[inner]),
        children(1, stack),
    ]);
    k.apply(1, 1, &ops).unwrap()
}

fn hold(k: &mut Kernel, receipt: &CommitReceipt) -> Vec<ViewId> {
    k.hold_in_place(&receipt.created, &receipt.touched)
}

fn block() -> Option<HostBlock> {
    Some(HostBlock {
        tactic: Default::default(),
        width: BlockAxis::Is(500.0),
        height: BlockAxis::Is(700.0),
    })
}

/// The route a commit shows in place of the detail waits, its subtree with it, and its first block ends the wait: the
/// layout after the block lays it out, and the next commit holds nothing more.
#[test]
fn a_route_in_place_of_another_waits_for_its_first_block() {
    let mut k = stack(true);
    let receipt = commit(&mut k, &[2, 5], 5, 6);
    assert_eq!(hold(&mut k, &receipt), vec![5]);
    assert!(k.inside_pending(5) && k.inside_pending(6));
    assert!(!k.inside_pending(2));
    k.compute_layout(1, Offer::definite(800.0, 700.0)).unwrap();
    assert!(k.laid_out_frame(k.node(6).unwrap().key).is_none());
    k.set_host_block(5, block()).unwrap();
    assert!(!k.inside_pending(6));
    k.compute_layout(1, Offer::definite(800.0, 700.0)).unwrap();
    assert!(k.laid_out_frame(k.node(6).unwrap().key).is_some());
    let next = commit(&mut k, &[2, 5, 7], 7, 8);
    assert!(
        hold(&mut k, &next).is_empty(),
        "a route pushed above the detail is no route in place"
    );
}

/// Nothing waits with the owner layout off, in a stack that does not show its detail in place (a collapsed split,
/// where the detail arrives as a push), or for a route that has its block already.
#[test]
fn only_a_route_shown_in_place_without_a_block_waits() {
    let mut off = stack(false);
    let receipt = commit(&mut off, &[2, 5], 5, 6);
    assert!(hold(&mut off, &receipt).is_empty());
    assert!(!off.inside_pending(5));

    let mut collapsed = stack(true);
    assert!(!collapsed.set_stack_in_place(2, false).unwrap());
    let receipt = commit(&mut collapsed, &[2, 5], 5, 6);
    assert!(hold(&mut collapsed, &receipt).is_empty());

    let mut kept = stack(true);
    kept.set_host_block(3, block()).unwrap();
    let receipt = kept.apply(1, 1, &[children(1, &[2, 3])]).unwrap();
    assert!(
        hold(&mut kept, &receipt).is_empty(),
        "3 was made by an earlier commit"
    );
}

/// A route that waits stops waiting at the next commit that changes its stack, laid out in flow as a route its host
/// never placed is, so no route waits for a block its host will not give.
#[test]
fn a_wait_ends_when_its_stack_changes_again() {
    let mut k = stack(true);
    let receipt = commit(&mut k, &[2, 5], 5, 6);
    assert_eq!(hold(&mut k, &receipt), vec![5]);
    let unrelated = k.apply(1, 2, &[children(5, &[6])]).unwrap();
    assert!(hold(&mut k, &unrelated).is_empty());
    assert!(
        k.inside_pending(6),
        "a commit that leaves the stack alone keeps the wait"
    );
    let receipt = commit(&mut k, &[2, 5, 7], 7, 8);
    hold(&mut k, &receipt);
    assert!(!k.inside_pending(6));
}

/// A stack said off while its route waits (a split whose columns move, which could not place the route) ends the wait,
/// and the call says so, since the next layout must lay the route out.
#[test]
fn a_stack_said_off_ends_its_wait() {
    let mut k = stack(true);
    let receipt = commit(&mut k, &[2, 5], 5, 6);
    assert_eq!(hold(&mut k, &receipt), vec![5]);
    assert!(k.set_stack_in_place(2, false).unwrap());
    assert!(!k.inside_pending(6));
    k.compute_layout(1, Offer::definite(800.0, 700.0)).unwrap();
    assert!(k.laid_out_frame(k.node(6).unwrap().key).is_some());
    assert!(
        !k.set_stack_in_place(2, false).unwrap(),
        "nothing waits any more"
    );
}

/// A commit that makes the detail and a route above it (a deep link to the detail's own page) holds both: the split
/// places the top without a transition, and the detail only as a pop shows it. A route presented over the column is no
/// part of it, so under a new sheet only the new detail waits.
#[test]
fn each_route_of_a_column_made_with_its_base_waits() {
    let mut k = stack(true);
    let mut ops = create([5, 6]);
    ops.extend([route(5), route(6), children(1, &[2, 5, 6])]);
    let receipt = k.apply(1, 1, &ops).unwrap();
    assert_eq!(hold(&mut k, &receipt), vec![5, 6]);
    assert!(k.set_stack_in_place(2, false).unwrap());
    assert!(
        !k.inside_pending(5) && !k.inside_pending(6),
        "a stack told off releases its whole column"
    );

    let mut k = stack(true);
    let mut ops = create([5, 7]);
    let modal = Op::SetProp {
        id: 7,
        prop: PropId::NavigationPresentation,
        value: "modal".into(),
    };
    ops.extend([route(5), route(7), modal, children(1, &[2, 5, 7])]);
    let receipt = k.apply(1, 1, &ops).unwrap();
    assert_eq!(hold(&mut k, &receipt), vec![5]);
}
