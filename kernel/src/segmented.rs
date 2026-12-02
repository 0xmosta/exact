//! A content `tablist` or `radiogroup` as the platform's segmented control on the
//! painted hosts, as iOS shows a `UISegmentedControl` for the same group
//! (LLP 1116.004 D5; docs/contract-for-agents.md, `role="radiogroup"`).
//! Under the Material look (Android) it is Material 3's segmented buttons
//! (LLP 1115.001 D11); under the neutral look (the Linux desktop, Windows)
//! the web's neutral segmented control, `host/web/neutral.css`'s track with
//! the checked radio raised on it (LLP 1115.000 D17).
//!
//! Which group is one is iOS's rule (`NodeArena::apple_group`, which the iOS
//! host draws): horizontal, no written `appearance: none`, each live child a
//! native button with the group's member role (`tab` or `radio`). Material asks for two or
//! more, each one text or one symbol. Navigation-root tabs keep their bar.
//! The neutral look follows the web's sheet: `bordered` or `gray` members,
//! and tablists with `aria-controls` keep their tab-bar treatment.
//!
//! Layout is here, paint in the host. Everything this sets is a default
//! beneath what the author wrote: a group whose author wrote its layout (a
//! `display`, a flex or grid row) keeps it, and each other row this writes
//! stays the author's where they wrote it. What it reads (the group, its
//! parent, its children and what they hold) restyles the group and its
//! radios when it changes ([`prop_changed`], [`style_changed`],
//! [`children_changed`]); a segment's place is read when it is asked for.
mod apple;

pub(crate) use apple::AppleGroup;
pub use apple::AppleKind;

use crate::arena::NodeArena;
use crate::generated::{AlignItems, AlignSelf, Display, FlexDirection};
use crate::style::metrics::{self, Column};
use crate::{ControlKind, PropId, StyleId};
use taffy::style::LengthPercentage as Lp;

/// Where a segment sits in its group, in reading order: which of its ends
/// are the group's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentPlace {
    /// The first of several: its start is the group's.
    First,
    /// Between two others.
    Middle,
    /// The last of several: its end is the group's.
    Last,
    /// The only one.
    Only,
}

/// What the kernel last asked its measurer about a group an Apple host
/// draws as its own segmented control, under which measuring revision, and
/// the answer (`Kernel::measure_segments`).
#[derive(Clone, Debug)]
pub(crate) struct SegmentMeasure {
    pub(crate) request: Option<crate::SegmentedRequest>,
    pub(crate) revision: u64,
    pub(crate) size: Option<(f32, f32)>,
}

impl NodeArena {
    /// Whether `slot` is a member a segment can stand for under `column`.
    fn segment_member(&self, slot: u32, column: Column, role: &str) -> bool {
        if ControlKind::of(self.node_type(slot), self.props(slot)) != Some(ControlKind::Button)
            || self.props(slot).str(PropId::AccessibilityRole) != Some(role)
        {
            return false;
        }
        match column {
            // One text or one symbol (`SegmentFace` on iOS).
            Column::Material => self.press_face(slot).is_some_and(|face| {
                face.fits
                    && face.subtitle.is_none()
                    && (face.title.is_some() != (face.symbol.is_some() || face.raster))
            }),
            _ => matches!(
                self.props(slot)
                    .str(PropId::ButtonStyle)
                    .unwrap_or("bordered"),
                "bordered" | "gray"
            ),
        }
    }

    /// The members of a segmented tablist or radio group, in order.
    pub(crate) fn segmented_members(&self, slot: u32) -> Option<Vec<u32>> {
        let column = metrics::column();
        let props = self.props(slot);
        if !matches!(column, Column::Material | Column::Neutral)
            || !matches!(
                props.str(PropId::AccessibilityRole),
                Some("radiogroup" | "tablist")
            )
            || props.str(PropId::AccessibilityOrientation) == Some("vertical")
        {
            return None;
        }
        let tablist = props.str(PropId::AccessibilityRole) == Some("tablist");
        if tablist {
            if column == Column::Neutral
                && self
                    .children(slot)
                    .iter()
                    .any(|c| self.props(*c).get(PropId::AccessibilityControls).is_some())
            {
                return None;
            }
            if self.navigation_root_list(slot) {
                return None;
            }
        }
        let style = self.style(slot);
        if style.written.has(StyleId::Appearance) && style.appearance == crate::Appearance::None {
            return None;
        }
        // A child that `display: none` takes out of the layout is no segment.
        let radios: Vec<u32> = (self.children(slot).iter().copied())
            .filter(|c| self.is_live(*c) && self.style(*c).display != Display::None)
            .collect();
        let least = if column == Column::Material { 2 } else { 1 };
        (radios.len() >= least
            && radios
                .iter()
                .all(|r| self.segment_member(*r, column, if tablist { "tab" } else { "radio" })))
        .then_some(radios)
    }

    /// Whether `slot` is a navigation root's own list, which its navigation
    /// bar shows. Local panel controls inside a route remain tabs of that
    /// route.
    fn navigation_root_list(&self, slot: u32) -> bool {
        let mut ancestor = self.parent(slot);
        let mut root = None;
        while let Some(at) = ancestor {
            if self.props(at).str(PropId::NavigationKey).is_some() {
                root = Some(at);
            }
            ancestor = self.parent(at);
        }
        root.and_then(|root| self.root_tabs(root))
            .is_some_and(|tabs| tabs.tablist == self.local_id(slot))
    }

    /// The least the content box of `slot`, a tablist or radio group, can be
    /// for the segmented control or tab bar an Apple host draws in it
    /// (`Kernel::measure_segments`). On iOS and tvOS, for what the kernel
    /// decides UIKit draws: a segmented control's measured height, or its
    /// host's report where a hatch's look sizes it, and a tab bar's report.
    /// On the Mac its host's report, else, until that report, what the
    /// host's measurer answered for its segments; `None` for one its host
    /// said it does not draw (`segments_declined`). Layout takes it as the
    /// content box's minimum (`apply_size`).
    pub(crate) fn segment_size(&self, slot: u32) -> Option<(f32, f32)> {
        if metrics::column() == Column::Ios {
            // A report, of a tab bar or a control a hatch's look sizes, is what layout cannot know
            let reported = self.segment_reports.get(&slot).copied();
            return match self.apple_groups.get(&slot)?.kind {
                AppleKind::Segmented => reported.or_else(|| self.segment_measures.get(&slot)?.size),
                AppleKind::TabBar => reported,
            };
        }
        if self.segments_declined.contains(slot) {
            return None;
        }
        (self.segment_reports.get(&slot).copied())
            .or_else(|| self.segment_measures.get(&slot)?.size)
    }

    /// Forget what the kernel knows of `slot`'s segmented control: it is
    /// gone.
    pub(crate) fn forget_segments(&mut self, slot: u32) {
        self.leave_segments(slot);
        self.apple_groups.remove(&slot);
        self.segments_dirty.remove(slot);
        self.apple_changed.remove(slot);
        self.segment_reports.remove(&slot);
        self.segments_declined.remove(slot);
    }

    /// `slot` is no longer a tablist or radio group: the kernel asks about it
    /// no more. What its host last said of it stays to the end of the commit,
    /// as a role cleared and restored in one commit reaches its host as no
    /// change (`settle_segments`).
    fn leave_segments(&mut self, slot: u32) {
        self.segment_groups.remove(slot);
        self.segments_unreported.remove(slot);
        self.segment_measures.remove(&slot);
        self.segments_left.insert(slot);
    }

    /// The end of a commit: what the hosts said of each group that left the
    /// role in it and is still out of it goes, as its host forgets it too.
    pub(crate) fn settle_segments(&mut self) {
        if self.segments_left.is_empty() {
            return;
        }
        let left: Vec<u32> = self.segments_left.iter().collect();
        self.segments_left.clear();
        for slot in left {
            if !self.segment_groups.contains(slot) {
                self.segment_reports.remove(&slot);
                self.segments_declined.remove(slot);
            }
        }
    }

    /// The segments of the segmented control an Apple host draws for
    /// `slot`, which its measurer sizes (`TextMeasurer::segmented_size`).
    /// It follows each host's rule (`SegmentsIOS.sync`, `SegmentsMac.sync`)
    /// and says nothing where it cannot follow it exactly: a horizontal
    /// `tablist` or `radiogroup` with no written `appearance: none`, not a
    /// navigation root's own list, whose buttons of the member role that
    /// handle a press (`presses`) are two or more, none its host may lift
    /// out of the group (`liftable`), each one segment (`segment_face`). On
    /// the Mac a list, whose rows a table may take, is not asked about. A tab
    /// that is a symbol over its words, as each of an iOS tab bar's is, is no
    /// segment.
    pub(crate) fn native_segments(&self, slot: u32) -> Option<crate::SegmentedRequest> {
        let column = metrics::column();
        if !matches!(column, Column::Ios | Column::Mac)
            || (column == Column::Mac && self.node_type(slot) == crate::NodeType::List)
        {
            return None;
        }
        let props = self.props(slot);
        let member = match props.str(PropId::AccessibilityRole) {
            Some("tablist") => "tab",
            Some("radiogroup") => "radio",
            _ => return None,
        };
        let style = self.style(slot);
        if props.str(PropId::AccessibilityOrientation) == Some("vertical")
            || (style.written.has(StyleId::Appearance)
                && style.appearance == crate::Appearance::None)
            || (member == "tab" && self.navigation_root_list(slot))
        {
            return None;
        }
        let members: Vec<u32> = (self.children(slot).iter().copied())
            .filter(|&c| {
                self.is_live(c)
                    && (self.is_native_button(c) || self.node_type(c) == crate::NodeType::Pressable)
                    && self.props(c).str(PropId::AccessibilityRole) == Some(member)
                    && self.presses.contains(c)
            })
            .collect();
        if members.len() < 2 || members.iter().any(|&m| self.liftable(m)) {
            return None;
        }
        let segments = (members.iter())
            .map(|&m| self.segment_face(m, column))
            .collect::<Option<Vec<_>>>()?;
        Some(crate::SegmentedRequest {
            segments,
            control_size: style.control_size,
        })
    }

    /// Whether `slot`'s host may lift it out of its parent's view, where a
    /// segment host reads it from: out of flow (`top_layer::layout_position`,
    /// a popover in the top layer included), or a shared element a transition
    /// can fly.
    fn liftable(&self, slot: u32) -> bool {
        matches!(
            crate::style::top_layer::layout_position(self, slot),
            crate::PositionType::Absolute | crate::PositionType::Fixed
        ) || self.props(slot).get(PropId::SharedElement).is_some()
    }

    /// The segment `slot`, a tab or a radio, shows (`NodeView.segmentFace`),
    /// where the kernel reads it exactly as its host does: a native button's
    /// words alone or symbol alone; on iOS and tvOS a button whose child is
    /// one picture, as UIKit's control is one height whatever its pictures;
    /// a button whose children are texts, its title their words as written,
    /// joined, but those not shown (`accessibleText`). `None` where a child
    /// is hidden from accessibility, as its host keeps the tab as authored,
    /// or one its host may lift out of the button (`liftable`); for a picture on the
    /// Mac, whose size is the one its host lays out; and for words the kernel
    /// cannot read as its host does: Markdown, a text of spans, and on the
    /// Mac, whose title is the tab's accessible name, a child's own name. On
    /// the Mac a symbol is its SF Symbol, as the button's face draws it; a
    /// role with none draws a custom icon, whose size its host lays out.
    fn segment_face(&self, slot: u32, column: Column) -> Option<crate::SegmentFace> {
        if self.is_native_button(slot) {
            let face = self
                .press_face(slot)
                .filter(|face| face.fits && !face.raster)?;
            return match (face.title, face.symbol) {
                (Some(title), None) => self.mac_titled(slot, column, title),
                (None, Some(role)) => {
                    let name = crate::apple_symbol_name(&role);
                    (column == Column::Ios || !name.is_empty())
                        .then(|| crate::SegmentFace::Symbol(name.to_owned()))
                }
                _ => None,
            };
        }
        let children = self.children(slot);
        let unread = |c: &u32| {
            self.props(*c).bool(PropId::AccessibilityElementsHidden) == Some(true)
                || self.liftable(*c)
        };
        if children.iter().any(unread) {
            return None;
        }
        if let [image] = children {
            if self.node_type(*image) == crate::NodeType::Image {
                return (column == Column::Ios).then_some(crate::SegmentFace::Picture);
            }
        }
        let mut words = Vec::new();
        for &c in children {
            let props = self.props(c);
            if self.node_type(c) != crate::NodeType::Text
                || !self.children(c).is_empty()
                || self.markup(c) != crate::text::Markup::None
                || props.get(PropId::Atoms).is_some()
                || (column == Column::Mac
                    && (props.get(PropId::AccessibilityLabel).is_some()
                        || props.get(PropId::AccessibilityLabelledBy).is_some()))
            {
                return None;
            }
            if self.style(c).display == Display::None {
                continue;
            }
            // The words as shown, transformed as their host's runs carry them
            match self.shown_text(c) {
                Some(text) if !text.is_empty() => words.push(text),
                _ => {}
            }
        }
        let title = words.join(" ");
        if title.is_empty() {
            return None;
        }
        self.mac_titled(slot, column, title)
    }

    /// A title segment for `slot`; on the Mac only where its `aria-label`,
    /// if it has one that is not empty, is the title, and no other element
    /// names it: AppKit shows a title segment's accessible name as its label
    /// (`NodeView.accessibleName`).
    fn mac_titled(&self, slot: u32, column: Column, title: String) -> Option<crate::SegmentFace> {
        let props = self.props(slot);
        let renamed = props.get(PropId::AccessibilityLabelledBy).is_some()
            || (props.str(PropId::AccessibilityLabel))
                .is_some_and(|label| !label.is_empty() && label != title);
        (column != Column::Mac || !renamed).then_some(crate::SegmentFace::Title(title))
    }

    /// Whether `slot` is itself a grouped list's row: as the web's sheet has
    /// it, such a group spans the card, with no track of its own, so the
    /// row's separator still reaches the card's edge.
    pub(crate) fn grouped_row(&self, slot: u32) -> bool {
        self.props(slot).bool(PropId::GroupedRowSeparator) == Some(true)
    }

    /// Whether the author laid `slot` out, which the equal columns would
    /// replace: wrote its `display` or a flex or grid row of its own, or
    /// sized one of its children along the row (a `flex` row, a width).
    pub(crate) fn authored_layout(&self, slot: u32) -> bool {
        let wrote = |s: u32, rows: &[StyleId]| {
            let written = self.style(s).written;
            rows.iter().any(|id| written.has(*id))
        };
        wrote(
            slot,
            &[
                StyleId::Display,
                StyleId::FlexDirection,
                StyleId::FlexWrap,
                StyleId::JustifyContent,
                StyleId::GridTemplateColumns,
                StyleId::GridAutoFlow,
            ],
        ) || (self.children(slot).iter()).any(|c| {
            // The children `segmented_members` counts: a hidden one sizes
            // nothing.
            self.is_live(*c)
                && self.style(*c).display != Display::None
                && wrote(
                    *c,
                    &[
                        StyleId::FlexBasis,
                        StyleId::FlexGrow,
                        StyleId::FlexShrink,
                        StyleId::Width,
                        StyleId::MinWidth,
                        StyleId::MaxWidth,
                    ],
                )
        })
    }

    /// Where `slot` sits among its group's segments, when it is one, in the
    /// order the group lays them out along its main axis: backwards in a
    /// reversed flex direction (right to left is the painter's and the
    /// margins' own mirroring). A radio's own `order` would move it too, but
    /// a button that writes one is no native button (LLP 1104 D2).
    pub(crate) fn segment_place(&self, slot: u32) -> Option<SegmentPlace> {
        if !matches!(metrics::column(), Column::Material | Column::Neutral) {
            return None;
        }
        let group = self.parent(slot)?;
        let mut radios = self.segmented_members(group)?;
        let style = self.effective_style(group);
        if style.display == Display::Flex
            && matches!(
                style.flex_direction,
                FlexDirection::RowReverse | FlexDirection::ColumnReverse
            )
        {
            radios.reverse();
        }
        let at = radios.iter().position(|r| *r == slot)?;
        Some(match (at, radios.len()) {
            (_, 1) => SegmentPlace::Only,
            (0, _) => SegmentPlace::First,
            (at, n) if at + 1 == n => SegmentPlace::Last,
            _ => SegmentPlace::Middle,
        })
    }
}

/// A length of `column`'s, px.
fn metric(index: usize, column: Column) -> f32 {
    metrics::length_in(index, column, 0.0, 0.0).unwrap_or(0.0)
}

/// Whether `slot` is a tablist or radio group an Apple host can draw as its
/// own segmented control, whose size the kernel holds
/// (`NodeArena::segment_size`). A table's column header with the role is the
/// native header's to size (`style::table::column_header`).
pub(crate) fn native_group(arena: &NodeArena, slot: u32) -> bool {
    arena.segment_groups.contains(slot)
        && matches!(metrics::column(), Column::Ios | Column::Mac)
        && !crate::style::table::column_header(arena, slot)
}

/// The size layout gives `slot`, a group an Apple host draws as its own
/// segmented control (`NodeArena::segment_size`): the control fills the
/// content box, so its size is the content box's minimum whatever the box
/// sizing, layout adding the padding and border it resolves (Taffy patch 97).
/// A radio group is the control's height, as its hidden radios, whose text
/// follows Dynamic Type where the control's does not, make it no taller
/// (LLP 1116.019 D1): in a `border-box` group that height leaves less to the
/// content box, which the minimum raises back to the control's. Applied
/// after every pass that sets the box.
pub(crate) fn apply_size(arena: &NodeArena, slot: u32, s: &mut taffy::style::Style) {
    if !native_group(arena, slot) {
        return;
    }
    let Some((width, height)) = arena.segment_size(slot) else {
        return;
    };
    s.rare.content_min_size = taffy::geometry::Size {
        width: Some(width),
        height: Some(height),
    };
    let radios = arena.props(slot).str(PropId::AccessibilityRole) == Some("radiogroup");
    if radios && s.size.height.is_auto() {
        s.size.height = taffy::prelude::length(height);
    }
}

/// The engine style of a segmented group and of its segments.
///
/// The group is as wide as its segments (the web's `width: fit-content`,
/// Compose's `width(IntrinsicSize.Min)`) and no wider than what holds it.
/// Under Material it is one row of equal columns (`Modifier.weight(1f)` on
/// each segment), so it is as wide as its widest segment makes them all;
/// a gap of minus the outline overlaps neighbours on one line, as
/// `Arrangement.spacedBy(-BorderWidth)` does, so the group is n widest
/// segments less n − 1 outlines.
/// Under the neutral look each segment keeps its own width.
pub(crate) fn apply(arena: &NodeArena, slot: u32, s: &mut taffy::style::Style) {
    let column = metrics::column();
    if !matches!(column, Column::Material | Column::Neutral) {
        return;
    }
    let written = arena.style(slot).written;
    if arena.segmented_members(slot).is_some() {
        // The track's padding is inside the group's width, as the web's
        // sheet has it (`box-sizing: border-box`).
        if !written.has(StyleId::BoxSizing) {
            s.box_sizing = taffy::style::BoxSizing::BorderBox;
        }
        if !arena.grouped_row(slot) {
            hug(arena, slot, s);
        }
        if column == Column::Material && !arena.authored_layout(slot) {
            s.display = taffy::style::Display::Grid;
            s.grid_auto_flow = taffy::style::GridAutoFlow::Column;
            // `minmax(0, 1fr)`: equal shares however narrow the group, as
            // Compose's weights share the row; a bare `1fr` keeps each
            // segment's own width as its minimum and overflows.
            s.rare.grid_auto_columns = vec![taffy::style_helpers::minmax(
                taffy::style::MinTrackSizingFunction::length(0.0),
                taffy::style::MaxTrackSizingFunction::fr(1.0),
            )];
            if !written.has(StyleId::ColumnGap) {
                s.gap.width = Lp::length(-metric(
                    crate::generated::metric::SEGMENTED_BUTTON_OUTLINE,
                    Column::Material,
                ));
            }
        }
    }
}

/// `width: max-content; max-width: 100%`, each where the author wrote none:
/// as wide as its segments, in a block, a flex column or a grid alike (an
/// automatic width would stretch there), and no wider than what holds it.
/// In a column that would stretch it, its own width at the start.
fn hug(arena: &NodeArena, slot: u32, s: &mut taffy::style::Style) {
    let own = arena.style(slot);
    if !own.written.has(StyleId::MaxWidth) {
        s.max_size.width = taffy::Dimension::percent(1.0);
    }
    if own.written.has(StyleId::Width) {
        return;
    }
    s.size.width = taffy::style::Dimension::max_content();
    s.item_is_table = true;
    let Some(parent) = arena.parent(slot) else {
        return;
    };
    let holder = arena.effective_style(parent);
    let column = holder.display == Display::Flex
        && matches!(
            holder.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        );
    if column
        && own.align_self == AlignSelf::Auto
        && matches!(holder.align_items, AlignItems::Normal | AlignItems::Stretch)
    {
        s.align_self = Some(taffy::style::AlignSelf::START);
    }
}

/// What changed on a node, for [`changed`].
enum Change {
    Prop(PropId),
    Style(crate::StyleMask),
}

/// [`changed`] for a prop.
pub(crate) fn prop_changed(
    arena: &mut NodeArena,
    layout: &mut dyn crate::layout::LayoutMirror,
    slot: u32,
    prop: PropId,
    touched: &mut Vec<crate::NodeKey>,
) -> bool {
    // A tablist or radio group, which an Apple host can draw as its own segmented control (`Kernel::measure_segments`):
    // a box that lays out its children, as its host takes (`SegmentGroups.owns`), on an Apple host
    if prop == PropId::AccessibilityRole {
        use crate::NodeType::{List, ScrollView, View};
        let container = matches!(arena.node_type(slot), View | List | ScrollView)
            && matches!(metrics::column(), Column::Ios | Column::Mac);
        let group = arena.props(slot).str(PropId::AccessibilityRole);
        if container && matches!(group, Some("tablist" | "radiogroup")) {
            let reported =
                arena.segment_reports.contains_key(&slot) || arena.segments_declined.contains(slot);
            if arena.segment_groups.insert(slot) {
                if !reported {
                    arena.segments_unreported.insert(slot);
                }
                // Restyle it to take its control's size again, from a report it kept too
                restyle(arena, layout, &[slot]);
            }
        } else if arena.segment_groups.contains(slot) {
            // The size it held goes with the role
            arena.leave_segments(slot);
            restyle(arena, layout, &[slot]);
        }
    }
    changed(arena, layout, slot, Change::Prop(prop), touched)
}

/// [`changed`] for style rows.
pub(crate) fn style_changed(
    arena: &mut NodeArena,
    layout: &mut dyn crate::layout::LayoutMirror,
    slot: u32,
    mask: crate::StyleMask,
    touched: &mut Vec<crate::NodeKey>,
) -> bool {
    changed(arena, layout, slot, Change::Style(mask), touched)
}

/// Restyle each group whose layout reads `slot`, and every radio of it,
/// when something it reads changes there:
/// - on the group or a radio: a role, an orientation, a button style, a
///   `type`, the grouped-row mark, an `appearance` or any layout row (its
///   `display`, its flex and grid rows, a radio's `order`, its sizes);
/// - inside a radio: a text's words or an image's source, which decide
///   whether its face is one a segment can show;
/// - on the group's parent: its `display`, `flex-direction` and
///   `align-items`, which decide how the group hugs its segments.
///
/// Whether any group was.
fn changed(
    arena: &mut NodeArena,
    layout: &mut dyn crate::layout::LayoutMirror,
    slot: u32,
    what: Change,
    touched: &mut Vec<crate::NodeKey>,
) -> bool {
    let column = metrics::column();
    if !matches!(column, Column::Material | Column::Neutral | Column::Ios) {
        return false;
    }
    let group = |s: u32| {
        matches!(
            arena.props(s).str(PropId::AccessibilityRole),
            Some("radiogroup" | "tablist")
        )
    };
    let parent = arena.parent(slot);
    let mut groups: Vec<u32> = Vec::new();
    match what {
        Change::Prop(
            PropId::AccessibilityRole
            | PropId::AccessibilityControls
            | PropId::AccessibilityOrientation
            | PropId::ButtonStyle
            | PropId::Type
            | PropId::GroupedRowSeparator,
        ) => {
            // A role that changes may have been a group's: its children
            // are read again whatever it is now.
            let role = matches!(what, Change::Prop(PropId::AccessibilityRole));
            groups.extend(std::iter::once(slot).filter(|s| role || group(*s)));
            groups.extend(parent.filter(|p| group(*p)));
        }
        Change::Prop(PropId::Text | PropId::ImageSource | PropId::AccessibilityElementsHidden) => {
            groups.extend(parent.and_then(|p| arena.parent(p)).filter(|g| group(*g)));
        }
        Change::Prop(PropId::NavigationKey) => {
            // Root-tab discovery stops at route keys. A new key can hide
            // formerly root-owned tabs, whose cached layout must change too.
            groups.extend(
                arena
                    .subtree(slot)
                    .into_iter()
                    .filter(|s| arena.props(*s).str(PropId::AccessibilityRole) == Some("tablist")),
            );
        }
        Change::Prop(_) => {}
        Change::Style(mask) => {
            if mask.intersects(crate::StyleMask::LAYOUT) || mask.has(StyleId::Appearance) {
                groups.extend(std::iter::once(slot).filter(|s| group(*s)));
                groups.extend(parent.filter(|p| group(*p)));
            }
            if mask.has(StyleId::ImageRendering)
                || mask.has(StyleId::Display)
                || mask.intersects(crate::StyleMask::TEXT)
            {
                groups.extend(parent.and_then(|p| arena.parent(p)).filter(|g| group(*g)));
            }
            if [
                StyleId::Display,
                StyleId::FlexDirection,
                StyleId::AlignItems,
            ]
            .iter()
            .any(|id| mask.has(*id))
            {
                let held = arena.children(slot).iter().copied().filter(|c| group(*c));
                groups.extend(held);
            }
        }
    }
    if matches!(
        what,
        Change::Prop(
            PropId::Id
                | PropId::NavigationKey
                | PropId::AccessibilityRole
                | PropId::AccessibilityControls
        )
    ) {
        groups.extend(navigation_lists(arena, slot));
    }
    groups.sort_unstable();
    groups.dedup();
    if column == Column::Ios {
        // iOS draws the control itself: of the group, only its size is the kernel's (`segment_size`)
        restyle(arena, layout, &groups);
        return !groups.is_empty();
    }
    for group in &groups {
        let members: Vec<u32> = std::iter::once(*group)
            .chain(arena.children(*group).iter().copied())
            .collect();
        for s in members {
            if let Some(node) = arena.taffy(s) {
                layout.restyle(arena, s, node);
                layout.mark_dirty(node);
            }
            arena.mark_export_dirty(s, crate::NodeFlags::PAINT_DIRTY);
            touched.push(arena.key(s));
        }
    }
    !groups.is_empty()
}

/// [`changed`] for a change to `parent`'s children: `parent` a group, a
/// radio (whose face is read from its children), or a group's new parent.
pub(crate) fn children_changed(
    arena: &mut NodeArena,
    layout: &mut dyn crate::layout::LayoutMirror,
    parent: u32,
) {
    let column = metrics::column();
    if !matches!(column, Column::Material | Column::Neutral | Column::Ios) {
        return;
    }
    let group = |slot: u32| {
        matches!(
            arena.props(slot).str(PropId::AccessibilityRole),
            Some("radiogroup" | "tablist")
        )
    };
    let groups = std::iter::once(parent)
        .chain(arena.parent(parent))
        .find(|s| group(*s))
        .into_iter()
        .chain(arena.children(parent).iter().copied().filter(|c| group(*c)))
        .chain(navigation_lists(arena, parent))
        .chain(behind_keyed_children(arena, parent));
    let groups: Vec<u32> = groups.collect();
    if column == Column::Ios {
        restyle(arena, layout, &groups);
        return;
    }
    for group in groups {
        for slot in std::iter::once(group).chain(arena.children(group).iter().copied()) {
            if let Some(node) = arena.taffy(slot) {
                layout.restyle(arena, slot, node);
                layout.mark_dirty(node);
            }
        }
    }
}

/// Restyle each of `groups` alone, whose size (`NodeArena::segment_size`) its segments decide,
/// and have the kernel decide it again before the next layout (`Kernel::measure_segments`).
fn restyle(arena: &mut NodeArena, layout: &mut dyn crate::layout::LayoutMirror, groups: &[u32]) {
    for &group in groups {
        arena.segments_dirty.insert(group);
        if let Some(node) = arena.taffy(group) {
            layout.restyle(arena, group, node);
            layout.mark_dirty(node);
        }
    }
}

/// The tablists behind a keyed child of `parent`: root-tab discovery
/// ([`navigation_lists`]) stops at a route key, so tabs moved into a keyed
/// container that is then attached would keep a root tab's layout.
fn behind_keyed_children(arena: &NodeArena, parent: u32) -> Vec<u32> {
    if !matches!(metrics::column(), Column::Material | Column::Neutral) {
        return Vec::new();
    }
    (arena.children(parent).iter())
        .filter(|c| arena.props(**c).get(PropId::NavigationKey).is_some())
        .flat_map(|c| arena.subtree(*c))
        .filter(|s| arena.props(*s).str(PropId::AccessibilityRole) == Some("tablist"))
        .collect()
}

/// A detached keyed subtree's tablists can become or stop being root lists
/// (`navigation_root_list`), flipping `segment_place` on their member buttons
/// (LLP 1208.000 D1.2).
pub(crate) fn detached_keyed(
    arena: &NodeArena,
    layout: &mut dyn crate::layout::LayoutMirror,
    slot: u32,
) {
    if !matches!(metrics::column(), Column::Material | Column::Neutral)
        || arena.props(slot).get(PropId::NavigationKey).is_none()
    {
        return;
    }
    for group in arena
        .subtree(slot)
        .into_iter()
        .filter(|s| arena.props(*s).str(PropId::AccessibilityRole) == Some("tablist"))
    {
        for member in std::iter::once(group).chain(arena.children(group).iter().copied()) {
            if let Some(node) = arena.taffy(member) {
                layout.restyle(arena, member, node);
                layout.mark_dirty(node);
            }
        }
    }
}

/// Root-tab membership also reads panel ids and topology outside the group.
/// Refresh tablists in that navigation tree when those inputs move.
fn navigation_lists(arena: &NodeArena, slot: u32) -> Vec<u32> {
    if metrics::column() != Column::Material {
        return Vec::new();
    }
    let mut at = Some(slot);
    let mut root = slot;
    while let Some(s) = at {
        if arena.props(s).get(PropId::NavigationKey).is_some() {
            root = s;
        }
        at = arena.parent(s);
    }
    fn walk(arena: &NodeArena, slot: u32, lists: &mut Vec<u32>) {
        if arena.props(slot).str(PropId::AccessibilityRole) == Some("tablist") {
            lists.push(slot);
        }
        if arena.props(slot).get(PropId::NavigationKey).is_none() {
            for child in arena.children(slot) {
                walk(arena, *child, lists);
            }
        }
    }
    let mut lists = Vec::new();
    for child in arena.children(root) {
        walk(arena, *child, &mut lists);
    }
    lists
}
