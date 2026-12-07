//! Viewport-relative `translate` and `:active translate` the kernel restated
//! outside a commit (LLP 1001 §1, LLP 1008 §1).
use super::*;
use exact_kernel::StyleId::PressTranslate;

impl<D: DataSource> Host<D> {
    /// Each restated `Translate` into the engine as the view change's target,
    /// and each restated `PressTranslate` into its view's style.
    pub(super) fn restate_translation(&mut self, batch: &mut Batch) {
        let restated = self.runner.kernel_mut().take_restated();
        if restated.is_empty() {
            return;
        }
        let _roles = self.runner.bind_roles(); // Its own (LLP 1121 stage 5).
        let mut sync = self.runner.kernel().motion_sync_restated(&restated);
        sync.changes
            .retain(|c| self.engine.target(c.node, c.property) != Some(c.value));
        if !sync.changes.is_empty() {
            let first = self.before_first_frame();
            let applied = sync.apply_restated(&mut self.engine, first);
            debug_assert!(applied.is_ok(), "kernel rows are always valid engine input");
            if let Some(motion) = self.turn.motion {
                (motion.commit)(self, &sync);
            }
            for c in &sync.changes {
                if let Some(&view) = self.keys.get(&node_key(c.node)) {
                    self.svg.element(self.runner.kernel(), view);
                }
            }
        }
        for (key, rows) in restated {
            let Some(&view) = self.keys.get(&key).filter(|_| rows.has(PressTranslate)) else {
                continue;
            };
            // As a commit that touched it: the whole dictionary now, and in
            // `present` its own paint over that, after its ancestors' as the
            // engine's frame orders a touched node's. `update` leaves a view
            // a native region protects as it is, and so does `present`.
            self.update(view, batch);
            if !self.native_protected_id(view) && self.mirror.contains_key(&view) {
                self.presence.press_paint.push(view);
            }
        }
        self.emit_paragraphs(batch);
    }

    /// The views `restate_translation` re-sent, back to the paint they show
    /// over the rows the re-send gave them. A view the engine's frame paints is
    /// left to that pass. One with no `color` of its own that inherits a
    /// `color` an ancestor shows (a filled `forwards` animation) is restyled
    /// here with it over its own paint, as the ancestor's walk styles it. Any
    /// other view with paint or a `color` animation of its own joins the pass
    /// alone, without the walk, since its descendants were not re-sent; the
    /// pass stays in node order, so it paints after an ancestor's walk, as
    /// after a commit that touched it.
    pub(super) fn merge_press_paint(
        &mut self,
        colored: &mut Vec<(u64, ViewId, bool)>,
        batch: &mut Batch,
    ) {
        let pressed = std::mem::take(&mut self.presence.press_paint);
        if pressed.is_empty() {
            return;
        }
        let mut seen: IdSet<ViewId> = colored.iter().map(|e| e.1).collect();
        let framed = colored.len();
        for v in pressed {
            if !seen.insert(v) {
                continue;
            }
            let kernel = self.runner.kernel();
            let Some(node) = kernel.node(v) else {
                continue;
            };
            let n = motion_node(node.key);
            let shown = self.shown_paint(n);
            let z = exact_motion::Value::ZERO;
            let own = self.engine.animated(n, Property::Color, z).is_some()
                || shown.get(Property::Color).is_some();
            let source = node.source_of(exact_kernel::StyleId::TextColor);
            let inherited = (source.filter(|&s| !own && s != v))
                .and_then(|s| kernel.node(s))
                .and_then(|s| self.shown_paint(motion_node(s.key)).get(Property::Color));
            if let Some(color) = inherited {
                let style = self.inherited_style(&node, Some(color));
                self.restyle_painted(v, style, batch);
            } else if (own || shown.moving()) && !self.svg.touch(kernel, v) {
                colored.push((n, v, false));
            }
        }
        if colored.len() > framed {
            colored.sort_unstable_by_key(|e| e.0);
        }
    }
}
