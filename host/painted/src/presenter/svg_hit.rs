//! Hits inside an `svg` (LLP 1055.000 D17): the element under a point, by
//! the kernel's resolved scene and `pointer-events`.
use super::*;

impl<D: DataSource> Presenter<D> {
    pub(super) fn hit_cursor(&mut self, x: f32, y: f32, mode: PaintHit) -> Option<Hit> {
        // Under an open surface of the top layer the page is inert; open hints stay live.
        let shape_open = self.shape_surface_open();
        let blocked = shape_open && (self.modal_surface_open() || !self.has_hint_popover());
        if !self.display.contains(x, y) || blocked {
            return None;
        }
        self.boxes();
        self.box_hit_with_region(&self.boxes, x, y, mode, false)
            .filter(|&(id, _)| !shape_open || self.hint_holds(id))
    }

    /// Whether `node` is an element drawn inside the `svg` `drawing`: the
    /// agent's tap on an `svg` presses the element at its centre, as a
    /// finger there would.
    pub(super) fn drawn_in(&self, node: ViewId, drawing: ViewId) -> bool {
        let kernel = self.host.kernel();
        if kernel
            .node(drawing)
            .is_none_or(|n| n.node_type != NodeType::Svg)
        {
            return false;
        }
        let ancestor = drawing;
        let mut cur = kernel.node(node).and_then(|n| n.parent);
        while let Some(p) = cur {
            if p == ancestor {
                return true;
            }
            cur = kernel.node(p).and_then(|n| n.parent);
        }
        false
    }

    /// Hit-test a slice of the latest paint in front-to-back order, resolving
    /// SVG shapes and inline text runs (including inline `-exact-hit-slop`
    /// reaching past a paragraph's own box under its clips).
    pub(super) fn painted_hit_with_region(
        &self,
        boxes: &[PaintedBox],
        x: f32,
        y: f32,
        mode: PaintHit,
        window_drag: bool,
    ) -> Option<ViewId> {
        self.box_hit_with_region(boxes, x, y, mode, window_drag)
            .map(|(id, _)| id)
    }

    pub(super) fn box_hit_with_region(
        &self,
        boxes: &[PaintedBox],
        x: f32,
        y: f32,
        mode: PaintHit,
        window_drag: bool,
    ) -> Option<Hit> {
        let kernel = self.host.kernel();
        for b in boxes.iter().rev() {
            if !((mode == PaintHit::PublishedAll || self.alert_allows(b.id))
                && !self.host.flying(b.id))
            {
                continue;
            }
            let own = (b.contains(x, y)
                && crate::paint::hits(kernel, b, x, y)
                && (mode != PaintHit::ScrollbarCover || b.for_hit().inside_rounded_border(x, y)))
                || crate::paint::slop_hits(kernel, b, x, y);
            let retained = self.brush.region_blocks_action(b.id);
            let live = mode == PaintHit::Current && !retained;
            let inline_outer = !own
                && !b.projected()
                && b.text_origin.is_some()
                && b.clips_allow(x, y)
                && self.brush.inline_text.get(&b.id).is_some_and(|inline| {
                    let slop_read = inline.slop_read(kernel, live, retained);
                    inline.slop_may_hit_for(kernel, b, x, y, slop_read)
                });
            // Both walk to the root, so they run only for boxes under the point.
            if (!own && !inline_outer)
                || self.host.route_visibility(b.id).1
                || !self.display.allows(kernel, b.id)
            {
                continue;
            }
            let current = live.then(|| {
                let node = kernel.node(b.id)?;
                let mut hit = b.for_hit();
                hit.pointer_hit = node
                    .computed_row(exact_kernel::StyleId::PointerEvents, |s| s.pointer_events)
                    != exact_kernel::PointerEvents::None
                    && crate::paint::paints(kernel, b.id, None);
                Some(hit)
            });
            let b = match current {
                Some(Some(ref hit)) => hit,
                Some(None) => continue,
                None => b,
            };
            if inline_outer {
                match self.inline_hit_for(
                    b,
                    x,
                    y,
                    links::InlineHitMode {
                        fallback_owner: b.pointer_hit,
                        window_drag,
                        live,
                        retained,
                        outer: true,
                    },
                ) {
                    links::InlineHit::Hit(hit) => return Some((hit, None)),
                    links::InlineHit::Cancelled => return None,
                    links::InlineHit::Miss => continue,
                }
            }
            if let Some((id, cursor)) = self.svg_hit(b, x, y) {
                return match self.inline_hit_for(
                    b,
                    x,
                    y,
                    links::InlineHitMode {
                        fallback_owner: true,
                        window_drag,
                        live,
                        retained,
                        outer: false,
                    },
                ) {
                    links::InlineHit::Hit(hit) => Some((hit, cursor)),
                    links::InlineHit::Cancelled => None,
                    links::InlineHit::Miss => Some((id, cursor)),
                };
            }
            match self.inline_hit_for(
                b,
                x,
                y,
                links::InlineHitMode {
                    fallback_owner: false,
                    window_drag,
                    live,
                    retained,
                    outer: false,
                },
            ) {
                links::InlineHit::Hit(hit) => return Some((hit, None)),
                links::InlineHit::Cancelled => return None,
                links::InlineHit::Miss => continue,
            }
        }
        None
    }

    /// What a point in box `b` hits: inside an `svg`, the element and computed
    /// `cursor` under it by `pointer-events`; else the box itself.
    pub(super) fn svg_hit(&self, b: &crate::paint::PaintedBox, x: f32, y: f32) -> Option<Hit> {
        let kernel = self.host.kernel();
        let box_hit = || b.pointer_hit.then_some((b.id, None));
        let Some(node) = kernel.node(b.id).filter(|n| n.node_type == NodeType::Svg) else {
            return box_hit();
        };
        let content = exact_kernel::svg::scene::content_box(kernel, &node);
        let scene = crate::paint::resolve_with(
            kernel,
            &node,
            content,
            &|id| self.host.presented(id),
            &|id| self.host.presented_path(id),
            // Filters take no part in hits (LLP 1055.000 D14).
            &|_| None,
            self.dark(),
        );
        let (lx, ly) = b.local_point(x, y)?;
        scene
            .hit_cursor((lx - content.0, ly - content.1))
            .map(|(id, c)| (id, Some(c)))
            // A root-none can still contain an explicitly auto child. The
            // resolved scene also owns use-instance styles; do not refilter a
            // shape's hit using the referenced node's uninstanced style.
            .or_else(box_hit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boot(source: &str) -> Presenter<()> {
        let (mut p, error) = Presenter::boot_with(
            &crate::test_plan(source),
            (),
            (400., 400.),
            1.,
            PathBuf::new(),
            PainterChoice::Cpu,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        p.frame();
        p
    }

    fn id(p: &Presenter<()>, test_id: &str) -> ViewId {
        let k = p.host.kernel();
        k.node_by_key(k.find_by_test_id(test_id)[0]).unwrap().id
    }

    #[test]
    fn transformed_svg_hits_shapes_at_their_painted_positions() {
        // 100x100 svg at (100, 100) scaled 2x around its center (150, 150) paints at [50..250, 50..250]:
        // left rect covers [50..150], right rect covers [150..250].
        let mut p = boot(
            r##"component App
  view
    box position="relative" width=400 height=400 testId="bg"
      svg position="absolute" left=100 top=100 width=100 height=100 scale=2 viewBox="0 0 100 100" pointer-events="none" testId="svg"
        rect x=0 y=0 width=50 height=100 fill="#f00" pointer-events="auto" testId="left"
        rect x=50 y=0 width=50 height=100 fill="#00f" pointer-events="auto" testId="right"
"##,
        );
        let (left, right) = (id(&p, "left"), id(&p, "right"));
        assert_eq!(p.hit(125., 100.), Some(left));
        assert_eq!(p.hit(200., 100.), Some(right));

        // 90deg clockwise rotation around (150, 150): left half [0..50] moves to top [100..150],
        // right half [50..100] moves to bottom [150..200].
        let mut p = boot(
            r##"component App
  view
    box position="relative" width=400 height=400
      svg position="absolute" left=100 top=100 width=100 height=100 rotate=90 viewBox="0 0 100 100"
        rect x=0 y=0 width=50 height=100 fill="#f00" testId="left"
        rect x=50 y=0 width=50 height=100 fill="#00f" testId="right"
"##,
        );
        assert_eq!(p.hit(150., 125.), Some(id(&p, "left")));
        assert_eq!(p.hit(150., 175.), Some(id(&p, "right")));

        // Padding inset under scale=2 plus transformed ancestor and pointer-events:none fallback.
        // Inner 100x100 svg with padding=10 has 80x80 content box at local [10..90].
        // Under scale=2 on the ancestor centered at (150, 150), local [10..90] maps to [70..230]:
        // left rect covers [70..150], right rect covers [150..230], and [50..70] is padding (falls through to bg).
        let mut p = boot(
            r##"component App
  view
    box position="relative" width=400 height=400 testId="bg"
      box position="absolute" left=100 top=100 width=100 height=100 scale=2 pointer-events="none"
        svg width=100 height=100 padding=10 viewBox="0 0 80 80" pointer-events="none"
          rect x=0 y=0 width=40 height=80 fill="#f00" pointer-events="auto" testId="left"
          rect x=40 y=0 width=40 height=80 fill="#00f" pointer-events="auto" testId="right"
"##,
        );
        assert_eq!(p.hit(60., 150.), Some(id(&p, "bg")));
        assert_eq!(p.hit(100., 150.), Some(id(&p, "left")));
        assert_eq!(p.hit(200., 150.), Some(id(&p, "right")));

        // Projective 3D transform (rotate="y 45deg" under perspective): left stays left of center, right stays right.
        let mut p = boot(
            r##"component App
  view
    box position="relative" width=400 height=400 perspective=400
      svg position="absolute" left=100 top=100 width=100 height=100 rotate="y 45deg" viewBox="0 0 100 100"
        rect x=0 y=0 width=50 height=100 fill="#f00" testId="left"
        rect x=50 y=0 width=50 height=100 fill="#00f" testId="right"
"##,
        );
        assert_eq!(p.hit(130., 150.), Some(id(&p, "left")));
        assert_eq!(p.hit(170., 150.), Some(id(&p, "right")));
    }

    #[test]
    fn svg_shape_hover_cursor_pointer_events_and_touch() {
        use exact_kernel::Cursor;
        use exact_runner::Value;

        let mut p = boot(
            r##"component App
  state log = ""
  state picked = ""
  action note(tag: string, over: bool)
    log = log == "" ? `${tag}${over ? "+" : "-"}` : `${log} ${tag}${over ? "+" : "-"}`
  action pick(s: string)
    picked = s
  view
    main width=400 height=400
      svg width=260 height=100 viewBox="0 0 260 100" hover=note("s") cursor="crosshair"
        defs cursor="wait"
          path id="plain" d="M0 0 L40 0 L40 40 L0 40 Z" fill="#6366f1" hover=note("plain")
          path id="piece" d="M0 0 L40 0 L40 40 L0 40 Z" fill="#ec4899" hover=note("piece") cursor="grab"
        g hover=note("g")
          path d="M10 10 L90 10 L90 90 Z" fill="#2563eb" hover=note("a")
          path d="M10 10 L10 90 L90 90 Z" fill="#16a34a" press=pick("b") hover=note("b") cursor="pointer"
        rect x=50 y=10 width=40 height=40 fill="#f59e0b" pointer-events="none" hover=note("cover") cursor="grab"
        use href="#plain" x=110 y=10 hover=note("u") cursor="pointer"
        use href="#piece" x=160 y=10 hover=note("p") cursor="pointer"
        use href="#src" x=210 y=10 hover=note("v") cursor="pointer"
      svg id="src" width=40 height=40 viewBox="0 0 40 40" cursor="grab"
        rect width=40 height=40 fill="#0ea5e9" hover=note("src")
"##,
        );
        let slot = |p: &Presenter<()>, k| {
            p.host
                .runner()
                .slot(k)
                .and_then(Value::as_str)
                .unwrap()
                .to_owned()
        };
        let mut want = String::new();
        for (x, y, t, delta, cursor) in [
            (70., 30., 10., "s+ g+ a+", Cursor::Crosshair),
            (72., 32., 20., "", Cursor::Crosshair),
            (30., 70., 30., "a- b+", Cursor::Pointer),
            (5., 5., 40., "b- g-", Cursor::Crosshair),
            (130., 30., 45., "u+", Cursor::Pointer),
            (180., 30., 47., "u- p+", Cursor::Grab),
            (230., 30., 49., "p- v+", Cursor::Grab),
            (300., 200., 50., "v- s-", Cursor::Auto),
        ] {
            if !delta.is_empty() {
                if !want.is_empty() {
                    want.push(' ');
                }
                want.push_str(delta);
            }
            p.pointer_move(x, y, t).unwrap();
            assert_eq!(slot(&p, "log"), want);
            assert_eq!(p.cursor_at(x, y), cursor);
        }
        p.set_pointer_kind(PointerKind::Touch);
        p.pointer_down(30., 70., 60.).unwrap();
        p.pointer_up(30., 70., 70.).unwrap();
        assert_eq!(slot(&p, "picked"), "b");
        assert_eq!(slot(&p, "log"), want);
    }
}
