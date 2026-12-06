//! The element resize event, ResizeObserver's: `resize=action` on an
//! element hears its content box after layout, at first and whenever its
//! size changes (x2apps backlog: decided, routed by value; `resize="none"`
//! stays CSS's property). The web's hosts observe with the browser's
//! `ResizeObserver`; a native host lays out, asks [`Runner::resize_due`]
//! what changed, notes and dispatches each, lays out again, and repeats as
//! the browser's loop does (Resize Observer 1 §3.4.1): each round only nodes
//! deeper than the shallowest one the last round delivered to, so a handler
//! that keeps resizing its own node or an ancestor cannot spin. What that
//! rule leaves is delivered after the next layout, and said in the log as
//! the browser says it ([`Runner::resize_settled`]).

use super::Runner;
use crate::DataSource;
use exact_kernel::{CommitReceipt, NodeKey, ViewId, MAX_DEPTH};
use exact_plan::Value;

/// ResizeObserverEntry's `contentRect`, DOM's `DOMRectReadOnly`: the content
/// box, its place the padding's left and top (its offset in the padding
/// box), in CSS px.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResizeRect {
    /// The padding's left (`contentRect.x`).
    pub x: f64,
    /// The padding's top (`contentRect.y`).
    pub y: f64,
    /// The content box's width.
    pub width: f64,
    /// The content box's height.
    pub height: f64,
}

/// The browser's words for what the depth rule left (`ResizeObserver loop
/// completed with undelivered notifications`).
pub const UNDELIVERED: &str =
    "resize: ResizeObserver loop completed with undelivered notifications";

impl ResizeRect {
    /// The `DOMRectReadOnly` record, its fields in the compiler's order:
    /// x, y, width, height, top, right, bottom, left.
    pub fn value(self) -> Value {
        let ResizeRect {
            x,
            y,
            width,
            height,
        } = self;
        Value::record(
            [x, y, width, height, y, x + width, y + height, x]
                .map(Value::Number)
                .to_vec(),
        )
    }

    /// Host kind 39's payload: `x,y,width,height`, finite, the size not
    /// negative.
    pub fn parse(payload: &str) -> Option<ResizeRect> {
        let mut n = payload
            .split(',')
            .map(|p| exact_num::parse_f64(p.trim()).ok());
        let rect = ResizeRect {
            x: n.next()??,
            y: n.next()??,
            width: n.next()??,
            height: n.next()??,
        };
        let finite = [rect.x, rect.y, rect.width, rect.height]
            .iter()
            .all(|v| v.is_finite());
        (n.next().is_none() && finite && rect.width >= 0.0 && rect.height >= 0.0).then_some(rect)
    }
}

impl<D: DataSource> Runner<D> {
    /// An instance can mount onto a kernel view already supplied at boot.
    /// Resolve its subscription after the commit so it tracks the live generation.
    pub(super) fn update_resize_observations(&mut self, receipt: &CommitReceipt) {
        let mounted = std::mem::take(&mut self.ids.resize_mounts);
        if !self.sites.has_resize_handlers() || self.kernel.is_detached() {
            return;
        }
        let arena = self.kernel.arena();
        let observations = &mut self.resize_observations;
        for &key in &receipt.destroyed {
            observations.remove(key);
        }
        for view in mounted {
            // A mount can have gone away in a later phase of this commit.
            if let Some(key) = arena.key_of(view) {
                observations.insert(key, None);
            }
        }
        if !receipt.destroyed.is_empty() {
            observations.compact();
        }
    }

    /// The nodes with a `resize` handler whose content box, as last laid
    /// out, is not the one last delivered (none yet counts: a node is
    /// observed from its first layout), at `depth` or deeper in the tree
    /// (Resize Observer 1 §3.4.1): `(view, rect, depth)`, shallowest first
    /// and a depth's in mount order.
    /// A node not laid out, or under `display: none`, has an empty box, as
    /// the browser reports one.
    pub fn resize_due(&self, depth: usize) -> Vec<(ViewId, ResizeRect, usize)> {
        self.gather_resizes(depth, || {})
    }

    fn gather_resizes(
        &self,
        depth: usize,
        mut visit: impl FnMut(),
    ) -> Vec<(ViewId, ResizeRect, usize)> {
        let arena = self.kernel.arena();
        let mut due: Vec<_> = self
            .resize_observations
            .iter()
            .inspect(|_| visit())
            .filter_map(|(key, last)| {
                let slot = arena.resolve(key)?;
                let view = arena.local_id(slot);
                let mut d = 0;
                let mut at = slot;
                for _ in 0..MAX_DEPTH {
                    let Some(up) = (!arena.is_root(at)).then(|| arena.parent(at)).flatten() else {
                        break;
                    };
                    d += 1;
                    at = up;
                }
                debug_assert!(arena.is_root(at) || arena.parent(at).is_none());
                if d < depth {
                    return None;
                }
                let rect = self
                    .kernel
                    .laid_out_node(key)
                    .map_or(ResizeRect::default(), |node| {
                        // Published padding already uses the column width
                        // in a multicol container (CSS Multi-column §3.4).
                        let padding = self.kernel.resolved_padding(key).unwrap_or_else(|| {
                            let block = node
                                .parent
                                .filter(|_| !node.is_root)
                                .and_then(|up| self.kernel.node(up))
                                .map_or(node.frame.width, |up| {
                                    exact_kernel::svg::scene::content_box(&self.kernel, &up).2
                                });
                            let env = arena.env_of(key.index);
                            let s = node.style;
                            let [left, right] =
                                node.physical_sides(exact_kernel::style::sides::Pair::Padding);
                            (
                                left.at_basis(&env, block),
                                s.padding_top.at_basis(&env, block),
                                right.at_basis(&env, block),
                                s.padding_bottom.at_basis(&env, block),
                            )
                        });
                        content_rect(&node, padding, self.stitched(key))
                    });
                (*last != Some(rect)).then_some((view, rect, d))
            })
            .collect();
        // View IDs keep mount order through keyed moves.
        due.sort_unstable_by_key(|(view, _, d)| (*d, *view));
        due
    }

    /// Note `rect` as delivered to `view`, before the host dispatches
    /// `Event::Resize(rect)` to it: the next [`Runner::resize_due`] leaves
    /// it out until its box changes again. Return false when the view has
    /// no live subscription, so the host skips its event.
    pub fn resize_delivered(&mut self, view: ViewId, rect: ResizeRect) -> bool {
        let Some(last) = self
            .kernel
            .arena()
            .key_of(view)
            .and_then(|key| self.resize_observations.get_mut(key))
        else {
            return false;
        };
        *last = Some(rect);
        true
    }

    /// A box that straddles columns, as the browser sizes it (LLP 1093 D11):
    /// one column wide, and as tall as its fragments end to end — Chrome's
    /// stitched size, which `ResizeObserver` reports and the reader pages by
    /// — never its union frame, which is `frame()`'s. A multi-column `text`'s
    /// fragments are its own columns, so it keeps its box.
    fn stitched(&self, key: NodeKey) -> Option<(f32, f32)> {
        let fragments = self.kernel.fragments(key)?;
        let first = fragments.first()?;
        self.kernel.columns(key).is_none().then(|| {
            let height = fragments.iter().map(|f| f.height).sum();
            (first.width, height)
        })
    }

    /// After a host's last round, return whether the depth rule left a node
    /// undelivered and log it as the browser does. The next layout delivers it.
    pub fn resize_settled(&mut self) -> bool {
        let pending = !self.resize_due(0).is_empty();
        if pending {
            self.log(UNDELIVERED);
        }
        pending
    }
}

/// ResizeObserver's `contentRect` of `node`: `x` and `y` are the
/// used padding's left and top — the border is outside the padding box the
/// rect is placed in — and the size the border box less padding and border.
/// `stitched` is a fragmented box's border box ([`Runner::stitched`]).
fn content_rect(
    node: &exact_kernel::NodeRef<'_>,
    (left, top, right, bottom): (f32, f32, f32, f32),
    stitched: Option<(f32, f32)>,
) -> ResizeRect {
    use exact_kernel::BorderStyle;
    let s = node.style;
    let border = |w: f32, style: BorderStyle| match style {
        BorderStyle::None | BorderStyle::Hidden => 0.0,
        _ => w,
    };
    let (frame_width, frame_height) = stitched.unwrap_or((node.frame.width, node.frame.height));
    let field = node.field_content_rect();
    let width = frame_width
        - left
        - right
        - border(s.border_width_left, s.border_style_left)
        - border(s.border_width_right, s.border_style_right);
    let height = frame_height
        - top
        - bottom
        - border(s.border_width_top, s.border_style_top)
        - border(s.border_width_bottom, s.border_style_bottom);
    ResizeRect {
        x: left.into(),
        y: top.into(),
        width: field.map_or(width.max(0.0), |rect| rect.width).into(),
        height: field.map_or(height.max(0.0), |rect| rect.height).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{ResizeRect, Runner};
    use crate::instance::count_allocations;
    use crate::runner::observations::COMPACT_FLOOR;
    use exact_kernel::{Kernel, NodeType, Offer, Op};
    use exact_plan::Value;

    fn boot(source: &str) -> Runner<()> {
        let plan = contract::compile(source).unwrap();
        let mut r =
            Runner::boot(plan, (), Kernel::with_monospace(), Default::default(), "/").unwrap();
        layout(&mut r);
        r
    }

    fn layout(r: &mut Runner<()>) {
        let root = r.kernel().roots()[0];
        r.kernel_mut()
            .compute_layout(root, Offer::definite(400.0, 1000.0))
            .unwrap();
    }

    #[test]
    fn resize_round_visits_only_handlers_in_mount_order() {
        let mut r = boot(
            r#"component App
  state extra = 0
  action addExtra
    extra = 400
  action note(w: number, h: number)
    let _ = w + h
  view
    column
      for i in range(40) key=i
        box width=20 height=(i + 1) flex-shrink=0 resize=note
      for j in range(extra) key=j
        box height=1 flex-shrink=0
"#,
        );
        let gather = |r: &Runner<()>| {
            let mut visits = 0;
            let due = r.gather_resizes(0, || visits += 1);
            (due, visits)
        };
        let (initial, initial_visits) = gather(&r);
        assert_eq!(initial.len(), 40);
        for (i, (_, rect, _)) in initial.iter().enumerate() {
            assert_eq!(rect.height, (i + 1) as f64);
        }

        let before = r.kernel().live_count();
        r.act("addExtra", vec![]).unwrap();
        layout(&mut r);
        assert_eq!(r.kernel().live_count() - before, 400);
        let (due, visits) = gather(&r);
        assert_eq!(due, initial);
        assert_eq!((initial_visits, visits), (40, 40));
        for (view, rect, _) in due {
            assert!(r.resize_delivered(view, rect));
        }
        assert_eq!(gather(&r), (vec![], 40));
        assert!(!r.resize_delivered(r.kernel().roots()[0], ResizeRect::default()));
    }

    #[test]
    fn resize_round_does_not_visit_ordinary_descendants() {
        let mut r = boot(
            r#"component App
  state count = 0
  action fill
    count = 400
  action note(w: number, h: number)
    let _ = w + h
  view
    column width=400 height=1000 resize=note
      for i in range(count) key=i
        box height=1
"#,
        );
        let initial = r.resize_due(0);
        assert_eq!(initial.len(), 1);
        let (view, rect, depth) = initial[0];
        assert_eq!(depth, 0);
        assert!(r.resize_delivered(view, rect));
        let (due_before, allocations_before) = count_allocations(|| r.resize_due(0));

        r.act("fill", vec![]).unwrap();
        layout(&mut r);
        assert_eq!(r.kernel().live_count(), 401);
        let (due_after, allocations_after) = count_allocations(|| r.resize_due(0));

        assert!(due_before.is_empty() && due_after.is_empty());
        assert_eq!([allocations_before, allocations_after], [0, 0]);
    }

    #[test]
    fn resize_round_reads_published_padding_without_visiting_radio_buttons() {
        const CHILD: &str = "EXACT_RESIZE_NEUTRAL_CHILD";
        // The metric column belongs to the process.
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "runner::resize::tests::resize_round_reads_published_padding_without_visiting_radio_buttons",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        use exact_kernel::style::metrics::{set_column, Column};
        set_column(Column::Neutral);
        let mut r = boot(
            r#"component App
  state count = 0
  action fill
    count = 400
  action pick
    let _ = count
  action note(w: number, h: number)
    let _ = w + h
  view
    row role="radiogroup" width=400 height=1000 box-sizing="border-box" padding-left="10%" resize=note
      for i in range(count) key=i
        button role="radio" aria-checked=(i == 0) press=pick
          text "Option"
"#,
        );
        let initial = r.resize_due(0);
        assert_eq!(initial.len(), 1);
        let (view, rect, depth) = initial[0];
        assert_eq!(
            (rect.x, rect.width, rect.height, depth),
            (40.0, 360.0, 1000.0, 0)
        );
        assert!(r.resize_delivered(view, rect));
        let (before, allocations_before) = count_allocations(|| r.resize_due(0));

        r.act("fill", vec![]).unwrap();
        layout(&mut r);
        let arena = r.kernel().arena();
        assert_eq!(arena.children(arena.key_of(view).unwrap().index).len(), 400);
        for (resized, rect, depth) in r.resize_due(0) {
            assert_eq!((resized, depth), (view, 0));
            assert!(r.resize_delivered(resized, rect));
        }
        let (after, allocations_after) = count_allocations(|| r.resize_due(0));

        assert!(before.is_empty() && after.is_empty());
        assert_eq!([allocations_before, allocations_after], [0, 0]);
    }

    #[test]
    fn resize_observes_an_instance_mount_on_an_existing_kernel_view() {
        let mut kernel = Kernel::with_monospace();
        let receipt = kernel
            .apply(
                0,
                1,
                &[Op::CreateView {
                    id: 1,
                    node_type: NodeType::View,
                }],
            )
            .unwrap();
        let key = receipt.created[0];
        let plan = contract::compile(
            r#"component App
  action note(w: number, h: number)
    let _ = w + h
  view
    column width=40 height=50 resize=note
"#,
        )
        .unwrap();
        let mut r = Runner::boot(plan, (), kernel, Default::default(), "/").unwrap();
        layout(&mut r);
        assert_eq!(r.kernel().arena().key_of(1), Some(key));
        let initial = r.resize_due(0);
        assert_eq!(initial.len(), 1);
        let (view, rect, depth) = initial[0];
        assert_eq!((view, depth), (1, 0));
        assert_eq!((rect.width, rect.height), (40.0, 50.0));
        assert!(r.resize_delivered(view, rect));
        assert!(r.resize_due(0).is_empty());
    }

    #[test]
    fn resize_observations_compact_and_forget_removed_generations() {
        let mut r = boot(
            r#"component App
  state count = 0
  action setCount(n: number)
    count = n
  action note(w: number, h: number)
    let _ = w + h
  view
    column
      box width=20 height=5 resize=note
      column
        for i in range(count) key=i
          box width=20 height=5 resize=note
      for j in range(400) key=j
        box height=1
"#,
        );
        let set_count = |r: &mut Runner<()>, count| {
            r.act("setCount", vec![Value::Number(count)]).unwrap();
            layout(r);
        };
        set_count(&mut r, 128.0);
        let initial = r.resize_due(0);
        assert_eq!(initial.len(), 129);
        assert!(initial[0].2 < initial[1].2);
        for &(view, rect, _) in &initial {
            assert!(r.resize_delivered(view, rect));
        }
        assert!(r.resize_due(0).is_empty());
        assert!(r.resize_observations.capacity() >= 129);
        let old_keys: Vec<_> = initial[1..]
            .iter()
            .map(|&(view, _, _)| r.kernel().arena().key_of(view).unwrap())
            .collect();

        let remembered = r.ids.remembered();
        set_count(&mut r, 0.0);
        assert_eq!(r.ids.remembered(), remembered);
        assert_eq!(r.resize_observations.len(), 1);
        assert!(r.resize_observations.capacity() <= COMPACT_FLOOR);
        let (stale, rect, _) = initial[1];
        assert!(!r.resize_delivered(stale, rect));
        assert!(r.resize_due(0).is_empty());

        set_count(&mut r, 1.0);
        let due = r.resize_due(0);
        assert_eq!(due.len(), 1);
        let (view, rect, _) = due[0];
        let key = r.kernel().arena().key_of(view).unwrap();
        assert!(old_keys
            .iter()
            .any(|old| old.index == key.index && old.generation != key.generation));
        assert_eq!(rect, initial[1].1);
        assert!(r.resize_delivered(view, rect));
        assert!(r.resize_due(0).is_empty());
    }

    #[test]
    fn a_payload_is_four_finite_numbers_and_a_size_not_negative() {
        assert_eq!(
            ResizeRect::parse("4,2,100,50.5"),
            Some(ResizeRect {
                x: 4.0,
                y: 2.0,
                width: 100.0,
                height: 50.5
            })
        );
        for refused in ["", "1,2,3", "1,2,3,4,5", "0,0,-1,4", "0,0,NaN,1", "a,0,1,1"] {
            assert_eq!(ResizeRect::parse(refused), None, "{refused}");
        }
    }
}
