//! `Kernel::edge_scrollers`: the scroller each owner registers on its top and bottom (LLP 1123, the
//! insets model's rule 4).
use super::*;

/// The owner 2's registered scrollers, top then bottom.
fn registered(k: &Kernel) -> [Option<ViewId>; 2] {
    let all = k.edge_scrollers();
    all.iter()
        .find(|(owner, _)| *owner == 2)
        .expect("2 is an owner")
        .1
}

fn prop(id: ViewId, prop: crate::PropId, value: &str) -> Op {
    Op::SetProp {
        id,
        prop,
        value: value.into(),
    }
}

#[test]
fn the_first_scroller_meeting_each_edges_band_registers_there() {
    // The short list 3 meets the top band and the list 4 below it the bottom one
    let short = scroller(&[(StyleId::FlexGrow, "0"), (StyleId::Height, "300")]);
    let k = holding(&[(3, short), (4, scroller(&[]))], None);
    assert_eq!(registered(&k), [Some(3), Some(4)]);
    // Under a header the list meets only the bottom band: no scroller registers on the top
    let header = vec![(StyleId::Height, "50")];
    let k = holding(&[(3, header), (4, scroller(&[]))], None);
    assert_eq!(registered(&k), [None, Some(4)]);
}

#[test]
fn a_scroller_registers_where_it_meets_the_band_though_it_reaches_none_of_it() {
    let bottom_only = scroller(&reach("bottom"));
    let k = holding(&[(3, bottom_only)], None);
    assert_eq!(terms(&k, 3).reach[0], 0.0);
    assert_eq!(registered(&k), [Some(3), Some(3)]);
}

#[test]
fn a_hidden_or_sideways_scroller_is_passed_over() {
    let hidden = scroller(&[(StyleId::Display, "none")]);
    let k = holding(&[(3, hidden), (4, scroller(&[]))], None);
    assert_eq!(registered(&k), [Some(4), Some(4)]);
    let sideways = vec![
        (StyleId::OverflowX, "scroll"),
        (StyleId::OverflowY, "hidden"),
        (StyleId::Height, "300"),
    ];
    let k = holding(&[(3, sideways), (4, scroller(&[]))], None);
    assert_eq!(registered(&k), [None, Some(4)]);
}

#[test]
fn navigation_scroll_names_the_registered_scroller_on_both_edges() {
    // The root names the second list, which does not meet the top band, and it registers on both edges
    let short = scroller(&[(StyleId::FlexGrow, "0"), (StyleId::Height, "300")]);
    let mut k = holding(&[(3, short), (4, scroller(&[]))], None);
    let names = [
        prop(2, crate::PropId::NavigationScroll, "list"),
        prop(4, crate::PropId::Id, "list"),
        prop(3, crate::PropId::Id, "plain"),
    ];
    k.apply(0, 9, &names).unwrap();
    assert_eq!(registered(&k), [Some(4), Some(4)]);
    // A name on a box that does not scroll registers none, on either edge
    k.apply(
        0,
        10,
        &[
            prop(4, crate::PropId::Id, "other"),
            prop(3, crate::PropId::Id, "list"),
        ],
    )
    .unwrap();
    k.apply(
        0,
        11,
        &[style(3, vec![], &[(StyleId::OverflowY, "visible")])],
    )
    .unwrap();
    lay_out(&mut k);
    assert_eq!(registered(&k), [None, None]);
}
