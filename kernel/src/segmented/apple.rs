//! What UIKit draws for a `tablist` or `radiogroup` (LLP 1116.004 D5.2): the
//! one rule, which the iOS and tvOS host draws exactly (`SegmentsIOS.sync`).
//! The kernel decides each group from the committed tree when one of its
//! inputs changes (`segments_dirty`), and its host reads each changed
//! decision with the batch that made it (`Kernel::take_apple_groups`).
use crate::arena::NodeArena;
use crate::{NodeType, PropId, StyleId};

/// What UIKit draws in place of a group's members.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppleKind {
    /// `UISegmentedControl`, as tall as UIKit makes it at the group's
    /// control size whatever its segments.
    Segmented,
    /// `UITabBar`, for a tablist each of whose tabs is a symbol over its
    /// words. It spans its box and takes the bottom safe area where it sits
    /// there, so its host reports its size.
    TabBar,
}

/// A group UIKit draws as its own control, and its members in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleGroup {
    pub(crate) kind: AppleKind,
    pub(crate) members: Vec<u32>,
}

impl NodeArena {
    /// What UIKit draws for `slot`: a horizontal `tablist` or `radiogroup`
    /// (`segmented::native_group`) with no written `appearance: none`, not a
    /// navigation root's own list, whose buttons of the member role that
    /// handle a press (`presses`) are two or more. A tablist each of whose
    /// tabs is a symbol over its words is a tab bar; a group each of whose
    /// members is one segment (`segment_shape`) is a segmented control;
    /// any other keeps its members as authored.
    pub(crate) fn apple_group(&self, slot: u32) -> Option<AppleGroup> {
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
        let kind = if member == "tab" && members.iter().all(|&m| self.tab_bar_face(m)) {
            AppleKind::TabBar
        } else if members.iter().all(|&m| self.segment_shape(m)) {
            AppleKind::Segmented
        } else {
            return None;
        };
        Some(AppleGroup { kind, members })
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
