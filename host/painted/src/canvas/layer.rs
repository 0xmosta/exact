//! The recorder's layers (`crate::host::lower`): a node its reader animates
//! is drawn by reference (`LAYER_REF`) from its row, its drawing sent apart
//! (`LAYER_SET`) only when it changes, with the transform, pivot and base
//! values the reader moves it from. A layer no kept row or frame draws any
//! more is freed (`LAYER_FREE`); its keyframes (`TRACKS`) come from the host
//! after the paint.
use super::{Recorder, ViewId, NATIVE, RESTORE};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use tiny_skia::Transform;

/// `[29, id]`: draw layer `id` here (its reader's node, recorded from the
/// last `LAYER_SET`).
pub(super) const LAYER_REF: u32 = 29;
/// `[30, id, len, m0..m5, px, py, tx, ty, scaleX, rotate, opacity, r, dash, scaleY,
/// at, ops…]`: a layer's matrix (points → the stream's pixels), its pivot and
/// base values in points before the matrix (`dash`: path units per dash
/// offset unit), where its drawing's dash phase is (a word index into the
/// ops, or `u32::MAX`), then its drawing.
pub(super) const LAYER_SET: u32 = 30;
pub(super) const HEADER_WORDS: usize = 17;
/// `[31, id, len, words…]`: a layer's keyframes (`Host::layer_tracks`);
/// none: it shows its base values.
pub(crate) const TRACKS: u32 = 31;
/// `[32, id]`: layer `id` is gone.
pub(super) const LAYER_FREE: u32 = 32;
/// `[33, lo, hi]`: the monotonic clock's nanoseconds at the host's zero, so
/// the reader samples tracks on the engine's clock.
pub(crate) const CLOCK: u32 = 33;

/// Inputs to the scalar tracks sent to the Android layer player. CSS permits implicit
/// keyframes at the underlying value and percentages of the current transform box.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Basis {
    pub(super) base: [f32; 8],
    pub(super) reference: (f32, f32),
}

thread_local! {
    /// The layers alive after the last finished recording: id, node, base.
    pub(crate) static ALIVE: RefCell<Vec<(u32, u64, Basis)>> = const { RefCell::new(Vec::new()) };
}

/// The recorder's layer state.
#[derive(Default)]
pub(super) struct Layers {
    ids: HashMap<u64, u32>,
    info: HashMap<u32, (u64, Basis)>,
    next: u32,
    /// Each layer's header and drawing as last sent.
    sent: HashMap<u32, Vec<u32>>,
    /// Layers recording, innermost last.
    open: Vec<Open>,
    /// `LAYER_SET`s to write after the row (or the outermost layer).
    pub(super) sets: Vec<u32>,
    /// The layers each kept row draws, those the recording row draws, and
    /// those drawn outside rows this frame.
    rows: HashMap<u32, Vec<u32>>,
    row: Vec<u32>,
    frame: Vec<u32>,
}

struct Open {
    id: u32,
    dash: Option<u32>,
    /// Opened inside a row. One opened outside may draw a row, whose body
    /// leaves the layer's ops once the row is kept.
    in_row: bool,
    header: Vec<u32>,
    ops: Vec<u32>,
    matrix: Option<[f32; 6]>,
    emitted: Vec<bool>,
}

impl Layers {
    pub(super) fn names_native(&self, mut ops: &[u32], id: ViewId) -> bool {
        while let Some(next) = super::stream::end(ops, 0) {
            match ops[0] {
                NATIVE if ops[1] == id => return true,
                LAYER_REF
                    if self
                        .sent
                        .get(&ops[1])
                        .is_some_and(|layer| self.names_native(&layer[HEADER_WORDS..], id)) =>
                {
                    return true
                }
                _ => {}
            }
            ops = &ops[next..];
        }
        false
    }

    pub(super) fn shared_ancestors(&self) -> Vec<u32> {
        self.open.iter().map(|layer| layer.id).collect()
    }

    /// How many clips were open around the innermost recording layer (none
    /// outside a layer): the clips its reader moves it past.
    pub(super) fn clips_outside(&self) -> usize {
        self.open.last().map_or(0, |o| o.emitted.len())
    }

    pub(super) fn needs_world(&self) -> bool {
        self.sent
            .values()
            .any(|ops| super::stream::needs_world(&ops[HEADER_WORDS..]))
    }

    pub(super) fn unlayered(&self) -> bool {
        self.open.is_empty()
    }

    /// A new frame: nothing open, nothing drawn outside rows yet.
    pub(super) fn begin(&mut self) {
        self.open.clear();
        self.sets.clear();
        self.frame.clear();
        self.row.clear();
    }

    /// The recording row ended as kept row `id`.
    pub(super) fn row_end(&mut self, id: u32) {
        self.rows.insert(id, std::mem::take(&mut self.row));
    }

    /// Row `id` is drawn this frame: its layers are alive while the reader
    /// draws it, which it does until the next stream even when the row is
    /// freed in this one (a row the painter could not keep: one with a
    /// hosted field or a caret is recorded again at every paint and freed
    /// at its end). Counted by the row's freeing alone, such a row's layers
    /// were freed in the stream that set them, and got no tracks.
    pub(super) fn row_drawn(&mut self, id: u32) {
        if let Some(layers) = self.rows.get(&id) {
            self.frame.extend(layers);
        }
    }

    /// Kept row `id` is gone.
    pub(super) fn row_free(&mut self, id: u32) {
        self.rows.remove(&id);
    }

    /// The innermost open layer is recorded again by its reader in a colour
    /// transition's colours.
    pub(super) fn note_recolored(&mut self) {
        if let Some(open) = self.open.last_mut() {
            open.dash.get_or_insert(RECOLORED);
        }
    }

    /// A dash phase is written at `at` (an index into the recording ops):
    /// the innermost open layer's first is the one its reader moves, unless
    /// it is in a row that layer draws (`in_row`, the layer opened outside
    /// one), which is not in the layer's ops once kept.
    pub(super) fn note_dash(&mut self, at: usize, in_row: bool) {
        if let Some(open) = self.open.last_mut().filter(|o| o.in_row || !in_row) {
            open.dash.get_or_insert(at as u32);
        }
    }
}

/// In a `LAYER_SET`'s dash word: no dash, and the reader keeps the drawing
/// to record it again in a transition's colours (`crate::host::lower`).
pub(super) const RECOLORED: u32 = u32::MAX - 1;

impl Recorder {
    /// Open layer `key` (see [`crate::paint::Backend::layer_begin`]).
    pub(super) fn layer_open(
        &mut self,
        key: u64,
        ts: Transform,
        pivot: (f32, f32),
        reference: (f32, f32),
        base: [f32; 8],
    ) {
        // The clips around the layer stay where they are while the reader
        // moves it: written before it, never in its drawing, where the
        // first drawing that needs them would put them (a clipped spinner
        // turned its container's clip with it). Written whole, not as the
        // drawing's bounds need: the layer moves past them.
        if !self.clips.is_empty() {
            self.materialize(self.clips.len() - 1);
        }
        let l = &mut self.layers;
        let id = *l.ids.entry(key).or_insert_with(|| {
            l.next += 1;
            l.next
        });
        l.info.insert(id, (key, Basis { base, reference }));
        let in_row = self.row.is_some();
        if in_row {
            l.row.push(id);
        } else {
            l.frame.push(id);
        }
        self.ops.extend([LAYER_REF, id]);
        let s = self.scale;
        let m = [
            ts.sx * s,
            ts.ky * s,
            ts.kx * s,
            ts.sy * s,
            (ts.tx - self.origin.0) * s,
            (ts.ty - self.origin.1) * s,
        ];
        let header = m
            .into_iter()
            .chain([pivot.0, pivot.1])
            .chain(base)
            .map(f32::to_bits)
            .collect();
        let emitted = self.clips.iter().map(|c| c.emitted()).collect();
        let ops = std::mem::take(&mut self.ops);
        let matrix = self.matrix.take();
        self.layers.open.push(Open {
            id,
            dash: None,
            in_row,
            header,
            ops,
            matrix,
            emitted,
        });
    }

    /// Close the innermost open layer.
    pub(super) fn layer_close(&mut self) {
        let Some(Open {
            id,
            dash,
            header,
            ops,
            matrix,
            emitted,
            ..
        }) = self.layers.open.pop()
        else {
            return;
        };
        // Clips the drawing wrote close inside the layer: outside, pending again.
        for i in (0..self.clips.len()).rev() {
            if self.clips[i].emitted() && !emitted.get(i).copied().unwrap_or(false) {
                self.ops.push(RESTORE);
                self.clips[i].reopen();
            }
        }
        let body = std::mem::replace(&mut self.ops, ops);
        self.matrix = matrix;
        let mut full = header;
        full.push(dash.unwrap_or(u32::MAX));
        full.extend(body);
        let l = &mut self.layers;
        if l.sent.get(&id) != Some(&full) {
            l.sets.extend([LAYER_SET, id, full.len() as u32]);
            l.sets.extend(&full);
            l.sent.insert(id, full);
        }
        // Outside rows and other layers, the drawing follows at once.
        if self.row.is_none() && l.open.is_empty() {
            let sets = std::mem::take(&mut l.sets);
            self.ops.extend(sets);
        }
    }

    /// At the frame's end: free layers nothing draws, and publish the rest.
    pub(super) fn layers_finish(&mut self) {
        let l = &mut self.layers;
        let alive: HashSet<u32> = l.rows.values().flatten().chain(&l.frame).copied().collect();
        let dead: Vec<u32> = l
            .info
            .keys()
            .filter(|id| !alive.contains(id))
            .copied()
            .collect();
        for id in dead {
            if let Some((key, _)) = l.info.remove(&id) {
                l.ids.remove(&key);
            }
            l.sent.remove(&id);
            self.ops.extend([LAYER_FREE, id]);
        }
        let list = l
            .info
            .iter()
            .map(|(id, (key, base))| (*id, *key, *base))
            .collect();
        ALIVE.with(|a| *a.borrow_mut() = list);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{stream::end, Recorder, Shape, FINISHED};
    use super::*;
    use crate::paint::Backend;

    /// One frame: a row drawing a layer (kept, or freed at the frame's end
    /// as a row with a hosted field is); the stream's layer ops and the
    /// layers alive after it.
    fn frame(r: &mut Recorder, keep: bool) -> (Vec<u32>, Vec<u32>) {
        r.begin(400.0, 400.0, 1.0);
        r.row_begin(7, (0.0, 0.0), None);
        assert!(r.layer_begin(
            42,
            Transform::identity(),
            (10.0, 10.0),
            (0., 0.),
            [0., 0., 1., 0., 1., 0., 0., 1.]
        ));
        r.fill(
            &Shape::rect((0.0, 0.0, 20.0, 20.0)),
            [255, 0, 0, 255],
            Transform::identity(),
        );
        r.layer_end();
        let row = r.row_end((0.0, 0.0, 20.0, 20.0));
        r.row_draw(row, (0.0, 0.0), (0.0, 0.0, 20.0, 20.0));
        if !keep {
            r.row_free(row);
        }
        let _ = r.finish();
        let ops = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
        let mut layers = Vec::new();
        let mut at = 0;
        while at < ops.len() {
            if matches!(ops[at], LAYER_SET | LAYER_FREE) {
                layers.push(ops[at]);
            }
            at = end(&ops, at).unwrap();
        }
        let alive = ALIVE.with(|a| a.borrow().iter().map(|l| l.0).collect());
        (layers, alive)
    }

    /// A layer in a row the painter cannot keep stays alive while the
    /// reader draws that row: it gets its tracks, and it is not freed in the
    /// stream that sets it (issue #83's spinner beside hosted fields).
    #[test]
    fn a_layer_in_a_row_freed_after_its_frame_lives_while_the_row_is_drawn() {
        for keep in [true, false] {
            let mut r = Recorder::new();
            let (ops, alive) = frame(&mut r, keep);
            assert_eq!(ops, [LAYER_SET], "kept: {keep}");
            assert_eq!(alive.len(), 1, "kept: {keep}");
            // Recorded again the next frame: the same layer, not set again.
            let (ops, again) = frame(&mut r, keep);
            assert_eq!((ops, again), (vec![], alive), "kept: {keep}");
        }
    }

    #[test]
    fn android_draws_the_recorded_layer() {
        let mut r = Recorder::new();
        r.begin(64., 64., 1.);
        let ts = Transform::identity();
        assert!(r.layer_begin(1, ts, (0., 0.), (0., 0.), [0., 0., 1., 0., 1., 0., 0., 1.]));
        r.fill(&Shape::rect((8., 8., 16., 16.)), [255, 0, 0, 255], ts);
        r.layer_end();
        assert!(!super::super::stream::needs_world(&r.ops));
        assert!(!r.layers.needs_world());
        let bytes: Vec<_> = r.ops.iter().flat_map(|word| word.to_le_bytes()).collect();
        assert_eq!(
            bytes,
            include_bytes!("../../../android/canvas/src/test/resources/red-layer.ops")
        );
        r.begin(64., 64., 1.);
        assert!(r.layer_begin(1, ts, (0., 0.), (0., 0.), [0., 0., 1., 0., 1., 0., 0., 1.]));
        r.ops.extend([super::super::shared::DRAW, 1, 0]);
        r.layer_end();
        assert!(super::super::stream::needs_world(&r.ops));
        assert!(r.layers.needs_world());
    }

    #[test]
    fn android_plays_the_recorded_layer_tracks() {
        use crate::presenter::{PainterChoice, Presenter};
        use exact_motion::Property;
        use exact_runner::Event;

        let source = r##"component App
  state squashed = false
  action squash
    squashed = true
  view
    column
      box testId="squash" press=squash width=8 height=8
      box width=32 height=16 margin=8 background-color="#0000ff" scale=(squashed ? "1 0.5" : "2 2") transition="scale 1s linear"
"##;
        let (mut p, error) = Presenter::boot_with(
            &crate::test_plan(source),
            (),
            (64., 64.),
            1.,
            std::path::PathBuf::new(),
            PainterChoice::Canvas,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        p.host_mut().lowering = true;
        p.host_mut()
            .engine
            .set_lowered_properties(&[Property::Scale]);
        let key = p.host().kernel().find_by_test_id("squash")[0];
        let id = p.host().kernel().node_by_key(key).unwrap().id;
        assert!(p.host_mut().dispatch_at(id, Event::Press, 0.).is_none());
        p.after_commit();
        p.frame();
        let mut ops = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
        super::super::tracks::Tracks::default().send(&p, 0, &mut ops);
        let (mut base, mut tracks) = (None, Vec::new());
        let mut at = 0;
        while at < ops.len() {
            let next = end(&ops, at).unwrap();
            let word = |k: usize| f32::from_bits(ops[at + 3 + k]);
            match ops[at] {
                LAYER_SET => base = Some((word(10), word(15), ops[at + 2 + HEADER_WORDS])),
                // A track here is 21 words: its property, then its first
                // and last values at words 16 and 19.
                TRACKS => tracks.extend(
                    ops[at + 3..next]
                        .chunks(21)
                        .map(|t| (t[0], f32::from_bits(t[16]), f32::from_bits(t[19]))),
                ),
                _ => {}
            }
            at = next;
        }
        assert_eq!(base, Some((1., 0.5, u32::MAX)));
        assert_eq!(tracks, [(3, 2., 1.), (17, 2., 0.5)]);
        let bytes: Vec<_> = ops.iter().flat_map(|word| word.to_le_bytes()).collect();
        assert_eq!(
            bytes,
            include_bytes!("../../../android/canvas/src/test/resources/scaled-layer.ops")
        );
    }

    #[test]
    fn native_views_are_kept_inside_their_animated_ancestors() {
        use crate::presenter::{PainterChoice, Presenter};
        use exact_kernel::motion::motion_node;
        use exact_motion::Property;
        use exact_runner::Event;

        let source = r#"keyframes rise
  from opacity=0 translate="0px 12px"
  to opacity=1 translate="0px 0px"

component App
  state shown = false
  state color = "red"
  action show
    shown = true
  action change
    color = "blue"
  view
    column
      button "Show" testId="show" press=show
      button "Change" testId="change" press=change
      if shown
        column testId="ancestor" animation="rise 300ms linear both"
          test-view testId="native" width=40 height=20 shade=color
"#;
        let (mut p, error) = Presenter::boot_with(
            &crate::test_plan(source),
            (),
            (200., 200.),
            1.,
            std::path::PathBuf::new(),
            PainterChoice::Canvas,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        p.host_mut().lowering = true;
        p.host_mut()
            .engine
            .set_lowered_properties(&[Property::Opacity, Property::Translate]);
        let tap = |p: &mut Presenter<()>, name: &str, time| {
            let key = p.host().kernel().find_by_test_id(name)[0];
            let id = p.host().kernel().node_by_key(key).unwrap().id;
            assert!(p.host_mut().dispatch_at(id, Event::Press, time).is_none());
            p.after_commit();
        };
        tap(&mut p, "show", 0.);
        let ancestor = p.host().kernel().find_by_test_id("ancestor")[0];
        assert_ne!(p.host().lowered_mask(ancestor), 0);
        p.frame();
        let first = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
        let mut layer = None;
        let mut at = 0;
        while at < first.len() {
            let next = end(&first, at).unwrap();
            if first[at] == LAYER_SET {
                let body = &first[at + 3 + HEADER_WORDS..next];
                let mut i = 0;
                while i < body.len() {
                    if body[i] == super::super::NATIVE {
                        assert_eq!(body[i + 2], crate::paint::NativeKind::Module as u32);
                        layer = Some(first[at + 1]);
                    }
                    i = end(body, i).unwrap();
                }
            }
            at = next;
        }
        let layer = layer.expect("the module view is drawn inside the layer");
        p.frame();
        let retained = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
        let mut at = 0;
        while at < retained.len() {
            assert_ne!(
                retained[at], LAYER_SET,
                "unchanged content is not sent again"
            );
            at = end(&retained, at).unwrap();
        }
        assert!(ALIVE.with(|a| a
            .borrow()
            .iter()
            .any(|(id, key, _)| *id == layer && *key == motion_node(ancestor))));
        tap(&mut p, "change", 1000.);
        p.frame();
        let changed = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
        let mut at = 0;
        let mut updated = false;
        while at < changed.len() {
            updated |= changed[at] == LAYER_SET && changed[at + 1] == layer;
            at = end(&changed, at).unwrap();
        }
        assert!(updated, "changed module props replace the layer's drawing");
    }

    /// The ops a stream draws, rows' bodies in place, and each layer's
    /// drawing apart.
    fn walk(b: &[u32], drawn: &mut Vec<u32>, layers: &mut Vec<Vec<u32>>) {
        use super::super::ROW_BEGIN;
        let mut i = 0;
        while i < b.len() {
            let j = end(b, i).unwrap();
            match b[i] {
                ROW_BEGIN => walk(&b[i + 6..j - 1], drawn, layers),
                LAYER_SET => {
                    let mut body = Vec::new();
                    walk(&b[i + 3 + HEADER_WORDS..j], &mut body, layers);
                    layers.push(body);
                }
                op => drawn.push(op),
            }
            i = j;
        }
    }

    /// Material's indicator (the Material look, so a process of its own) in
    /// a container that clips half of it: the container's clip is written
    /// around the indicator's layer, not inside the drawing the reader
    /// turns, where the clip turned with it and let the clipped half show.
    #[test]
    fn a_spinner_turns_inside_its_containers_clip() {
        use super::super::{clip::CLIP_UNION, CLIP_PATH, CLIP_RRECT, STROKE};
        use crate::presenter::{PainterChoice, Presenter};
        const CHILD: &str = "EXACT_MATERIAL_LOOK_TEST";
        if std::env::var_os(CHILD).is_none() {
            let name = std::thread::current().name().unwrap().to_owned();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        crate::app::show_material_look();
        let (mut p, error) = Presenter::boot_with(
            &crate::test_plan(
                r##"component App
  view
    column padding=10
      box width=20 height=40 overflow="hidden"
        progress aria-label="Loading" width=40 height=40
"##,
            ),
            (),
            (400., 400.),
            1.,
            std::path::PathBuf::new(),
            PainterChoice::Cpu,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        p.brush.replace_backend(Box::new(Recorder::new()));
        p.frame();
        let ops = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
        let (mut drawn, mut layers) = (Vec::new(), Vec::new());
        walk(&ops, &mut drawn, &mut layers);
        let clip = |op: &u32| matches!(*op, CLIP_RRECT | CLIP_PATH | CLIP_UNION);
        let spinner = layers
            .iter()
            .find(|l| l.contains(&STROKE))
            .expect("its layer");
        assert!(
            !spinner.iter().any(clip),
            "the container's clip turns with it"
        );
        let at = drawn.iter().position(|op| *op == LAYER_REF).unwrap();
        assert!(drawn[..at].iter().any(clip), "no clip around it: {drawn:?}");
    }

    /// A reel in its window: a column the reader rolls up through a clip
    /// that shows one row of it. Its rows below the window where it rests are
    /// still recorded in its layer, as the reader brings them into view;
    /// the same drawing outside a layer is culled.
    #[test]
    fn a_layer_keeps_its_drawing_outside_the_clip_around_it() {
        use super::super::{ROW_BEGIN, RRECT};
        let draw = |layered: bool, inner_clip: bool| {
            let mut r = Recorder::new();
            r.begin(400.0, 400.0, 1.0);
            r.push_clip(&Shape::rect((0.0, 0.0, 20.0, 18.0)), Transform::identity());
            if layered {
                assert!(r.layer_begin(
                    42,
                    Transform::identity(),
                    (10.0, 9.0),
                    (0., 0.),
                    [0., 0., 1., 0., 1., 0., 0., 1.]
                ));
            }
            if inner_clip {
                r.push_clip(&Shape::rect((0., 36., 20., 18.)), Transform::identity());
                assert_eq!(r.clipped_out(), !layered);
            }
            for row in 0..10 {
                r.fill(
                    &Shape::rect((0.0, row as f32 * 18.0, 20.0, 18.0)),
                    [255, 0, 0, 255],
                    Transform::identity(),
                );
            }
            if inner_clip {
                r.pop_clip();
            }
            if layered {
                r.layer_end();
            }
            r.pop_clip();
            let _ = r.finish();
            let ops = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
            let (mut drawn, mut layers) = (Vec::new(), Vec::new());
            walk(&ops, &mut drawn, &mut layers);
            assert!(!drawn.contains(&ROW_BEGIN));
            let fills = |ops: &[u32]| ops.iter().filter(|op| **op == RRECT).count();
            (
                fills(&drawn),
                layers.iter().map(|l| fills(l)).sum::<usize>(),
            )
        };
        // Outside a layer: only the window's row.
        assert_eq!(draw(false, false), (1, 0));
        // In a layer: all ten rows, in the layer.
        assert_eq!(draw(true, false), (0, 10));
        assert_eq!(draw(false, true), (0, 0));
        assert_eq!(draw(true, true), (0, 1));
    }

    #[test]
    fn opacity_only_box_layer_emits_identity_transform_base() {
        use crate::presenter::{PainterChoice, Presenter};
        use exact_motion::Property;
        use exact_runner::Event;
        let source = r##"component App
  state faded = false
  action fade
    faded = true
  view
    column
      box testId="fade" press=fade width=8 height=8
      box testId="card" width=80 height=40 translate="40px 12px" scale="2" background-color="#2563eb" opacity=(faded ? 0.3 : 1) transition="opacity 1s linear"
"##;
        let (mut p, error) = Presenter::boot_with(
            &crate::test_plan(source),
            (),
            (200., 200.),
            1.,
            std::path::PathBuf::new(),
            PainterChoice::Canvas,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        p.host_mut().lowering = true;
        p.host_mut().engine.set_lowered_properties(&[
            Property::Opacity,
            Property::Translate,
            Property::Scale,
        ]);
        let fade_key = p.host().kernel().find_by_test_id("fade")[0];
        let fade_id = p.host().kernel().node_by_key(fade_key).unwrap().id;
        assert!(p
            .host_mut()
            .dispatch_at(fade_id, Event::Press, 0.)
            .is_none());
        p.after_commit();
        let card = p.host().kernel().find_by_test_id("card")[0];
        assert_eq!(
            p.host().lowered_mask(card),
            crate::host::lower::LOWER_OPACITY
        );
        p.frame();
        let ops = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
        let mut found = false;
        let mut at = 0;
        while at < ops.len() {
            let next = end(&ops, at).unwrap();
            if ops[at] == LAYER_SET {
                found = true;
                let base: [f32; 8] = std::array::from_fn(|k| f32::from_bits(ops[at + 3 + 8 + k]));
                assert_eq!(base[0], 0.0, "tx must be 0 when transform is baked");
                assert_eq!(base[1], 0.0, "ty must be 0 when transform is baked");
                assert_eq!(base[2], 1.0, "sx must be 1 when transform is baked");
                assert_eq!(base[3], 0.0, "rot must be 0 when transform is baked");
                assert!((base[4] - 0.3).abs() < 1e-5, "opacity base must be 0.3");
                assert_eq!(base[7], 1.0, "sy must be 1 when transform is baked");
            }
            at = next;
        }
        assert!(found, "expected LAYER_SET for lowered opacity card");
    }

    /// Each `LAYER_SET` in `ops`: its base values, dash word and drawing's length.
    fn sets(ops: &[u32]) -> Vec<([f32; 8], u32, usize)> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < ops.len() {
            let next = end(ops, at).unwrap();
            if ops[at] == LAYER_SET {
                let base = std::array::from_fn(|k| f32::from_bits(ops[at + 3 + 8 + k]));
                out.push((
                    base,
                    ops[at + 2 + HEADER_WORDS],
                    next - at - 3 - HEADER_WORDS,
                ));
            }
            at = next;
        }
        out
    }

    /// An opacity layer drawing a row with a dashed stroke: the dash is the
    /// row's, whose body leaves the layer's drawing once the row is kept.
    #[test]
    fn a_dash_in_a_row_a_layer_draws_is_not_the_layers() {
        use crate::paint::{Ink, SvgPaint};
        use exact_kernel::svg::{Path, Seg};
        let path = Path(vec![Seg::Move(0., 10.), Seg::Line(40., 10.)]);
        let paint = SvgPaint {
            path: &path,
            fill: None,
            even_odd: false,
            stroke: Some(Ink::Solid([0, 0, 255, 255])),
            order: [0, 1, 2],
            width: 4.,
            cap: 0,
            join: 0,
            miter: 4.,
            dash: vec![4., 4.],
            phase: 0.,
        };
        let mut r = Recorder::new();
        let mut previous = None;
        // The second frame records the row again unchanged.
        for id in [7, 8] {
            r.begin(400., 400., 1.);
            let base = [0., 0., 1., 0., 0.5, 0., 0., 1.];
            assert!(r.layer_begin(42, Transform::identity(), (0., 0.), (0., 0.), base));
            r.row_begin(id, (0., 0.), previous);
            r.svg_path(&paint, Transform::identity());
            let row = r.row_end((0., 0., 40., 20.));
            r.row_draw(row, (0., 0.), (0., 0., 40., 20.));
            r.layer_end();
            previous = Some(row);
            let _ = r.finish();
            let ops = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
            let dashes: Vec<u32> = sets(&ops).into_iter().map(|s| s.1).collect();
            assert_eq!(dashes, [u32::MAX], "row {id}");
        }
    }

    /// A dashed path playing only its dash offset draws its authored opacity
    /// into its drawing, so the layer's base opacity is 1.
    #[test]
    fn an_svg_layer_without_its_opacity_has_an_opaque_base() {
        use crate::presenter::{PainterChoice, Presenter};
        use exact_motion::Property;
        use exact_runner::Event;
        let source = r##"keyframes draw
  from stroke-dashoffset=100
  to stroke-dashoffset=0
component App
  state shown = false
  action show
    shown = true
  view
    column
      box testId="show" press=show width=8 height=8
      if shown
        svg width=100 height=40
          path testId="line" d="M0 10H100" stroke="#ff0000" stroke-width=4 stroke-dasharray="100" opacity=0.5 animation="draw 1s linear both"
"##;
        let (mut p, error) = Presenter::boot_with(
            &crate::test_plan(source),
            (),
            (200., 200.),
            1.,
            std::path::PathBuf::new(),
            PainterChoice::Canvas,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        p.host_mut().lowering = true;
        p.host_mut()
            .engine
            .set_lowered_properties(&[Property::Opacity, Property::StrokeDashoffset]);
        let key = p.host().kernel().find_by_test_id("show")[0];
        let id = p.host().kernel().node_by_key(key).unwrap().id;
        assert!(p.host_mut().dispatch_at(id, Event::Press, 0.).is_none());
        p.after_commit();
        let line = p.host().kernel().find_by_test_id("line")[0];
        assert_eq!(p.host().lowered_mask(line), crate::host::lower::LOWER_DASH);
        p.frame();
        let ops = FINISHED.with(|f| f.borrow_mut().take()).unwrap();
        let sets = sets(&ops);
        assert_eq!(sets.len(), 1);
        let (base, dash, len) = sets[0];
        assert!((dash as usize) < len);
        assert_eq!(base[4], 1.0);
    }
}
