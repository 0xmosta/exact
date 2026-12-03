//! `lower-header-no-bar` and `lower-header-unplaced`: a route's first
//! `header` read as the iOS navigation bar reads it (LLP 1075.003 §9.10,
//! LLP 1116 D6).

use super::header_face::{face, hidden_visibility, interactive_text, readout_part};
use super::{computed, has, literal, nested_header, title, TextStyles, BOXES};
use crate::controls::literals;
use crate::prose::lowers_to_text;
use crate::{tags, LowerError};
use contract_checking::{Site, Structure, Visit};
use contract_syntax::class::{leaves, ClassLeaf};
use contract_syntax::{Attr, Expr, Span, StyleDecl};
use exact_kernel::NodeType;
use std::collections::BTreeSet;
use std::rc::Rc;

#[path = "header_badge.rs"]
mod header_badge;
#[path = "header_group.rs"]
mod header_group;
use header_badge::badge_face;
use header_group::title_group;

/// What the iOS bar makes of one node in a route's header.
pub(super) enum Part {
    /// An `if`, `for`, `match`, use or slot, or a computed role or type: the benefit of the doubt.
    Doubt,
    /// Not shown in the header on any host: `display="none"`, or a popover
    /// or dialog, which shows over the page when it opens.
    Hidden,
    /// `text role="heading"`: the bar's title. An `aria-level` with no role
    /// is not one (LLP 1115.000 D12.5), there or to the bar.
    Heading,
    /// Another text node: the subtitle when it is the first with words after the heading.
    Text,
    /// `input type="search"`: the bar's search field.
    Search,
    /// `role="tablist"`: the bar's segmented control.
    Tablist,
    /// A button that presses, or commands a popover or a dialog: a bar item.
    Pressable,
    /// `role="status"`: a readout, a bar item that nothing presses (LLP
    /// 1075.003 §9.15), what it holds its face.
    Status,
    /// A plain box, walked into.
    Box,
    /// Anything else.
    Other,
}

pub(super) fn part(node: Visit<'_>) -> Part {
    let Some((tag, _, attrs)) = node.element() else {
        return Part::Doubt;
    };
    // A popover or dialog shows over the page when opened, not in the bar.
    if literal(attrs, "display") == Some("none") || top_layer(tag, attrs).is_some() {
        return Part::Hidden;
    }
    if computed(attrs, "display") {
        return Part::Doubt;
    }
    if tag == "input" {
        if let Some(kind) = attrs.iter().rev().find(|attr| attr.name == "type") {
            let Some(values) = literals(&kind.value) else {
                return Part::Doubt;
            };
            let searches = values
                .iter()
                .filter(|kind| kind.eq_ignore_ascii_case("search"))
                .count();
            if searches == values.len() {
                return Part::Search;
            }
            if searches != 0 {
                return Part::Doubt;
            }
        }
    }
    if computed(attrs, "role") {
        return Part::Doubt;
    }
    let role = literal(attrs, "role");
    if role == Some("tablist") {
        return Part::Tablist;
    }
    // A heading that presses is still the heading, as the kernel's bar
    // takes it (`exact_kernel::bars`).
    if role == Some("heading") && lowers_to_text(tag) {
        return Part::Heading;
    }
    // A link navigates, given the benefit as a pressed thing; a disabled button is a dimmed item.
    let disabled = |a: &Attr| a.name == "disabled" && !matches!(a.value, Expr::Bool(false, _));
    let item = attrs.iter().any(disabled) || commands(attrs);
    let follows = has(attrs, "href") && literal(attrs, "href") != Some("");
    if has(attrs, "press")
        || (tag == "button" && item)
        || (matches!(tag, "button" | "link") && follows)
    {
        return Part::Pressable;
    }
    if role == Some("status") && tag != "header" {
        return Part::Status;
    }
    match tag {
        t if lowers_to_text(t) => Part::Text,
        "input" if computed(attrs, "type") => Part::Doubt,
        t if BOXES.contains(&t) => Part::Box,
        _ => Part::Other,
    }
}

fn top_layer(tag: &str, attrs: &[Attr]) -> Option<&'static str> {
    if tag == "dialog" {
        Some("a dialog")
    } else if has(attrs, "popover") {
        Some("a popover")
    } else {
        None
    }
}

/// Whether the subtree holds something the bar decides itself (a button
/// that presses nothing too) or the compiler cannot see through. For an
/// avatar, look through choices for bar parts in their arms.
fn holds_placed(node: Visit<'_>, walk_choices: bool) -> bool {
    node.regions()[0]
        .walk_regions_with((), |k, _| {
            if walk_choices && k.is_choice() {
                return [Some(()), Some(())];
            }
            [matches!(part(k), Part::Box).then_some(()), None]
        })
        .any(|(k, ())| match part(k) {
            Part::Doubt => !walk_choices,
            Part::Heading | Part::Search | Part::Tablist | Part::Pressable | Part::Status => true,
            Part::Hidden => false,
            _ => matches!(k.element(), Some(("button" | "link", _, _))),
        })
}

/// A box that shows nothing but boxes like it (a spacer, a box of spacers),
/// as the kernel's rule reads one: no item.
fn empty_box(node: Visit<'_>) -> bool {
    node.children().all(|k| match part(k) {
        Part::Hidden => true,
        Part::Box => empty_box(k),
        _ => false,
    })
}

fn holds_heading(node: Visit<'_>) -> bool {
    node.regions()[0]
        .walk_regions_with((), |k, _| {
            if k.is_choice() {
                return [Some(()), Some(())];
            }
            [
                (matches!(part(k), Part::Box | Part::Pressable | Part::Status)
                    || matches!(part(k), Part::Other)
                        && matches!(k.element(), Some(("button" | "link", _, _))))
                .then_some(()),
                None,
            ]
        })
        .any(|(k, ())| matches!(part(k), Part::Heading))
}

pub(super) fn filled(node: Visit<'_>) -> bool {
    let Some((_, _, attrs)) = node.element() else {
        return false;
    };
    has(attrs, "background-color") || has(attrs, "background")
}

pub(super) fn has_face_source(positional: &[Expr]) -> bool {
    match positional.first() {
        Some(Expr::Str(s, _)) => !s.is_empty(),
        Some(_) => true,
        None => false,
    }
}

/// A passive box of texts and symbol images, one of each at least: a
/// subtitle's line of glyphs (Signal's "🔕 Muted ⏱ 1w"). A readout in it is
/// an item of its own, and the line is what is left (`HeaderTitle.line`).
fn glyph_line(node: Visit<'_>) -> bool {
    let (mut symbols, mut text) = (false, false);
    for k in node.children() {
        match part(k) {
            Part::Text => text |= !blank(k),
            Part::Other if symbol(k) => symbols = true,
            Part::Hidden | Part::Status => {}
            _ => return false,
        }
    }
    symbols && text && !filled(node)
}

/// An image whose source is a symbol; a computed source may be one: the benefit.
pub(super) fn symbol(node: Visit<'_>) -> bool {
    let Some((tag, positional, _)) = node.element() else {
        return false;
    };
    tag == "image"
        && match positional.first() {
            Some(Expr::Str(s, _)) => s.starts_with("symbol:"),
            Some(_) => true,
            None => false,
        }
}

/// Whether `row` is the heading's row, whose unfilled symbol images the
/// iOS title draws beside its text (`HeaderTitle`,
/// NavigationTitleIOS.swift): a flex row holding the heading, each other
/// child shown there a bar item or such an image.
fn title_row(row: Visit<'_>) -> bool {
    let Some((tag, _, attrs)) = row.element() else {
        return false;
    };
    let flex = match literal(attrs, "display") {
        Some(display) => display == "flex",
        None => tag == "row",
    };
    if !flex || literal(attrs, "flex-direction").is_some_and(|d| d != "row") {
        return false;
    }
    let mut heading = false;
    for k in row.children() {
        match part(k) {
            Part::Heading => heading = true,
            Part::Hidden
            | Part::Doubt
            | Part::Pressable
            | Part::Status
            | Part::Search
            | Part::Tablist => {}
            Part::Other if symbol(k) && !filled(k) => {}
            _ => return false,
        }
    }
    heading
}

/// One of the bar's places (the heading passed, the subtitle, the search
/// field, the tablist) at a point of the walk, over every way the header's
/// `if`s and `match`es can go: free in all, taken in all, or taken in some.
/// What an element is because of a place (a second search field, a text
/// after the subtitle) is said only when it holds in all: it holds whenever
/// the element shows.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Place {
    #[default]
    Free,
    Maybe,
    Taken,
}

impl Place {
    /// After a choice: taken in every arm, free in every arm, or neither.
    pub(super) fn join(arms: impl IntoIterator<Item = Place>) -> Place {
        let arms: Vec<Place> = arms.into_iter().collect();
        if arms.iter().all(|p| *p == Place::Taken) {
            Place::Taken
        } else if arms.iter().all(|p| *p == Place::Free) {
            Place::Free
        } else {
            Place::Maybe
        }
    }
}

/// How a header is walked. `Whole` reads every arm, with the title's parts,
/// and looks through what its author keeps (`appearance="none"`) for
/// headings alone. A header that may show no heading is then walked again as
/// the kernel reads one with no title, where nothing is the title's and a
/// kept element counts as any other, but for a search field or a tablist,
/// which takes no place: `Untitled` when no arm shows a heading and `Whole`
/// passed over kept content, `WithoutHeading` when some arms show one,
/// passing over the arms that always do.
#[derive(Clone, Copy, Default, PartialEq)]
enum Reading {
    #[default]
    Whole,
    Untitled,
    WithoutHeading,
}

/// What the walk sees in the whole header or its rendering without a title.
#[derive(Default)]
struct Bar<'a> {
    reading: Reading,
    /// The fewest and most headings on the paths read.
    headings: (usize, usize),
    /// The last heading counted: the bar's title when it is the one.
    title: Option<Visit<'a>>,
    /// An `if`, `for`, `match`, use or slot, or a computed role: the
    /// headings counted may not be all. In `WithoutHeading`, which reads its
    /// arms exactly, a choice is no doubt, and an element a class or a
    /// computed row may tie to the heading is one.
    doubt: bool,
    /// The whole-header walk skipped content with `appearance="none"`.
    has_kept: bool,
    /// Arms that always show a heading, from the whole-header reading.
    titled_arms: BTreeSet<(Site, usize)>,
    /// Items whose contents may have been written for the title.
    unchecked_items: BTreeSet<Site>,
    /// The heading has been passed, in document order.
    passed: Place,
    /// The wrapper limiting the subtitle. `None` lets the walk read the whole header.
    group: Option<Site>,
    subtitle: Place,
    /// The subtitle when it is a line of glyphs, which segments displace
    /// into an item of its own.
    line: Option<Span>,
    avatar: bool,
    search: Place,
    tablist: Place,
    tap: Place,
    uncertain_title_press: bool,
    /// The kernel places an item, readout, search field or tablist.
    placed: bool,
    /// What iOS hides: what the heading's own box holds beyond what the
    /// title shows, a second search field or tablist, a button that presses
    /// nothing.
    unplaced: Vec<(Span, String)>,
    /// What the bar has no place for outside the heading's box (LLP 1141.004 D1).
    /// With no heading, it keeps the header in the page.
    hosted: Vec<(Span, String)>,
    /// The readouts (`role="status"`), bar items on iOS.
    readouts: Vec<(Span, String)>,
    /// The buttons and links the bar takes as items, and its readouts, for
    /// what the iOS bar draws of them (`refuse`).
    buttons: Vec<Visit<'a>>,
    statuses: Vec<(Visit<'a>, bool)>,
    /// Subtitle text whose action is lost when the bar draws it.
    interactive_subtitles: Vec<Span>,
}

/// A route's `header` that is not the bar, in `lower-header-no-bar`'s words (LLP 1115.000 D5.2).
pub(super) const NOT_THE_BAR: &str = "the header is drawn in the page as written, and the bar has no title: a pushed route's holds the system Back button alone, above the header, and a stack's first route has no bar.";

/// How `lower-header-no-bar` names a `text` of no words: a spacer to its
/// author, content to the bar, which lays out a `view` between its items.
const SPACER: &str = "this `text` with no words";

const OUTSIDE_TITLE: &str =
    "this text after the heading's box (the title reads its subtitle inside that box)";

/// Whether a text node and its runs contain only white space or no text:
/// no words for a title, a subtitle or a bar item's title.
pub(super) fn blank(node: Visit<'_>) -> bool {
    blank_text(node, |s| s.trim().is_empty())
}

/// Whether a text node and its runs contain no text at all. `BadgeFace`
/// draws nothing for such a text, and its box's fill for one of white space.
pub(super) fn empty(node: Visit<'_>) -> bool {
    blank_text(node, str::is_empty)
}

fn blank_text(node: Visit<'_>, is_blank: fn(&str) -> bool) -> bool {
    let Some((tag, positional, attrs)) = node.element() else {
        return false;
    };
    lowers_to_text(tag)
        && !has(attrs, "datetime")
        && match positional {
            [] => true,
            [Expr::Str(s, _)] => is_blank(s),
            _ => false,
        }
        && node.children().all(|child| blank_text(child, is_blank))
}

/// The other repairs `lower-header-no-bar` names: a site's header, and the route's own chrome.
pub(super) const OR_NO_BAR: &str = "; or, for a site's header, say `appearance=\"none\"` on it; or, if this screen draws its own chrome, say `navigationBar=\"none\"` on the route's element (the one with `navigationKey`, not its line under `routes`)";

/// `lower-header-unplaced`: a node in a route's first `header` that the
/// iOS navigation bar does not place (LLP 1075.003 §9.10, LLP 1116 D6). The
/// bar takes one heading as its title (with the symbol images beside it in
/// its row, `title_row`), the first text after it in the title's group as the
/// subtitle (a filled box before it as the avatar), one search field, one
/// tablist, the buttons that press, command a popover or a dialog or are disabled, and the
/// readouts (`role="status"`, LLP 1075.003 §9.15); the rest of the header is hidden
/// with it. With two headings the bar takes nothing and the header is shown
/// as written: `lower-header-no-bar`'s (LLP 1116.003 D2.2). With none, the
/// bar has no title and takes the header only when it places all of it
/// (`exact_kernel::bars`); a header whose heading only some arms show is
/// read that way too, as it shows without one (`Reading`).
/// An `if` or a `match` first among the route's children is read branch by branch: a
/// branch's first node is the route's first child while it is taken. Content after
/// the choice follows each branch's own content.
pub(super) fn route_header(
    children: Structure<'_>,
    styles: &[StyleDecl],
    back: Option<&str>,
    lowered: &TextStyles,
    out: &mut Vec<LowerError>,
) {
    for (header, content) in route_headers(children, styles) {
        check_header(header, &content, styles, back, lowered, out);
    }
}

/// Each `header` of `route` that the platform's bar replaces whole, for
/// certain: the bar is made of it with nothing in doubt, and nothing in it
/// may be kept in the page (`appearance="none"`), which keeps the header
/// there as well.
pub(super) fn projected_headers(route: Visit<'_>, styles: &[StyleDecl]) -> BTreeSet<Site> {
    route_headers(route.regions()[0], styles)
        .into_iter()
        .filter(|(header, _)| {
            let kept = |node| opted_out(node) || node_may_hide_or_keep(node, styles);
            let (bar, is_bar) = read_bar(*header, styles);
            is_bar && !bar.doubt && !header.regions()[0].walk().any(kept)
        })
        .map(|(header, _)| header.site())
        .collect()
}

/// A statically blank projected heading, or a route with no projected heading.
pub(super) fn blank_heading(route: Structure<'_>) -> bool {
    let Some(first) = route.roots().next() else {
        return true;
    };
    let Some((tag, _, attrs)) = first.element() else {
        return false;
    };
    if tag != "header" || nested_header::no_bar(attrs) {
        return true;
    }
    if computed(attrs, "display") || computed(attrs, "appearance") || has(attrs, "class") {
        return false;
    }
    let mut bar = Bar::default();
    walk(first, &[], &BTreeSet::new(), &mut bar);
    if bar.doubt {
        return false;
    }
    match bar.title.filter(|_| bar.headings == (1, 1)) {
        Some(heading) => heading.element().is_some_and(|(_, _, attrs)| {
            !has(attrs, "class") && blank_text(heading, exact_kernel::bars::blank_history_label)
        }),
        None => true,
    }
}

/// Each `header` that is a route's first child, wherever an `if` or a
/// `match` puts it, with what follows it. A header whose own rows or class
/// hide it or keep it in the page stays out of both passes.
fn route_headers<'a>(
    children: Structure<'a>,
    styles: &[StyleDecl],
) -> Vec<(Visit<'a>, Rc<[Visit<'a>]>)> {
    fn first<'a>(region: Structure<'a>, after: &[Visit<'a>]) -> (Option<Site>, Rc<[Visit<'a>]>) {
        let head = region.roots().next().map(Visit::site);
        let rest = region
            .roots()
            .skip(1)
            .chain(after.iter().copied())
            .collect::<Vec<_>>();
        (head, rest.into())
    }
    children
        .walk_regions_with(first(children, &[]), |node, (head, after)| {
            if Some(node.site()) != *head || !node.is_choice() {
                return [None, None];
            }
            node.regions().map(|region| Some(first(region, after)))
        })
        .filter(|(header, (head, _))| {
            Some(header.site()) == *head
                && matches!(header.element(), Some(("header", _, attrs)) if !nested_header::no_bar(attrs))
                && !class_may_hide_or_keep(*header, styles, false)
        })
        .map(|(header, (_, content))| (header, content))
        .collect()
}

/// `lower-header-item` (LLP 1141.004 D1) refuses an element in a route's
/// `header` that the iOS navigation bar has no place for, where that header
/// is the bar. The bar holds a button or link of one symbol, one text or
/// both, directly or in plain layout boxes. A symbol button may hold one
/// filled box as a badge beside the symbol, empty or holding a text. The
/// bar also holds a lone badge box, a readout of words, symbols, dots and
/// one spinner, one search field, one tablist and the title's own parts.
/// Uncertain parts get the benefit.
///
/// Runs `refusals` for apps that ship iOS, after lowering has read the app's
/// targets. Terminal entries skip this check because the terminal host has
/// no navigation bar regardless of the app's other targets.
pub(crate) fn refused(
    checked: &contract_types::Checked<'_>,
    profile: crate::Profile,
) -> Vec<LowerError> {
    if matches!(profile, crate::Profile::Terminal)
        || !crate::icons::shipped().iter().any(|t| t.name == "ios")
    {
        return Vec::new();
    }
    refusals(
        &contract_checking::Checking::new(checked).expanded(),
        &checked.file.styles,
    )
}

fn refusals(view: &contract_checking::View<'_>, styles: &[StyleDecl]) -> Vec<LowerError> {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    // Inside a navigation root, with the `id` its `navigationBack` names.
    let visits = view.walk_with(None, |node, root: &Option<Option<&str>>| {
        root.or_else(|| {
            let (_, _, attrs) = node.element()?;
            has(attrs, "navigationKey").then(|| literal(attrs, "navigationBack"))
        })
    });
    for (visit, root) in visits {
        let (Some((_, _, attrs)), Some(back)) = (visit.element(), root) else {
            continue;
        };
        let route = has(attrs, "navigationKey")
            && !has(attrs, "navigationBack")
            && literal(attrs, "navigationBar") != Some("none");
        if !route {
            continue;
        }
        for (header, _) in route_headers(visit.regions()[0], styles) {
            let span = header.span();
            if seen.insert((span.source_id, span.line, span.col)) {
                refuse(header, styles, back, &mut out);
            }
        }
    }
    out
}

/// Whether a style the node's `class` may apply hides it or keeps it in the
/// page. Rows written on the node win. A class the compiler cannot read as a
/// choice of styles counts, and with `undeclared`, so does a style this file
/// does not declare.
fn class_may_hide_or_keep(node: Visit<'_>, styles: &[StyleDecl], undeclared: bool) -> bool {
    let Some((_, _, attrs)) = node.element() else {
        return false;
    };
    let Some(class) = attrs.iter().find(|a| a.name == "class") else {
        return false;
    };
    let Ok(leaves) = leaves(&class.value) else {
        return true;
    };
    leaves.into_iter().any(|leaf| {
        let ClassLeaf::Style(name, _) = leaf else {
            return false;
        };
        match styles.iter().find(|style| style.name == name) {
            Some(style) => ["appearance", "display"]
                .iter()
                .any(|row| !has(attrs, row) && literal(&style.attrs, row) == Some("none")),
            None => undeclared,
        }
    })
}

/// Whether `node` is the control the root's `navigationBack` names.
fn is_back(node: Visit<'_>, back: Option<&str>) -> bool {
    back.is_some() && node.element().and_then(|(_, _, a)| literal(a, "id")) == back
}

/// The parts of `header`, where it is the bar (`read_bar`), that the bar has
/// no place for. On a pushed route UIKit's Back button stands for the
/// control the root's `navigationBack` names, whatever its face
/// (`exact_kernel::bars`), so that control's face is read on no route.
fn refuse(header: Visit<'_>, styles: &[StyleDecl], back: Option<&str>, out: &mut Vec<LowerError>) {
    let (bar, is_bar) = read_bar(header, styles);
    if !is_bar {
        return;
    }
    let mut found: Vec<(Span, String)> = bar.hosted.clone();
    found.extend(bar.interactive_subtitles.iter().map(|&span| {
        (
            span,
            "this text, which presses or follows a link, loses its action when drawn as the subtitle and".into(),
        )
    }));
    for button in &bar.buttons {
        if is_back(*button, back) {
            continue;
        }
        // A bar item is a `button` or a `link`, or a box that presses; a
        // field, a picture or a control that presses is none.
        let tag = button.element().map_or("", |e| e.0);
        if !matches!(tag, "button" | "link") && !BOXES.contains(&tag) {
            found.push((button.span(), format!("this `{tag}`, which presses,")));
        } else if let Some(why) = face(*button) {
            found.push((button.span(), format!("this button, whose face {why},")));
        }
    }
    for &(readout, may_hide_or_keep) in &bar.statuses {
        if let Some((span, why)) = readout_part(readout, may_hide_or_keep) {
            found.push((span, format!("{why} in a readout")));
        }
    }
    if let (Place::Taken, Some(span)) = (bar.tablist, bar.line) {
        found.push((
            span,
            "this line of glyphs, beside a tablist's segments,".into(),
        ));
    }
    found.sort_by_key(|(span, _)| (span.line, span.col));
    for (span, what) in found {
        let what = what
            .trim_end_matches(',')
            .trim_end_matches(", before the heading")
            .trim_end_matches(", after the subtitle");
        out.push(LowerError {
            id: "lower-header-item",
            message: format!("{what} has no place in the iOS navigation bar, which this route's `header` is. The bar holds a button or link of one symbol, one text, or a symbol and a text, directly or in plain layout boxes (its `color` and font written on the button), a symbol button's badge (one filled box beside the symbol, empty or holding one text), a badge (a button whose one child is a box that writes its fill, corners, size and layout and shows one text, symbol or picture), a readout (`role=\"status\"`) of words, symbols, dots and one `progress`, one search field and one tablist, besides the title's heading, subtitle and avatar. Make it one of those; or move it below the `header`, into the route's content; or, to draw the header yourself, say `navigationBar=\"none\"` on the route's element (LLP 1141.004 D1; docs/contract-for-agents.md, \"Tabs and stacks\")"),
            span,
        });
    }
}

impl Bar<'_> {
    /// No heading, and nothing but buttons, readouts, a search field and a
    /// tablist: the bar with no title.
    fn untitled(&self) -> bool {
        self.headings == (0, 0)
            && self.placed
            && self.unplaced.is_empty()
            && self.hosted.is_empty()
            && (self.reading != Reading::WithoutHeading || !self.doubt)
    }
}

/// `header` as the refusal and the warnings both judge it, and whether that
/// reading is the bar: the header as written, or, when its heading shows in
/// only some arms, the header as it shows without one.
fn read_bar<'a>(header: Visit<'a>, styles: &[StyleDecl]) -> (Bar<'a>, bool) {
    let mut bar = Bar {
        group: title_group(header, styles),
        ..Bar::default()
    };
    walk(header, styles, &BTreeSet::new(), &mut bar);
    if bar.headings.0 == 0 && !bar.uncertain_title_press {
        let optional_heading = bar.headings.1 > 0;
        if optional_heading || bar.has_kept {
            let mut untitled = Bar {
                reading: if optional_heading {
                    Reading::WithoutHeading
                } else {
                    Reading::Untitled
                },
                ..Bar::default()
            };
            walk(header, styles, &bar.titled_arms, &mut untitled);
            let is_bar = untitled.untitled();
            if is_bar || !optional_heading {
                if optional_heading {
                    untitled.titled_arms = bar.titled_arms;
                }
                return (untitled, is_bar);
            }
        }
    }
    let is_bar = !bar.uncertain_title_press && (bar.headings == (1, 1) || bar.untitled());
    bar.titled_arms.clear();
    (bar, is_bar)
}

fn check_header(
    header: Visit<'_>,
    content: &[Visit<'_>],
    styles: &[StyleDecl],
    back: Option<&str>,
    lowered: &TextStyles,
    out: &mut Vec<LowerError>,
) {
    let (mut bar, is_bar) = read_bar(header, styles);
    if !is_bar {
        if !bar.doubt || bar.headings.0 >= 2 {
            out.push(LowerError {
                id: "lower-header-no-bar",
                message: if let ((0, 0), true, Some((_, what))) =
                    (bar.headings, bar.placed, bar.unplaced.first().or(bar.hosted.first()))
                {
                    let what = what.trim_end_matches(',').trim_end_matches(", before the heading");
                    let spacer = if what == SPACER { " Write a spacer as `view flex=1`, which the bar lays out, not as a `text`." } else { "" };
                    format!("this route's `header` holds no heading, and {what} in it is not a bar item, so on iOS it is not the navigation bar: {NOT_THE_BAR}{spacer} Give it one `text role=\"heading\"` (`aria-level=1` for a large title) — its buttons become the bar's items; or, for a bar with no title, move what is not a button below the `header`: a header of buttons alone is the bar{OR_NO_BAR} (docs/recipes/navigation-stack.md)")
                } else if bar.headings == (0, 0) {
                    format!("this route's `header` holds no heading, so on iOS it is not the navigation bar: {NOT_THE_BAR} Give it one `text role=\"heading\"` (`aria-level=1` for a large title) — its buttons become the bar's items{OR_NO_BAR} (docs/recipes/navigation-stack.md)")
                } else {
                    let (min, max) = bar.headings;
                    let at_least = if min == max { "" } else { "at least " };
                    format!("this route's `header` holds {at_least}{min} headings, so on iOS it is not the navigation bar: {NOT_THE_BAR} Keep one `text role=\"heading\"` and make the others plain `text` (the first text after the heading is the bar's subtitle), or move them below the `header`{OR_NO_BAR} (docs/recipes/navigation-stack.md)")
                },
                span: header.span(),
            });
        }
        return;
    }
    if let ((1, 1), Some(title)) = (bar.headings, bar.title) {
        title::title_twice(title, content, out);
    }
    // Beside a tablist's segments the title has no room for a line of
    // glyphs: it is an item of its own (`HeaderShape.presented`).
    if let (Place::Taken, Some(span)) = (bar.tablist, bar.line) {
        let what = "this line of glyphs (segments take the title)".to_string();
        bar.hosted.push((span, what));
    }
    left_out(&bar, header, back, lowered, out);
    for (span, what) in bar.unplaced {
        out.push(LowerError {
            id: "lower-header-unplaced",
            message: format!(
                "{what} in this route's `header` is not shown on iOS. Of the box around the heading, the navigation bar shows the title (the heading, the symbol images beside it in its own row, the first text after it, an avatar before it) and the box's buttons and readouts. The bar has one place for a search field and one for a tablist. A button that presses nothing is no item. Move it below the `header` into the route's content, make it a button that presses, or give a status `role=\"status\"`. To draw the bar yourself, say `navigationBar=\"none\"` on the route's element (docs/recipes/chat-header.md; docs/contract-for-agents.md, \"Tabs and stacks\")"
            ),
            span,
        });
    }
}

/// The children of `parent`, a header or a box in it, into `bar`. A box that
/// holds the heading is the title's: nothing in it is an item of its own.
fn walk<'a>(
    parent: Visit<'a>,
    styles: &[StyleDecl],
    omit: &BTreeSet<(Site, usize)>,
    bar: &mut Bar<'a>,
) {
    let start = WalkContext {
        styles,
        glyphs: bar.reading == Reading::Whole && title_row(parent),
        in_group: bar.group.is_none(),
        ..WalkContext::default()
    };
    walk_region(parent.regions()[0], start, omit, bar);
}

/// Whether its author keeps `node` in the page (`appearance="none"`), with
/// what it holds.
fn opted_out(node: Visit<'_>) -> bool {
    node.element()
        .is_some_and(|(_, _, a)| literal(a, "appearance") == Some("none"))
}

fn node_may_hide_or_keep(node: Visit<'_>, styles: &[StyleDecl]) -> bool {
    class_may_hide_or_keep(node, styles, false)
        || node
            .element()
            .is_some_and(|(_, _, attrs)| computed(attrs, "appearance"))
}

#[derive(Clone, Copy, Default)]
struct WalkContext<'a> {
    styles: &'a [StyleDecl],
    glyphs: bool,
    title: bool,
    kept: bool,
    /// A class or computed appearance on the node or an ancestor may hide it or keep it in the page.
    may_hide_or_keep: bool,
    /// The subtitle can be taken from this part of the header.
    in_group: bool,
}

/// An `if` or a `match` is read at its place, arm by arm,
/// each alone from where the walk stands, as what it shows when taken.
fn walk_region<'a>(
    region: Structure<'a>,
    start: WalkContext<'_>,
    omit: &BTreeSet<(Site, usize)>,
    bar: &mut Bar<'a>,
) {
    for _ in region.walk_regions_with(start, |node, &context| {
        if node.is_choice() {
            bar.doubt |= bar.reading != Reading::WithoutHeading;
            bar.arms(node, context, omit);
            return [None, None];
        }
        let may_hide_or_keep =
            context.may_hide_or_keep || node_may_hide_or_keep(node, context.styles);
        let context = WalkContext {
            kept: context.kept || opted_out(node),
            may_hide_or_keep,
            in_group: context.in_group || may_hide_or_keep || bar.group == Some(node.site()),
            ..context
        };
        let descend = bar.visit(node, context);
        let titled = bar.reading == Reading::Whole;
        [
            descend.then(|| WalkContext {
                glyphs: titled && title_row(node),
                title: titled && (context.title || holds_heading(node)),
                ..context
            }),
            None,
        ]
    }) {}
}

impl<'a> Bar<'a> {
    /// A choice's arms, each read alone from the places as they stand
    /// before it: what each hides or hosts is named, and nothing in one
    /// counts against another.
    fn arms(&mut self, choice: Visit<'a>, state: WalkContext<'_>, omit: &BTreeSet<(Site, usize)>) {
        let mut ends = Vec::with_capacity(2);
        for (index, arm) in choice.regions().into_iter().enumerate() {
            let key = (choice.site(), index);
            if self.reading == Reading::WithoutHeading && omit.contains(&key) {
                continue;
            }
            let mut one = Bar {
                reading: self.reading,
                passed: self.passed,
                group: self.group,
                subtitle: self.subtitle,
                search: self.search,
                tablist: self.tablist,
                tap: self.tap,
                ..Bar::default()
            };
            walk_region(arm, state, omit, &mut one);
            if self.reading == Reading::Whole && one.headings.0 > 0 {
                self.titled_arms.insert(key);
            }
            self.hosted.append(&mut one.hosted);
            self.readouts.append(&mut one.readouts);
            self.buttons.append(&mut one.buttons);
            self.statuses.append(&mut one.statuses);
            self.interactive_subtitles
                .append(&mut one.interactive_subtitles);
            self.unplaced.append(&mut one.unplaced);
            self.titled_arms.append(&mut one.titled_arms);
            self.unchecked_items.append(&mut one.unchecked_items);
            self.doubt |= one.doubt;
            self.placed |= one.placed;
            self.has_kept |= one.has_kept;
            self.uncertain_title_press |= one.uncertain_title_press;
            ends.push(one);
        }
        self.headings.0 += ends.iter().map(|arm| arm.headings.0).min().unwrap_or(0);
        self.headings.1 += ends.iter().map(|arm| arm.headings.1).max().unwrap_or(0);
        self.passed = Place::join(ends.iter().map(|arm| arm.passed));
        self.subtitle = Place::join(ends.iter().map(|arm| arm.subtitle));
        self.search = Place::join(ends.iter().map(|arm| arm.search));
        self.tablist = Place::join(ends.iter().map(|arm| arm.tablist));
        self.tap = Place::join(ends.iter().map(|arm| arm.tap));
    }
}

impl<'a> Bar<'a> {
    /// `title`: `node` is inside the heading's own box; `kept`: its author
    /// keeps it in the page (`appearance="none"`, on it or around it).
    fn visit(&mut self, node: Visit<'a>, context: WalkContext<'_>) -> bool {
        let WalkContext {
            glyphs,
            title,
            kept,
            in_group,
            may_hide_or_keep,
            ..
        } = context;
        let bar = self;
        let span = node.span();
        // The compiler warns about extra content in the heading's box.
        // In an app that ships iOS, it refuses that content outside the box.
        let mut hide = |what: String| match title {
            true => bar.unplaced.push((span, what)),
            false => bar.hosted.push((span, what)),
        };
        let part = part(node);
        // A class or a computed `appearance` that may hide or keep one makes its place uncertain.
        let takes = [Place::Taken, Place::Maybe][usize::from(may_hide_or_keep)];
        // Kept, it takes no place and counts toward a bar with no title (`HeaderShape::kept`).
        if kept && matches!(part, Part::Search | Part::Tablist) {
            bar.has_kept = true;
            bar.placed = true;
            return false;
        }
        if kept
            && bar.reading == Reading::Whole
            && !matches!(part, Part::Heading | Part::Doubt | Part::Hidden)
        {
            bar.has_kept = true;
            return holds_heading(node);
        }
        if bar.reading == Reading::WithoutHeading && !matches!(part, Part::Hidden) {
            // The walk reads what an element writes, not its class's rows,
            // and a class, a `visibility` or a computed row may hide it, keep
            // it or make it no item where the heading is absent: the benefit.
            let uncertain = |node: Visit<'_>| {
                node.element().is_some_and(|(_, _, attrs)| {
                    has(attrs, "class")
                        || has(attrs, "visibility")
                        || computed(attrs, "appearance")
                        || computed_item(attrs)
                })
            };
            let item = matches!(part, Part::Pressable | Part::Status);
            if uncertain(node) || item && node.regions()[0].walk().any(uncertain) {
                bar.doubt = true;
                return false;
            }
            if item && holds_heading(node) {
                // With its heading gone, the kernel takes the title's group
                // as an item or readout. Its contents were written for the title.
                bar.placed = true;
                bar.unchecked_items.insert(node.site());
                return false;
            }
        }
        match part {
            Part::Doubt => bar.doubt = true,
            Part::Hidden => {}
            Part::Heading => {
                bar.headings.0 += 1;
                bar.headings.1 += 1;
                bar.title = Some(node);
                bar.passed = Place::Taken;
            }
            Part::Search if bar.search == Place::Taken && !may_hide_or_keep => bar
                .unplaced
                .push((span, "a second `input type=\"search\"`".into())),
            Part::Tablist if bar.tablist == Place::Taken && !may_hide_or_keep => bar
                .unplaced
                .push((span, "a second `role=\"tablist\"`".into())),
            Part::Search => {
                // A second field or tablist can keep an untitled header in the page.
                bar.doubt |= bar.reading == Reading::WithoutHeading && bar.search == Place::Maybe;
                if bar.search != Place::Taken {
                    bar.search = takes;
                }
                bar.placed = true;
            }
            Part::Tablist => {
                bar.doubt |= bar.reading == Reading::WithoutHeading && bar.tablist == Place::Maybe;
                if bar.tablist != Place::Taken {
                    bar.tablist = takes;
                }
                bar.placed = true;
            }
            // A pressable box around the heading is the title, tapped.
            Part::Pressable
                if bar.reading == Reading::Whole
                    && bar.tap != Place::Taken
                    && has_press(node)
                    && holds_heading(node) =>
            {
                if bar.tap == Place::Maybe {
                    bar.uncertain_title_press = true;
                    return false;
                }
                bar.tap = Place::Taken;
                return true;
            }
            // One that neither presses nor commands around the heading (a link,
            // a disabled button) is walked for it, as the kernel walks it.
            Part::Pressable if bar.reading == Reading::Whole && walks_for_heading(node) => {
                return true
            }
            Part::Pressable => {
                bar.placed = true;
                if !kept && !may_hide_or_keep {
                    bar.buttons.push(node);
                }
            }
            // A status around the heading is no readout: walked for it.
            Part::Status if bar.reading == Reading::Whole && holds_heading(node) => return true,
            Part::Status => {
                bar.placed = true;
                if !kept {
                    let what = "this readout (`role=\"status\"`)".to_string();
                    bar.readouts.push((span, what));
                    bar.statuses.push((node, may_hide_or_keep));
                }
            }
            // A text of no words is a spacer before the heading. After it the
            // title takes the first text with words (`HeaderTitle`,
            // `Kernel::header_subtitle`), so it takes no place, unless it is
            // filled: that one paints a box, read as any text.
            Part::Text if blank(node) && (bar.passed == Place::Free || !filled(node)) => {
                if bar.passed == Place::Free {
                    hide(SPACER.into());
                }
            }
            // The first text after the heading in the title's group is the subtitle; one whose
            // place depends on how a choice goes is given the benefit.
            Part::Text => match (bar.passed, bar.subtitle) {
                (Place::Taken, _) if !in_group && !blank(node) => {
                    if !hidden_visibility(node) && has_spoken_text(node) {
                        hide(OUTSIDE_TITLE.into());
                    }
                }
                (Place::Taken, Place::Taken) => hide("this text, after the subtitle,".into()),
                (Place::Free, _) => hide("this text, before the heading,".into()),
                (Place::Taken, _) => {
                    bar.check_subtitle_text(node, may_hide_or_keep);
                    bar.subtitle = Place::Taken;
                }
                (Place::Maybe, _) => bar.subtitle = Place::join([bar.subtitle, Place::Taken]),
            },
            Part::Box
                if in_group
                    && bar.passed == Place::Taken
                    && bar.subtitle != Place::Taken
                    && glyph_line(node) =>
            {
                if bar.subtitle == Place::Free && !title {
                    bar.line = Some(span);
                }
                bar.subtitle = Place::Taken;
                // A readout in the line is an item of its own.
                for k in node.children() {
                    match self::part(k) {
                        Part::Status => {
                            bar.readouts
                                .push((k.span(), "this readout (`role=\"status\"`)".into()));
                            bar.statuses.push((
                                k,
                                opted_out(k)
                                    || may_hide_or_keep
                                    || node_may_hide_or_keep(k, context.styles),
                            ));
                        }
                        Part::Text if !blank(k) && !opted_out(k) => bar.check_subtitle_text(
                            k,
                            may_hide_or_keep || node_may_hide_or_keep(k, context.styles),
                        ),
                        _ => {}
                    }
                }
            }
            Part::Box => {
                if title
                    && in_group
                    && bar.passed != Place::Taken
                    && !bar.avatar
                    && filled(node)
                    && !holds_placed(node, true)
                {
                    let (face, unplaced) = badge_face(node, false);
                    if face != Place::Free {
                        bar.avatar = true;
                        bar.unplaced.extend(unplaced);
                        return false;
                    }
                }
                if kept || holds_placed(node, false) {
                    return true;
                }
                if empty_box(node) {
                    return false;
                }
                // `HeaderTitle` reads an unfilled box after the heading for the subtitle.
                if bar.passed == Place::Taken && bar.subtitle != Place::Taken && !filled(node) {
                    return true;
                }
                hide("this box".into());
            }
            // The kernel walks any plain view (`fact::BOX`) in the untitled bar.
            Part::Other
                if kept
                    && bar.reading != Reading::Whole
                    && node
                        .element()
                        .and_then(|(tag, _, _)| tags::tag(tag))
                        .is_some_and(|tag| tag.node_type == NodeType::View) =>
            {
                return true;
            }
            // Drawn in the title, before or after its text.
            Part::Other if glyphs && symbol(node) && !filled(node) => {}
            // An idle button or link around the heading is walked for it.
            Part::Other
                if bar.reading == Reading::Whole
                    && matches!(node.element(), Some(("button" | "link", _, _)))
                    && holds_heading(node) =>
            {
                return true;
            }
            Part::Other => match node.element() {
                Some(("button", _, _)) => bar
                    .unplaced
                    .push((span, "a `button` that presses nothing".into())),
                Some(("link", _, _)) => bar
                    .unplaced
                    .push((span, "a `link` with no `href` that presses nothing".into())),
                Some((tag, _, _)) => hide(format!("this `{tag}`")),
                _ => hide("this node".into()),
            },
        }
        false
    }

    fn check_subtitle_text(&mut self, node: Visit<'_>, may_hide_or_keep: bool) {
        if !may_hide_or_keep && interactive_text(node) {
            self.interactive_subtitles.push(node.span());
        }
    }
}

fn walks_for_heading(node: Visit<'_>) -> bool {
    !has_press(node) && !commands_named(node) && holds_heading(node)
}

fn computed_item(attrs: &[Attr]) -> bool {
    [
        "href",
        "command",
        "commandfor",
        "popovertarget",
        "popovertargetaction",
    ]
    .iter()
    .any(|name| computed(attrs, name))
        || attrs
            .iter()
            .rev()
            .find(|attr| attr.name == "disabled")
            .is_some_and(|attr| !matches!(attr.value, Expr::Bool(..)))
}

/// Whether the node makes a bar item by its command (`commands`).
fn commands_named(node: Visit<'_>) -> bool {
    node.element().is_some_and(|(_, _, attrs)| commands(attrs))
}

/// Whether these attributes make a bar item, as the kernel reads an
/// invocation (`fact::COMMANDS`): a command that opens a popover or a dialog,
/// or closes a dialog (a dialog's Cancel is `command="close"` alone), with a
/// `commandfor` governing a `popovertarget` beside it, and a popover action
/// `hide` an item in no case. A computed command is given the benefit.
fn commands(attrs: &[Attr]) -> bool {
    // An empty `commandfor` names nothing, and the `popovertarget` decides.
    if has(attrs, "commandfor") && literal(attrs, "commandfor") != Some("") {
        return computed(attrs, "command")
            || literal(attrs, "command").is_some_and(|c| {
                ["show-modal", "close", "show-popover", "toggle-popover"]
                    .iter()
                    .any(|w| c.eq_ignore_ascii_case(w))
            });
    }
    // An empty `popovertarget` names nothing either.
    has(attrs, "popovertarget")
        && literal(attrs, "popovertarget") != Some("")
        && !literal(attrs, "popovertargetaction").is_some_and(|a| a.eq_ignore_ascii_case("hide"))
}

fn has_press(node: Visit<'_>) -> bool {
    node.element()
        .is_some_and(|(_, _, attrs)| has(attrs, "press"))
}

/// Whether the Mac's toolbar draws a readout (`MacBarFace`): a text, a
/// symbol, or a box of words, symbols and dots; anything else (a spinner, a
/// picture, a control) it has no face for. A part the compiler cannot see is
/// given the benefit.
fn mac_draws(readout: Visit<'_>) -> bool {
    match readout.element() {
        Some((tag, _, _)) if lowers_to_text(tag) => true,
        Some(("image", _, _)) => symbol(readout),
        Some((tag, _, _)) if BOXES.contains(&tag) => readout.children().all(|k| match part(k) {
            Part::Text | Part::Hidden | Part::Doubt => true,
            Part::Box => mac_draws(k),
            Part::Other => symbol(k),
            _ => false,
        }),
        Some(_) => false,
        None => true,
    }
}

/// `HeaderMac.showable` accepts every native button (lowering admits only a
/// symbol as its image), and of a custom button a badge, a painted face or a
/// toolbar item of text and at most one image. A `button` lowering did not
/// reach is given the benefit. One it lowered more than one way (a slot's
/// fill placed twice) is read as a custom button.
fn mac_button(button: Visit<'_>, lowered: &TextStyles) -> bool {
    if let (Some(("button", _, _)), Some(instance)) = (button.element(), button.instance()) {
        let site = lowered.get(&(button.span(), instance, "button".into()));
        if !matches!(site, Some(style) if style.as_ref().and_then(|s| s.native) != Some(true)) {
            return true;
        }
    }
    // `HeaderMac`'s `textOnly` reads the node kind that the tag lowers to.
    fn text_only(node: Visit<'_>) -> bool {
        matches!(part(node), Part::Doubt)
            || node
                .element()
                .is_some_and(|(tag, _, _)| lowers_to_text(tag))
                && node.children().all(text_only)
    }

    let mut images = 0;
    let ordinary = button.children().all(|child| {
        if matches!(child.element(), Some(("image", _, _))) && child.children().next().is_none() {
            images += 1;
            true
        } else {
            text_only(child)
        }
    });
    if ordinary && images <= 1 {
        return true;
    }
    let mut shown = button
        .children()
        .filter(|k| !matches!(part(*k), Part::Hidden));
    (shown
        .next()
        .is_some_and(|child| badge_face(child, true).0 != Place::Free)
        && shown.next().is_none())
        || mac_painted(button, false) == Some(true)
}

/// `MacBarFace` needs a sized dot or text with an authored font and a
/// nonempty `drawnContent`.
fn mac_painted(node: Visit<'_>, inherited_font: bool) -> Option<bool> {
    fn writes_font(attrs: &[Attr]) -> bool {
        ["font", "font-family", "font-size", "font-weight", "class"]
            .iter()
            .any(|name| has(attrs, name))
    }
    let font = inherited_font || node.element().is_some_and(|(_, _, a)| writes_font(a));
    node.children().try_fold(false, |painted, child| {
        let qualifies = match part(child) {
            Part::Hidden => false,
            Part::Doubt => true,
            Part::Text => child.element().is_some_and(|(_, _, attrs)| {
                (font || writes_font(attrs)) && has_spoken_text(child)
            }),
            Part::Box if mac_dot(child) => true,
            Part::Box => mac_painted(child, font)?,
            Part::Other if symbol(child) => false,
            _ => return None,
        };
        Some(painted || qualifies)
    })
}

/// A paragraph's `drawnContent` joins the `readingText` of its shown runs.
fn has_spoken_text(node: Visit<'_>) -> bool {
    let Some((tag, positional, attrs)) = node.element() else {
        return true;
    };
    if literal(attrs, "display") == Some("none") {
        return false;
    }
    match tag {
        "image" => attrs
            .iter()
            .rev()
            .find(|attr| matches!(attr.name.as_str(), "aria-label" | "alt"))
            .is_some_and(|attr| !matches!(&attr.value, Expr::Str(s, _) if s.is_empty())),
        tag if lowers_to_text(tag) => {
            has_face_source(positional)
                || has(attrs, "datetime")
                || node.children().any(|run| {
                    !run.element().is_some_and(|(_, _, attrs)| {
                        matches!(literal(attrs, "visibility"), Some("hidden" | "collapse"))
                    }) && has_spoken_text(run)
                })
        }
        _ => true,
    }
}

fn mac_dot(node: Visit<'_>) -> bool {
    let Some((_, _, attrs)) = node.element() else {
        return false;
    };
    let positive = |name| {
        attrs
            .iter()
            .rev()
            .find(|a| a.name == name)
            .is_some_and(|a| match &a.value {
                Expr::Number(n, _) => *n > 0.,
                // The kernel resolves relative lengths with the layout's font and viewport.
                Expr::Str(s, _) => s
                    .strip_suffix("px")
                    .unwrap_or(s)
                    .parse::<f64>()
                    .map_or(true, |n| n > 0.),
                _ => true,
            })
    };
    (has(attrs, "class") || filled(node) && positive("width") && positive("height"))
        && node
            .children()
            .all(|child| matches!(part(child), Part::Hidden))
}

/// Whether the Mac's toolbar may show a tablist as its segments
/// (`HeaderMac.titleTabs`): two or more tabs, each a `button role="tab"` that
/// presses and shows a title alone. Tabs or titles the compiler cannot see
/// (an `if`, a `for`, a use, a computed text) are given the benefit.
fn mac_tabs(list: Visit<'_>) -> bool {
    let mut tabs = 0;
    for k in list.children() {
        match part(k) {
            Part::Hidden => continue,
            Part::Doubt => return true,
            _ => {}
        }
        let Some(("button", _, attrs)) = k.element() else {
            return false;
        };
        if literal(attrs, "role") != Some("tab") || !has(attrs, "press") || !mac_title(k) {
            return false;
        }
        tabs += 1;
    }
    tabs >= 2
}

/// Whether a tab shows a title alone: texts and nothing else, one of them
/// words (an `aria-label` is no title).
fn mac_title(tab: Visit<'_>) -> bool {
    let mut words = false;
    for t in tab.children() {
        match (part(t), t.element()) {
            (Part::Hidden, _) => {}
            (Part::Doubt, _) => words = true,
            (_, Some((tag, positional, _))) if lowers_to_text(tag) => {
                words |= !matches!(positional.first(), Some(Expr::Str(s, _)) if s.is_empty());
            }
            _ => return false,
        }
    }
    words
}

/// The first part of `header` the Mac's toolbar has no place for, and why, as
/// `HeaderMac.read` decides (LLP 1115.002 D2): it walks boxes, takes the
/// heading, the first text after it as the window's subtitle, the buttons
/// whose face an item shows, the readouts it draws, one search field of its
/// own and one tablist of titles; anything else keeps the whole header in
/// the page. Give the named Back control the benefit on any route.
/// Each arm of a choice is read alone from the places as they
/// stand before it, and what a part is because of a place (a second search
/// field, a text after the subtitle) is said only when it holds however the
/// choices go (`Place`).
fn mac_refusal(
    bar: &Bar<'_>,
    header: Visit<'_>,
    back: Option<&str>,
    lowered: &TextStyles,
) -> Option<(Span, &'static str)> {
    // The heading passed, the subtitle, the search field, the tablist.
    const PASSED: usize = 0;
    const SUBTITLE: usize = 1;
    const SEARCH: usize = 2;
    const TABLIST: usize = 3;
    fn walk<'a>(
        bar: &Bar<'_>,
        nodes: impl Iterator<Item = Visit<'a>>,
        back: Option<&str>,
        lowered: &TextStyles,
        at: &mut [Place; 4],
        kept: bool,
    ) -> Option<(Span, &'static str)> {
        for k in nodes {
            if bar.unchecked_items.contains(&k.site()) {
                continue;
            }
            let what = match part(k) {
                _ if k.is_choice() => {
                    let mut ends = Vec::new();
                    for (index, arm) in k.regions().into_iter().enumerate() {
                        if bar.titled_arms.contains(&(k.site(), index)) {
                            continue;
                        }
                        let mut one = *at;
                        if let Some(found) = walk(bar, arm.roots(), back, lowered, &mut one, kept) {
                            return Some(found);
                        }
                        ends.push(one);
                    }
                    for (i, place) in at.iter_mut().enumerate() {
                        *place = Place::join(ends.iter().map(|e| e[i]));
                    }
                    continue;
                }
                Part::Hidden => {
                    let layer = k.element()
                        .filter(|(_, _, attrs)| literal(attrs, "display") != Some("none"))
                        .and_then(|(tag, _, attrs)| top_layer(tag, attrs));
                    if let Some(what) = layer {
                        return Some((k.span(), what));
                    }
                    continue;
                }
                Part::Doubt => continue,
                Part::Search if opted_out(k) => "a search field the app draws (`appearance=\"none\"`)",
                Part::Search if kept => "a search field in a box that writes `appearance=\"none\"`",
                Part::Search if at[SEARCH] == Place::Taken => "a second search field",
                Part::Tablist if opted_out(k) => "a tablist that writes `appearance=\"none\"`",
                Part::Tablist if kept => "a tablist in a box that writes `appearance=\"none\"`",
                Part::Tablist if at[TABLIST] == Place::Taken => "a second tablist",
                Part::Tablist if !mac_tabs(k) => {
                    "a tablist that is not two or more tabs each showing a title alone"
                }
                Part::Search => {
                    at[SEARCH] = Place::Taken;
                    continue;
                }
                Part::Tablist => {
                    at[TABLIST] = Place::Taken;
                    continue;
                }
                Part::Heading => {
                    at[PASSED] = Place::Taken;
                    continue;
                }
                Part::Text => match (at[PASSED], at[SUBTITLE]) {
                    (Place::Taken, Place::Taken) | (Place::Free, _) => {
                        "a text that is neither its heading nor the one after it"
                    }
                    (Place::Taken, _) => {
                        at[SUBTITLE] = Place::Taken;
                        continue;
                    }
                    (Place::Maybe, subtitle) => {
                        at[SUBTITLE] = Place::join([subtitle, Place::Taken]);
                        continue;
                    }
                },
                Part::Status if mac_draws(k) => continue,
                Part::Status => "a readout holding more than words, symbols and dots",
                Part::Pressable if has_press(k) && holds_heading(k) => "a pressable title",
                Part::Pressable if is_back(k, back) => continue,
                Part::Pressable if opted_out(k) => "a button that writes `appearance=\"none\"`",
                Part::Pressable if mac_button(k, lowered) => continue,
                Part::Pressable => "a button without a supported toolbar face",
                Part::Box => match walk(bar, k.children(), back, lowered, at, kept || opted_out(k)) {
                    Some(found) => return Some(found),
                    None => continue,
                },
                Part::Other => "an element other than its heading, its subtitle, buttons, readouts, a search field and a tablist",
            };
            return Some((k.span(), what));
        }
        None
    }
    let mut at = [Place::Free; 4];
    walk(bar, header.children(), back, lowered, &mut at, false)
}

/// `header-item-left-out` (LLP 1141.004 D5), information, for the targets
/// the app ships. Names the elements and readouts that Android's top app bar
/// and tvOS's bar leave out. Header buttons are actions there too, so this
/// warning leaves them out.
/// Names the first part the Mac's toolbar has no place for, which sends the
/// whole header to the page.
fn left_out(
    bar: &Bar<'_>,
    header: Visit<'_>,
    back: Option<&str>,
    lowered: &TextStyles,
    out: &mut Vec<LowerError>,
) {
    let targets = crate::icons::shipped();
    let drops: Vec<String> = (targets.iter())
        .filter(|t| matches!(t.name.as_str(), "android" | "tvos"))
        .map(|t| t.described())
        .collect();
    let mut found: Vec<(Span, String)> = Vec::new();
    // In an app that ships iOS an element the bar has no object for is
    // refused (`lower-header-item`); a readout is the bar's.
    let ios = targets.iter().any(|t| t.name == "ios");
    let hosted = bar.hosted.iter().filter(|_| !ios);
    if !drops.is_empty() {
        let targets = drops.join(" and ");
        for (span, what) in hosted {
            let what = what
                .trim_end_matches(',')
                .trim_end_matches(", before the heading")
                .trim_end_matches(", after the subtitle");
            found.push((*span, format!("{what} in this route's `header` has no place in the bar on {targets}, and it is left out")));
        }
        for (span, what) in &bar.readouts {
            found.push((*span, format!("{what} in this route's `header` is a bar item on iOS, drawn as written; but on {targets} the bar has no place for it, and it is left out")));
        }
    }
    if let Some(mac) = targets.iter().find(|t| t.name == "macos") {
        if let Some((span, what)) = mac_refusal(bar, header, back, lowered) {
            found.push((span, format!("on {}, this route's `header` holds {what}, which the window's toolbar has no place for, so the whole header is drawn in the page as written", mac.described())));
        }
    }
    found.sort_by_key(|(span, _)| (span.line, span.col));
    for (span, says) in found {
        out.push(LowerError {
            id: "header-item-left-out",
            message: format!("{says}. The web and desktop Linux draw the header as written. To show it on every target, move it below the `header`, into the route's content (LLP 1141.004 D5; docs/contract-for-agents.md, \"Tabs and stacks\")"),
            span,
        });
    }
}
