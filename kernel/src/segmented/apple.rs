//! What an Apple host draws for a `tablist` or `radiogroup` (LLP 1116.004
//! D5.2): the one rule, which the iOS, tvOS and Mac hosts draw exactly
//! (`SegmentsIOS.sync`, `SegmentsMac.sync`). The kernel decides each group
//! from the committed tree when one of its inputs changes (`segments_dirty`),
//! and its host reads each changed decision with the batch that made it
//! (`Kernel::take_apple_groups`).
use crate::arena::NodeArena;
use crate::style::metrics::{self, Column};
use crate::{NodeType, PropId, StyleId};

/// What an Apple host draws in place of a group's members.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppleKind {
    /// `UISegmentedControl`, as tall as UIKit makes it at the group's
    /// control size whatever its segments, or `NSSegmentedControl`, as wide
    /// as its segments.
    Segmented,
    /// `UITabBar`, for a tablist each of whose tabs is a symbol over its
    /// words. It spans its box and takes the bottom safe area where it sits
    /// there, so its host reports its size.
    TabBar,
}

/// What an Apple host is told it draws for a group (`Kernel::take_apple_groups`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppleDraw {
    /// The control.
    pub kind: AppleKind,
    /// Its members, one segment or tab bar item each.
    pub members: Vec<crate::ViewId>,
    /// Whether the host reports the control's size: a tab bar, and on the Mac a segment the kernel does not read.
    pub reports: bool,
}

/// A group an Apple host draws as its own control, and its members in order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppleGroup {
    pub(crate) kind: AppleKind,
    pub(crate) members: Vec<u32>,
    /// What the kernel asks its measurer about the control
    /// (`TextMeasurer::segmented_size`): on iOS and tvOS its control size
    /// alone, on the Mac its segments too. `None` where only the drawn
    /// control can say, which its host reports: a tab bar, and on the Mac a
    /// segment whose words or picture the kernel does not read as AppKit
    /// draws them.
    pub(crate) request: Option<crate::SegmentedRequest>,
}

impl NodeArena {
    /// What an Apple host draws for `slot`: a horizontal `tablist` or
    /// `radiogroup` (`segmented::native_group`) with no written `appearance:
    /// none`, not a navigation root's own list, and on the Mac not a list,
    /// whose rows a table may take, whose buttons of the member role that
    /// handle a press (`presses`) are two or more. On iOS and tvOS a tablist
    /// each of whose tabs is a symbol over its words is a tab bar; a group
    /// each of whose members is one segment (`segment_shape`) is a segmented
    /// control; any other keeps its members as authored.
    pub(crate) fn apple_group(&self, slot: u32) -> Option<AppleGroup> {
        let column = metrics::column();
        if column == Column::Mac && self.node_type(slot) == NodeType::List {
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
                    && (self.is_native_button(c) || self.node_type(c) == NodeType::Pressable)
                    && self.props(c).str(PropId::AccessibilityRole) == Some(member)
                    && self.presses.contains(c)
            })
            .collect();
        if members.len() < 2 {
            return None;
        }
        let control_size = style.control_size;
        if column == Column::Ios && member == "tab" && members.iter().all(|&m| self.tab_bar_face(m))
        {
            return Some(AppleGroup {
                kind: AppleKind::TabBar,
                members,
                request: None,
            });
        }
        if !members.iter().all(|&m| self.segment_shape(m)) {
            return None;
        }
        let segments = match column {
            // UIKit's control is one height whatever its segments
            Column::Ios => Some(Vec::new()),
            _ => (members.iter()).map(|&m| self.mac_face(m)).collect(),
        };
        let request = segments.map(|segments| crate::SegmentedRequest {
            segments,
            control_size,
        });
        Some(AppleGroup {
            kind: AppleKind::Segmented,
            members,
            request,
        })
    }

    /// The segment AppKit draws for `slot`, a member that is one segment
    /// (`segment_shape`), where the kernel reads it as AppKit draws it: a
    /// native button's words alone, or its symbol alone by its SF Symbol
    /// name; a button's texts' words as shown (`shown_text`), joined, but
    /// those not displayed. `None` for a picture, whose size is the one its
    /// host lays out, a custom icon, Markdown and a text of spans: its host
    /// reports the control's size.
    fn mac_face(&self, slot: u32) -> Option<crate::SegmentFace> {
        if self.is_native_button(slot) {
            let face = self.press_face(slot)?;
            return match (face.title, face.symbol) {
                (Some(title), None) => Some(crate::SegmentFace::Title(title)),
                (None, Some(role)) => {
                    let name = crate::apple_symbol_name(&role);
                    (!name.is_empty()).then(|| crate::SegmentFace::Symbol(name.to_owned()))
                }
                _ => None,
            };
        }
        let mut words = Vec::new();
        for &c in self.children(slot) {
            if self.node_type(c) != NodeType::Text
                || !self.children(c).is_empty()
                || self.markup(c) != crate::text::Markup::None
                || self.props(c).get(PropId::Atoms).is_some()
            {
                return None;
            }
            if self.style(c).display == crate::Display::None {
                continue;
            }
            match self.shown_text(c) {
                Some(text) if !text.is_empty() => words.push(text),
                _ => {}
            }
        }
        Some(crate::SegmentFace::Title(words.join(" ")))
    }

    /// Whether `slot`, a tab or a radio, can be one segment (`NodeView.segmentFace`):
    /// a native button's words alone or symbol alone, or a button whose
    /// children are one picture, or texts that show some words, none hidden
    /// from accessibility. UIKit's control is one height whatever the
    /// segment shows, so its words themselves are its host's to read.
    fn segment_shape(&self, slot: u32) -> bool {
        if self.is_native_button(slot) {
            return self.press_face(slot).is_some_and(|face| {
                face.fits && !face.raster && (face.title.is_some() != face.symbol.is_some())
            });
        }
        let children = self.children(slot);
        if children.is_empty()
            || (children.iter())
                .any(|&c| self.props(c).bool(PropId::AccessibilityElementsHidden) == Some(true))
        {
            return false;
        }
        if let [image] = children {
            if self.node_type(*image) == NodeType::Image {
                return true;
            }
        }
        children
            .iter()
            .all(|&c| self.node_type(c) == NodeType::Text)
            && (children.iter())
                .any(|&c| self.style(c).display != crate::Display::None && self.has_words(c))
    }

    /// Whether `slot`, a tab, is a symbol over its words, a tab bar item's
    /// shape (`TabBarFace`): a native button with both, or a button whose
    /// two children are a `symbol:` picture and a text with words.
    fn tab_bar_face(&self, slot: u32) -> bool {
        if self.is_native_button(slot) {
            return self
                .press_face(slot)
                .is_some_and(|face| face.fits && face.symbol.is_some() && face.title.is_some());
        }
        let symbol = |c: u32| {
            self.node_type(c) == NodeType::Image
                && (self.props(c).str(PropId::ImageSource))
                    .is_some_and(|s| s.starts_with("symbol:"))
        };
        let words = |c: u32| self.node_type(c) == NodeType::Text && self.has_words(c);
        matches!(self.children(slot), [a, b] if (symbol(*a) && words(*b)) || (symbol(*b) && words(*a)))
    }

    /// Whether the text `slot` holds some words, in its own `text` or in a
    /// span's.
    fn has_words(&self, slot: u32) -> bool {
        (self.props(slot).str(PropId::Text)).is_some_and(|t| !t.is_empty())
            || self.children(slot).iter().any(|&c| self.has_words(c))
    }
}
