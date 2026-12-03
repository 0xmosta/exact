//! The neutral route title's `1lh` is measured by the host, including an
//! empty title and `line-height: normal` (host/web/neutral.css; LLP 1208.000 D3).
use super::*;

impl LayoutTree {
    pub(super) fn prepare_titles(
        &mut self,
        root: NodeId,
        arena: &NodeArena,
        measurer: &mut dyn TextMeasurer,
        node_for: &dyn Fn(u32) -> Option<NodeId>,
    ) -> Result<(), LayoutError> {
        self.prepare_titles_for_column(
            root,
            arena,
            measurer,
            node_for,
            crate::style::metrics::column(),
        )
    }

    pub(super) fn prepare_titles_for_column(
        &mut self,
        root: NodeId,
        arena: &NodeArena,
        measurer: &mut dyn TextMeasurer,
        node_for: &dyn Fn(u32) -> Option<NodeId>,
        column: crate::style::metrics::Column,
    ) -> Result<(), LayoutError> {
        #[cfg(test)]
        {
            self.probes.title_visits = 0;
        }
        let neutral = column == crate::style::metrics::Column::Neutral;
        if self.neutral_titles.is_empty()
            && (!neutral || (arena.heading_slots.is_empty() && self.raw_leaves.is_empty()))
        {
            #[cfg(any(debug_assertions, test))]
            self.shadow_check_titles(arena);
            return Ok(());
        }
        let mut seen = IdSet::default();
        let mut candidates = Vec::new();
        if neutral {
            for &slot in &arena.heading_slots {
                if let Some(node) = node_for(slot).filter(|n| self.slots.get(n) == Some(&slot)) {
                    if seen.insert(node) {
                        candidates.push((node, slot));
                    }
                }
            }
            for &node in &self.raw_leaves {
                if seen.insert(node) {
                    if let Some(&slot) = self.slots.get(&node) {
                        candidates.push((node, slot));
                    }
                }
            }
        }
        for &node in &self.neutral_titles {
            if seen.insert(node) {
                if let Some(&slot) = self.slots.get(&node) {
                    candidates.push((node, slot));
                }
            }
        }
        let mut styles = Vec::new();
        for (node, slot) in candidates {
            #[cfg(test)]
            {
                self.probes.title_visits += 1;
            }
            let title = arena.neutral_header_title_in(slot, column);
            if !title && !self.neutral_titles.contains(&node) {
                continue;
            }
            let mut at = Some(node);
            let mut visible = true;
            while let Some(n) = at {
                visible &= self
                    .taffy
                    .style(n)
                    .is_ok_and(|s| s.display != taffy::Display::None);
                if n == root {
                    break;
                }
                at = self.taffy.parent(n);
            }
            if !visible || at.is_none() {
                continue;
            }
            // Preserve temporary sizes used by auto-height measurement.
            // Only the line floor and block margins belong to this default.
            let authored = taffy_style(arena, slot);
            let mut style = self.taffy.style(node).expect("title node").clone();
            style.min_size.height = authored.min_size.height;
            style.margin.top = authored.margin.top;
            style.margin.bottom = authored.margin.bottom;
            if title {
                let text = arena.text_style(slot);
                let line = match text.used_line_height() {
                    Some(line) => line,
                    None => {
                        let run = TextRun {
                            text: "M".into(),
                            style: text,
                            edges: Default::default(),
                            clone_edges: Default::default(),
                            inline: None,
                        };
                        let mut paragraph =
                            crate::text::Paragraph::from_style(&crate::StyleProps::default());
                        paragraph.strut = text;
                        let request = TextMeasureRequest {
                            runs: std::slice::from_ref(&run),
                            paragraph,
                            atoms: Default::default(),
                            width: AxisOffer::MaxContent,
                            height: AxisOffer::MaxContent,
                            exclusions: &[],
                        };
                        let measured = measurer.measure(&request);
                        if !measured.is_valid() {
                            return Err(LayoutError::InvalidTextMetrics(arena.local_id(slot)));
                        }
                        measured.height
                    }
                };
                arena.neutral_title_layout(slot, line, &mut style);
            }
            styles.push((node, title, style));
        }
        let mut removed = false;
        for (node, title, style) in styles {
            if title {
                self.neutral_titles.insert(node);
            } else if self.neutral_titles.remove(&node) {
                removed = true;
            }
            self.set_style(node, style);
        }
        if removed {
            fields::shrink_set_if_sparse(&mut self.neutral_titles);
        }
        #[cfg(any(debug_assertions, test))]
        self.shadow_check_titles(arena);
        Ok(())
    }

    #[cfg(any(debug_assertions, test))]
    fn shadow_check_titles(&self, arena: &NodeArena) {
        if self.slots.len() > 512 || arena.live_count() > 512 {
            return;
        }
        let expected: IdSet<u32> = arena
            .iter_live()
            .filter(|&slot| {
                arena.node_type(slot) == NodeType::Text
                    && arena
                        .props(slot)
                        .get(crate::PropId::AccessibilityHeadingLevel)
                        == Some(&crate::PropValue::Int(1))
            })
            .collect();
        assert_eq!(
            arena.heading_slots, expected,
            "arena.heading_slots diverged from live level-1 Text headings"
        );
    }
}
