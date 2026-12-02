//! Sheet detent parsing, content-height ceiling resolution (LLP 1075.003 §9.11, §9.13) and the blocks each sheet lays
//! its routes out in.

use super::*;
use exact_kernel::PropId;

/// The room a sheet's drag handle takes at its top, points: Material's
/// handle, 4 tall with 22 above and below.
pub const SHEET_HANDLE: f32 = 48.0;
pub(crate) fn sheet_handle(route: &exact_kernel::NodeRef<'_>) -> f32 {
    if route.props.str(PropId::NavigationGrabber) == Some("hidden") {
        0.0
    } else {
        SHEET_HANDLE
    }
}
/// Whether a `navigationPresentation="modal"` route opts into running its
/// sheet surface behind the status bar to `y = 0` (LLP 1115.001 D10).
/// Popover routes adapted to a sheet never opt in here: their
/// `navigationFullSizeContent` belongs to macOS `NSPopover.hasFullSizeContent`.
pub(crate) fn sheet_full_size(route: &exact_kernel::NodeRef<'_>) -> bool {
    route.props.presentation() == Some(exact_kernel::props::Presentation::Sheet)
        && route.props.str(PropId::NavigationFullSizeContent) == Some("true")
}
/// The laid-out height of a sheet's `HostBlock`: its current visible height
/// (`viewport_h - top`), clamped to `[shortest, tallest]` so pinned footers
/// and scroll bounds fit at lower detents (matching iOS `UISheetPresentationController`;
/// LLP 1115.001 D10, expo/exact#2359) without relayout while sliding below
/// the shortest detent during entrance or dismissal.
pub(super) fn sheet_layout_height(viewport_h: f32, top: f32, heights: &[f32]) -> f32 {
    let shortest = heights[0];
    let tallest = heights[heights.len() - 1];
    (viewport_h - top).clamp(shortest, tallest)
}

/// Material 3's default top corner radius for modal bottom sheets.
pub(super) const SHEET_CORNER: f32 = 28.0;

/// Corner radii `[tl, tr, br, bl]` for a Material 3 modal bottom sheet:
/// `[default_corner, default_corner, 0, 0]` (`28` normally, `0` when a
/// full-width `navigationFullSizeContent="true"` sheet rests flush at `y = 0`),
/// or the modal route's authored top corner `border-radius` when written
/// (matching iOS `ModalIOS.cornerRadius`).
pub(super) fn sheet_corners(
    kernel: &exact_kernel::Kernel,
    modal: Option<exact_kernel::NodeRef<'_>>,
    width: f32,
    height: f32,
    default_corner: f32,
) -> [f32; 4] {
    let Some(node) = modal else {
        return [default_corner, default_corner, 0.0, 0.0];
    };
    let wrote_tl = node
        .style
        .written
        .has(exact_kernel::StyleId::BorderRadiusTopLeft);
    let wrote_tr = node
        .style
        .written
        .has(exact_kernel::StyleId::BorderRadiusTopRight);
    if !wrote_tl && !wrote_tr {
        return [default_corner, default_corner, 0.0, 0.0];
    }
    let env = kernel.env_of(node.id);
    let resolved = crate::paint::border::resolve_radii(
        [
            node.style.border_radius_top_left.clone(),
            node.style.border_radius_top_right.clone(),
            exact_kernel::Dimension::Points(0.0),
            exact_kernel::Dimension::Points(0.0),
        ]
        .map(|d| d.resolve(&env)),
        &env,
        width,
        height,
    );
    [
        if wrote_tl {
            resolved[0].0
        } else {
            default_corner
        },
        if wrote_tr {
            resolved[1].0
        } else {
            default_corner
        },
        0.0,
        0.0,
    ]
}

/// Material 3's widest sheet.
const SHEET_MAX_WIDTH: f32 = 640.0;
/// A centered Material sheet's left margin and width in the page.
pub(crate) fn sheet_span(page_width: f32) -> (f32, f32) {
    let width = page_width.min(SHEET_MAX_WIDTH);
    ((page_width - width) / 2.0, width)
}

/// Whether `detent` names `fit-content`.
pub(super) fn fits(detent: Option<&str>) -> bool {
    detent.is_some_and(|d| d.split_whitespace().any(|w| w == "fit-content"))
}

/// Resolve `detent` into ascending `(alias_words, height)` stops plus any
/// preceding stop words omitted because a terminal `fit-content` ceiling lay at
/// or below them. `natural_tallest` / `natural_foot` / `natural_fit` exclude
/// keyboard shrinkage and IME lift so opening the keyboard on a short sheet
/// never introduces a spurious stop; `tallest` / `foot` / `display_fit` produce
/// the rendered heights. Stops that tie within 0.5 dp share one entry keeping
/// every collapsed word so initial/resting-stop lookup stays exact.
pub(super) fn resolve_stops(
    detent: Option<&str>,
    tallest: f32,
    foot: f32,
    natural_tallest: f32,
    natural_foot: f32,
    natural_fit: f32,
    display_fit: f32,
) -> (Vec<(Vec<String>, f32)>, Vec<String>) {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Points,
        Share,
        Content,
        Large,
    }
    let mut kept: Vec<(&str, Kind, f32)> = Vec::new();
    for word in detent.unwrap_or("large").split_whitespace() {
        let parsed = match word {
            "large" => Some((Kind::Large, 100.0)),
            "medium" => Some((Kind::Share, 50.0)),
            "fit-content" => Some((Kind::Content, 0.0)),
            d => match d.strip_suffix('%') {
                Some(p) => p
                    .parse::<f32>()
                    .ok()
                    .filter(|p| p.is_finite() && *p > 0.0 && *p <= 100.0)
                    .map(|p| {
                        if p >= 100.0 {
                            (Kind::Large, 100.0)
                        } else {
                            (Kind::Share, p)
                        }
                    }),
                None => d
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|v| (Kind::Points, v)),
            },
        };
        let Some((kind, raw)) = parsed else {
            continue;
        };
        let ok = match kept.last() {
            None => true,
            Some((_, last_kind, last_raw)) => match (*last_kind, kind) {
                (Kind::Large, _) => false,
                (Kind::Content, Kind::Large) => kept.len() == 1,
                (Kind::Content, _) => false,
                (_, Kind::Large | Kind::Content) => true,
                (a, b) => a == b && raw > *last_raw,
            },
        };
        if ok {
            kept.push((word, kind, raw));
        }
    }
    let cap = tallest.max(1.0);
    let nat_cap = natural_tallest.max(1.0);
    let nat_fit = natural_fit.clamp(1.0, nat_cap);
    let disp_fit = display_fit.clamp(1.0, cap);
    let resolve_in = |kind: Kind, raw: f32, max_h: f32, pad: f32, fit: f32| -> f32 {
        match kind {
            Kind::Large => max_h,
            Kind::Share => (max_h * raw / 100.0 + pad).clamp(1.0, max_h),
            Kind::Points => (raw + pad).clamp(1.0, max_h),
            Kind::Content => fit,
        }
    };
    let push_stop = |out: &mut Vec<(Vec<String>, f32)>, word: &str, h: f32| {
        if let Some(prev) = out.last_mut() {
            if (h - prev.1).abs() < 0.5 {
                prev.0.push(word.to_string());
                return;
            }
        }
        out.push((vec![word.to_string()], h));
    };
    let terminal_fit = kept.len() > 1 && kept.last().is_some_and(|(_, k, _)| *k == Kind::Content);
    let mut out: Vec<(Vec<String>, f32)> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    if terminal_fit {
        for &(word, kind, raw) in &kept[..kept.len() - 1] {
            let nat_h = resolve_in(kind, raw, nat_cap, natural_foot, nat_fit);
            if nat_h < nat_fit - 0.5 {
                let disp_h = resolve_in(kind, raw, cap, foot, disp_fit);
                push_stop(&mut out, word, disp_h);
            } else {
                dropped.push(word.to_string());
            }
        }
        push_stop(&mut out, "fit-content", disp_fit);
    } else {
        for &(word, kind, raw) in &kept {
            let h = resolve_in(kind, raw, cap, foot, disp_fit);
            push_stop(&mut out, word, h);
        }
    }
    if out.is_empty() {
        out.push((vec!["large".to_string()], cap));
    }
    (out, dropped)
}

/// Unobscured natural and displayed `fit-content` heights for a sheet.
pub(super) struct FitBounds {
    pub(super) natural_tallest: f32,
    pub(super) natural_foot: f32,
    pub(super) natural_fit: Option<f32>,
    pub(super) display_fit: Option<f32>,
}

/// Compute natural (unobscured) and displayed `fit-content` bounds, excluding
/// both `resizes-content` shrinkage and `overlays-content` IME lift when
/// comparing preceding stops against a terminal `fit-content` ceiling
/// (LLP 1075.003 §9.11).
#[allow(clippy::too_many_arguments)]
pub(super) fn fit_bounds(
    h: f32,
    tallest: f32,
    ceiling: f32,
    foot: f32,
    lift: f32,
    keyboard_height: f32,
    window_bottom: Option<(f32, f32)>,
    measured: Option<f32>,
) -> FitBounds {
    let unobscured_h = h + (keyboard_height - lift).max(0.0);
    let natural_tallest = (unobscured_h - ceiling).max(1.0);
    let natural_foot = match window_bottom {
        Some((frame_top, bottom)) => (frame_top + unobscured_h - bottom)
            .max(0.0)
            .min(unobscured_h),
        None => foot,
    };
    FitBounds {
        natural_tallest,
        natural_foot,
        natural_fit: measured.map(|c| (c + natural_foot).clamp(1.0, natural_tallest)),
        display_fit: measured.map(|c| (c + foot.max(lift)).clamp(1.0, tallest)),
    }
}

/// Resolved sheet stops plus word tables and `fit-content` index for `sync_stage`.
pub(super) struct SheetStops {
    pub(super) heights: Vec<f32>,
    pub(super) words: Vec<Vec<String>>,
    pub(super) dropped: Vec<String>,
    pub(super) fit_idx: Option<usize>,
    pub(super) fit_pair: Option<(f32, f32)>,
}

/// Resolve a sheet's stops and `fit-content` bookkeeping for one layout pass.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_sheet_stops(
    presents: bool,
    detent: Option<&str>,
    h: f32,
    tallest: f32,
    status: f32,
    foot: f32,
    lift: f32,
    keyboard_height: f32,
    window_bottom: Option<(f32, f32)>,
    measured: Option<f32>,
) -> SheetStops {
    let bounds = fit_bounds(
        h,
        tallest,
        status,
        foot,
        lift,
        keyboard_height,
        window_bottom,
        measured,
    );
    let (stops, dropped) = if presents {
        resolve_stops(
            detent,
            tallest,
            foot,
            bounds.natural_tallest,
            bounds.natural_foot,
            bounds.natural_fit.unwrap_or(bounds.natural_tallest),
            bounds.display_fit.unwrap_or(tallest),
        )
    } else {
        (vec![(vec!["large".to_string()], h)], Vec::new())
    };
    let words: Vec<Vec<String>> = stops.iter().map(|(w, _)| w.clone()).collect();
    let heights: Vec<f32> = stops.iter().map(|(_, v)| *v).collect();
    let fit_idx = words
        .iter()
        .position(|ws| ws.iter().any(|w| w == "fit-content"));
    SheetStops {
        heights,
        words,
        dropped,
        fit_idx,
        fit_pair: bounds.natural_fit.zip(bounds.display_fit),
    }
}

/// Choose the initial resting detent index for a newly presented sheet.
pub(super) fn initial_rest(
    initial: Option<&str>,
    words: &[Vec<String>],
    dropped: &[String],
    fit_idx: Option<usize>,
    keyboard: bool,
) -> usize {
    let at = match initial.filter(|s| !s.is_empty()) {
        Some(word) => words
            .iter()
            .position(|ws| ws.iter().any(|w| w == word))
            .or_else(|| {
                dropped
                    .iter()
                    .any(|w| w == word)
                    .then_some(fit_idx)
                    .flatten()
            })
            .unwrap_or(0),
        None => 0,
    };
    match keyboard && fit_idx != Some(at) {
        true => words.len() - 1,
        false => at,
    }
}

/// Reconcile an existing sheet's active detent index when its stops, keyboard
/// state, or measured `fit-content` height changes.
pub(super) fn reconcile_index(
    current_at: usize,
    prev_words: Option<&Vec<String>>,
    words: &[Vec<String>],
    dropped: &[String],
    fit_idx: Option<usize>,
    keyboard: bool,
) -> usize {
    let was_fit = prev_words.is_some_and(|ws| ws.iter().any(|w| w == "fit-content"));
    if keyboard && !was_fit {
        words.len() - 1
    } else if was_fit {
        fit_idx.unwrap_or_else(|| current_at.min(words.len() - 1))
    } else if let Some(pws) = prev_words {
        words
            .iter()
            .position(|ws| ws.iter().any(|w| pws.iter().any(|p| p == w)))
            .or_else(|| {
                pws.iter()
                    .any(|p| dropped.iter().any(|d| d == p))
                    .then_some(fit_idx)
                    .flatten()
            })
            .unwrap_or_else(|| current_at.min(words.len() - 1))
    } else {
        current_at.min(words.len() - 1)
    }
}

impl<D: DataSource> Presenter<D> {
    /// The page's height, the status bar's room at its top and the
    /// system's bar's at its foot, points.
    pub(super) fn sheet_room(&self) -> (f32, f32, f32) {
        let h = self.viewport.1;
        match self.window() {
            Some(window) => {
                let frame = self.chrome().frame;
                let status = (window.bars[0].max(window.cutout[0]) - frame[1]).max(0.0);
                let bottom = window.size.1 - window.bars[2].max(window.cutout[2]);
                let foot = (frame[1] + frame[3] - bottom).max(0.0);
                (h, status.min(h), foot.min(h))
            }
            None => (h, 0.0, 0.0),
        }
    }

    /// A sheet's left edge and width.
    pub(super) fn sheet_span(&self) -> (f32, f32) {
        sheet_span(self.viewport.0)
    }

    /// Where the stage shows the sheet `modal` opened, its left edge and top
    /// in the page, points, while it shows one.
    pub(in crate::presenter) fn sheet_origin(&self, modal: NodeKey) -> Option<(f32, f32)> {
        let sheet = self.stage.sheets.iter().find(|s| s.modal == modal)?;
        Some((self.sheet_span().0, self.sheet_top_now(sheet)))
    }

    /// Where a route in the sheet `modal` has its block's origin in the page: the sheet's where the stage presents
    /// sheets, else the box the sheet's own route was laid out in, which a route pushed inside it takes.
    pub(super) fn sheet_block_origin(&self, modal: NodeKey) -> Option<(f32, f32)> {
        match self.stage_presents() {
            true => self.sheet_origin(modal),
            false => (self.host.kernel().node_by_key(modal))
                .map(|n| (n.frame.x - self.page.0, n.frame.y - self.page.1)),
        }
    }

    /// The window's top system-bar / cutout / overscan band in points.
    pub(super) fn window_status_bar(&self) -> f32 {
        self.window().map_or(0.0, |w| {
            w.bars[0].max(w.cutout[0]).max(self.tv_margin(w.size)[0])
        })
    }

    /// Top of the page frame inside the window, points (`0` under `viewport-fit="cover"`).
    pub(super) fn page_window_top(&self) -> f32 {
        self.page_origin().1
    }

    /// Status-bar overlap for a sheet positioned at page coordinate `top`.
    pub(super) fn sheet_top_overlap(&self, full_size: bool, top: f32) -> f32 {
        if !full_size {
            return 0.0;
        }
        let status = self.window_status_bar();
        let sheet_window_top = self.page_window_top() + top;
        (status - sheet_window_top).clamp(0.0, status)
    }

    /// Whether a full-size sheet is full-width and flush with the window top (`y = 0`).
    pub(super) fn sheet_flush_top(&self, full_size: bool, top: f32, width: f32) -> bool {
        full_size && width >= self.viewport.0 - 0.5 && self.page_window_top() + top <= 0.5
    }

    /// Recompute each sheet's status-bar overlap and resting corner radii, and
    /// push changed sheet top insets into `Host::set_sheet_top_insets` so
    /// `HostCover::Edges`, `local_insets`, and `OwnerUpdate.band` stay exact.
    pub(super) fn sync_sheet_top_insets(&mut self) {
        let (_, width) = self.sheet_span();
        let h = self.viewport.1;
        let mut insets = BTreeMap::new();
        let updates: Vec<(usize, f32, [f32; 4])> = self
            .stage
            .sheets
            .iter()
            .enumerate()
            .map(|(idx, sheet)| {
                let top = self.sheet_top_now(sheet);
                let layout_top = h - sheet_layout_height(h, top, &sheet.heights);
                let overlap = self.sheet_top_overlap(sheet.full_size, layout_top);
                if overlap > 0.0 {
                    insets.insert(sheet.modal, overlap);
                }
                let default_corner = if self.sheet_flush_top(sheet.full_size, top, width) {
                    0.0
                } else {
                    SHEET_CORNER
                };
                let tallest = sheet.heights[sheet.heights.len() - 1];
                let corners = sheet_corners(
                    self.host.kernel(),
                    self.host.kernel().node_by_key(sheet.modal),
                    width,
                    tallest,
                    default_corner,
                );
                (idx, overlap, corners)
            })
            .collect();
        for (idx, overlap, corners) in updates {
            self.stage.sheets[idx].top_inset = overlap;
            self.stage.sheets[idx].corners = corners;
        }
        match self.host.set_sheet_top_insets(insets) {
            Ok(true) => self.dirty = true,
            Ok(false) => {}
            Err(e) => self.host.log(e),
        }
    }

    /// The frontmost full-size modal sheet currently covering the status bar,
    /// returning `(modal_route, shown_route)` (LLP 1115.001 D10).
    pub(in crate::presenter) fn covering_full_size_sheet(&self) -> Option<(ViewId, ViewId)> {
        if !self.stage_presents() {
            return None;
        }
        let sheet = self.front_sheets().last()?;
        if !sheet.full_size {
            return None;
        }
        let sheet_window_top = self.page_window_top() + self.sheet_top_now(sheet);
        let threshold = self.window_status_bar().max(1.0) - 0.5;
        if sheet_window_top >= threshold {
            return None;
        }
        let kernel = self.host.kernel();
        let modal = kernel.node_by_key(sheet.modal)?.id;
        let shown = kernel.node_by_key(sheet.shown)?.id;
        Some((modal, shown))
    }

    /// Derive status-bar icon polarity (`true` = light icons) from a covering
    /// full-size sheet's rendered surface when no explicit `status-bar-style`
    /// overrides it (LLP 1115.001 D10).
    pub(in crate::presenter) fn sheet_surface_light_icons(
        &self,
        modal: ViewId,
        shown: ViewId,
    ) -> bool {
        let kernel = self.host.kernel();
        let dark = self
            .scheme_of(shown)
            .or_else(|| self.scheme_of(modal))
            .unwrap_or_else(|| self.dark());
        let base = super::super::top::look::Role::SurfaceContainerLow.color(dark);
        let paint_of = |id: ViewId| -> Option<[u8; 4]> {
            let node = kernel.node(id)?;
            if !node
                .style
                .written
                .has(exact_kernel::StyleId::BackgroundColor)
            {
                return None;
            }
            let _accent = crate::paint::accent_scope(&node);
            let node_dark = self.scheme_of(id).unwrap_or(dark);
            Some(crate::paint::rgba(
                node.style
                    .background_color
                    .unwrap_or_else(|| node.text_color())
                    .resolve(node_dark),
            ))
        };
        let modal_fill = match paint_of(modal) {
            Some(paint) if paint[3] == 255 => paint,
            Some(paint) => super::super::bars::look::ink::over(paint, self.window_background()),
            None => base,
        };
        let surface = if shown != modal {
            match paint_of(shown) {
                Some(paint) if paint[3] == 255 => paint,
                Some(paint) => super::super::bars::look::ink::over(paint, modal_fill),
                None => modal_fill,
            }
        } else {
            modal_fill
        };
        crate::paint::look::ink_on(surface)[0] == 255
    }

    /// The routes in each sheet laid out in its block: the sheet's width
    /// and visible detent height (on a shell with no bars, the box its own
    /// route was laid out in); the rest given back theirs.
    pub(super) fn place_sheets(&mut self, stack: &[ViewId], kinds: &[Presented]) {
        let kernel = self.host.kernel();
        let (_, width) = self.sheet_span();
        let mut blocks: Vec<(ViewId, HostBlock)> = Vec::new();
        for (index, route) in stack.iter().enumerate() {
            let Some(sheet_at) = sheet_of(kinds, index) else {
                continue;
            };
            let block = if self.stage_presents() {
                let Some(sheet) = (self.stage.sheets.iter()).find(|s| {
                    kernel
                        .node(stack[sheet_at])
                        .is_some_and(|n| n.key == s.modal)
                }) else {
                    continue;
                };
                let h = detents::sheet_layout_height(
                    self.viewport.1,
                    self.sheet_top_now(sheet),
                    &sheet.heights,
                );
                HostBlock {
                    tactic: Default::default(),
                    width: BlockAxis::Is(width),
                    height: BlockAxis::Is(h.round()),
                }
            } else {
                // A route pushed inside a sheet takes the box its sheet was
                // laid out in; the sheet's own keeps the author's.
                if index == sheet_at {
                    continue;
                }
                let Some(frame) = kernel.node(stack[sheet_at]).map(|n| n.frame) else {
                    continue;
                };
                HostBlock {
                    tactic: Default::default(),
                    width: BlockAxis::Is(frame.width),
                    height: BlockAxis::Is(frame.height),
                }
            };
            blocks.push((*route, block));
        }
        let mut changed = false;
        let before = std::mem::take(&mut self.stage.blocks);
        for id in before {
            if !blocks.iter().any(|(b, _)| *b == id) && self.host.kernel().host_block(id).is_some()
            {
                changed |= (self.host.runner_mut().kernel_mut())
                    .set_host_block(id, None)
                    .is_ok();
            }
        }
        for (id, block) in &blocks {
            if self.host.kernel().host_block(*id) != Some(*block) {
                match (self.host.runner_mut().kernel_mut()).set_host_block(*id, Some(*block)) {
                    Ok(()) => changed = true,
                    Err(e) => self.host.log(format!("sheet: {e:?}")),
                }
            }
            // A sheet places its blocks itself, whatever space a route had before it became a sheet's
            let kernel = self.host.runner_mut().kernel_mut();
            changed |= kernel
                .set_block_space(*id, BlockSpace::Own)
                .unwrap_or(false);
        }
        self.stage.blocks = blocks.into_iter().map(|(id, _)| id).collect();
        if changed {
            if let Err(e) = self.host.layout_unauthored() {
                self.host.log(e);
            }
            self.dirty = true;
        }
    }
}
