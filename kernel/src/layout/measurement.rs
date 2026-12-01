//! Measured-leaf facts and pending geometry (LLP 1051.000 D5).
use super::*;

// @ref LLP 1043.000 §3 D3 — keep the proof with Taffy's measured leaf.
#[derive(Default, Clone, Debug)]
pub(super) struct MeasureContext {
    pub(super) slot: u32,
    pub(super) pending: bool,
    pub(super) pending_pass: u64,
    pub(super) asynchronous: bool,
    pub(super) kind: alert::Kind,
    pub(super) pass: u64,
    pub(super) height_measured: bool,
    pub(super) text_item: Option<Frame>,
    // At most LEAF_OFFERS per live leaf; text/style invalidation clears them.
    pub(super) measurements: Vec<Measurement>,
    // @ref LLP 1043.000 §8 — the shapes an admitted auto-height leaf is
    // measured around (border-box coordinates), written only by settle_flow;
    // changing them clears `measurements`, whose key does not include them.
    pub(super) flow: Vec<exact_textflow::FlowShape>,
    // A fitted paragraph's unscaled min-content width (`fit`), cleared with
    // `measurements`.
    pub(super) fit_natural: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Measurement {
    pub(super) width: AxisOffer,
    pub(super) height: AxisOffer,
    pub(super) metrics: TextMetrics,
    // The scale a fitted paragraph was measured at; 1 for any other.
    pub(super) scale: f32,
}

impl MeasureContext {
    pub(super) fn begin(&mut self, pass: u64) {
        if self.pending_pass != pass {
            self.pending_pass = pass;
            self.pending = false;
        }
    }

    /// After a host's min-content measure of a text, the max-content answer
    /// the host holds (`TextMeasurer::max_content_held`), kept as a
    /// max-content measure's would be. Shapes flowing the text keep today's
    /// path.
    pub(super) fn remember_held(
        &mut self,
        arena: &NodeArena,
        slot: u32,
        measurer: &mut dyn TextMeasurer,
        stamp: Option<&crate::text::ParagraphStamp>,
    ) {
        if arena.node_type(slot) != NodeType::Text
            || !self.flow.is_empty()
            || self
                .measurements
                .iter()
                .any(|m| m.width == AxisOffer::MaxContent)
        {
            return;
        }
        let Some(mut metrics) = stamp.and_then(|stamp| measurer.max_content_held(stamp)) else {
            return;
        };
        if metrics.pending || !metrics.is_valid() {
            return;
        }
        crate::time::reserve(arena, slot, measurer, &mut metrics);
        self.remember(Measurement {
            width: AxisOffer::MaxContent,
            height: AxisOffer::MaxContent,
            metrics,
            scale: 1.0,
        });
    }

    pub(super) fn remember(&mut self, measurement: Measurement) {
        if measurement.metrics.pending {
            self.asynchronous = true;
            self.measurements.clear();
        }
        // A worker's current accepted width supersedes historical scalar widths.
        if self.asynchronous {
            return;
        }
        if self.measurements.len() == LEAF_OFFERS {
            self.measurements.remove(0);
        }
        self.measurements.push(measurement);
    }
}

impl LayoutTree {
    /// A height-auto query publishes nothing, including pending flags.
    pub(crate) fn restore_text_pending(&mut self) {
        for (node, pending) in self.pending_text_changes.drain() {
            if let Some(context) = self.taffy.get_node_context_mut(node) {
                context.pending = pending;
            }
        }
    }

    pub(crate) fn text_pending(&self, arena: &NodeArena, slot: u32) -> bool {
        arena
            .taffy(slot)
            .into_iter()
            .chain(self.alert_prefixes.get(&slot).copied())
            .any(|node| self.taffy.get_node_context(node).is_some_and(|c| c.pending))
    }
}

#[cfg(test)]
mod tests {
    use crate::text::ParagraphStamp;
    use crate::{AxisOffer, Kernel, MonospaceMeasurer, NodeType, Offer, Op, PropId, StyleId};
    use crate::{StyleProps, StyleValue, TextMeasureRequest, TextMeasurer, TextMetrics};
    use std::{cell::RefCell, rc::Rc};

    /// The width offers a height-free host is asked.
    struct Offers(Rc<RefCell<Vec<AxisOffer>>>);
    impl TextMeasurer for Offers {
        fn measure(&mut self, request: &TextMeasureRequest<'_>) -> TextMetrics {
            self.0.borrow_mut().push(request.width);
            MonospaceMeasurer::default().measure(request)
        }
        fn height_free(&self) -> bool {
            true
        }
    }

    /// The width offers a height-free host is asked, and the max-content
    /// answer its last min-content measure left it holding.
    #[derive(Default)]
    struct Holding {
        offers: Rc<RefCell<Vec<AxisOffer>>>,
        held: Option<(ParagraphStamp, TextMetrics)>,
    }
    impl TextMeasurer for Holding {
        fn measure(&mut self, request: &TextMeasureRequest<'_>) -> TextMetrics {
            MonospaceMeasurer::default().measure(request)
        }
        fn measure_identified(
            &mut self,
            stamp: &ParagraphStamp,
            request: &TextMeasureRequest<'_>,
        ) -> TextMetrics {
            self.offers.borrow_mut().push(request.width);
            if request.width == AxisOffer::MinContent {
                let max = TextMeasureRequest {
                    width: AxisOffer::MaxContent,
                    ..request.clone()
                };
                self.held = Some((stamp.clone(), self.measure(&max)));
            }
            self.measure(request)
        }
        fn max_content_held(&mut self, stamp: &ParagraphStamp) -> Option<TextMetrics> {
            self.held
                .clone()
                .filter(|(s, _)| s == stamp)
                .map(|(_, m)| m)
        }
        fn height_free(&self) -> bool {
            true
        }
    }

    /// A word that grows in a row is asked its min-content width for its
    /// automatic minimum; the max-content answer its host then holds answers
    /// its height at the width it grew to.
    #[test]
    fn a_held_max_content_answer_spares_a_measure() {
        let host = Holding::default();
        let offers = host.offers.clone();
        let mut k = Kernel::new(Box::new(host));
        let mut row = StyleProps::default();
        row.set_dynamic(StyleId::Display, &StyleValue::Text("flex".into()))
            .unwrap();
        row.set_dynamic(StyleId::Width, &StyleValue::Number(200.0))
            .unwrap();
        let mut item = StyleProps::default();
        item.set_dynamic(StyleId::FlexGrow, &StyleValue::Number(1.0))
            .unwrap();
        item.set_dynamic(StyleId::FlexBasis, &StyleValue::Number(0.0))
            .unwrap();
        let ops = [
            Op::CreateView {
                id: 1,
                node_type: NodeType::View,
            },
            Op::SetStyle {
                id: 1,
                patch: Box::new(row),
            },
            Op::CreateView {
                id: 2,
                node_type: NodeType::Text,
            },
            Op::SetStyle {
                id: 2,
                patch: Box::new(item),
            },
            Op::SetProp {
                id: 2,
                prop: PropId::Text,
                value: "word".into(),
            },
            Op::SetChildren {
                id: 1,
                children: vec![2],
            },
            Op::AttachRoot { id: 1 },
        ];
        k.apply(0, 1, &ops).unwrap();
        k.compute_layout(1, Offer::definite(400.0, 400.0)).unwrap();
        assert_eq!(*offers.borrow(), [AxisOffer::MinContent]);
    }

    /// A label centred in a column, as wide as its one line: the definite
    /// widths it is laid out at are answered by its max-content measurement.
    #[test]
    fn a_width_its_max_content_lines_fit_is_not_measured() {
        let offers = Rc::new(RefCell::new(vec![]));
        let mut k = Kernel::new(Box::new(Offers(offers.clone())));
        let mut column = StyleProps::default();
        for (row, value) in [
            (StyleId::Display, StyleValue::Text("flex".into())),
            (StyleId::FlexDirection, StyleValue::Text("column".into())),
            (StyleId::AlignItems, StyleValue::Text("center".into())),
            (StyleId::Width, StyleValue::Number(200.0)),
        ] {
            column.set_dynamic(row, &value).unwrap();
        }
        let ops = [
            Op::CreateView {
                id: 1,
                node_type: NodeType::View,
            },
            Op::SetStyle {
                id: 1,
                patch: Box::new(column),
            },
            Op::CreateView {
                id: 2,
                node_type: NodeType::Text,
            },
            Op::SetProp {
                id: 2,
                prop: PropId::Text,
                value: "label".into(),
            },
            Op::SetChildren {
                id: 1,
                children: vec![2],
            },
            Op::AttachRoot { id: 1 },
        ];
        k.apply(0, 1, &ops).unwrap();
        k.compute_layout(1, Offer::definite(400.0, 400.0)).unwrap();
        let offers = offers.borrow();
        assert!(offers.contains(&AxisOffer::MaxContent));
        assert!(
            !offers.iter().any(|o| matches!(o, AxisOffer::Definite(_))),
            "{offers:?}"
        );
    }
}
