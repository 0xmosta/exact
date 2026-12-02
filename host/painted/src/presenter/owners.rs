//! @ref LLP 1123 D2, D17 — each route owner's update on the painted hosts, from the shell's own geometry. Activation
//! (stage 5) sends it in place of the routes' covers and local insets; until then only its tests call it.
//!
//! The shell owns every quantity. A route's band is the room its bars take of it and the window's unsafe sides
//! (`bars.rs`); a sheet's route's band is the sheet's drag handle, the system's bar under its foot and the window's
//! sides past its span; with no bars, the band is the window's insets, which are 0 on a desktop shell. The painted host
//! makes no native views and writes to none, and it has no native margins, layout regions, bar layout regions or chrome.
//! So an update carries no contributions, its native targets are unavailable, and those fields are absent. The
//! keyboard is the window's, which only Android's reader tells: its software keyboard's inset, docked at the window's
//! bottom, in each owner's space, or dismissed; a desktop shell, which tells no window, has no software keyboard and
//! leaves it unreported. An owner's segments are the document's, which a fold gives Android's window, clipped to the
//! owner and in its space, as D16 commonly has them: none where it lies on one segment.
use super::Presenter;
use crate::navigation::{sheet_of, Presented};
use exact_kernel::style::env::SegmentGrid;
use exact_kernel::{
    BlockAxis, BlockSpace, HostBlock, Keyboard, KeyboardReport, OwnerUpdate, PropId, Rect, ViewId,
    WindowMap,
};
use exact_runner::DataSource;
use std::hash::{DefaultHasher, Hash, Hasher};

impl<D: DataSource> Presenter<D> {
    /// The update of each route in the first navigation root's stacks as of the last commit, as the shell lays them
    /// out: its band, its map into the window (a translation to where it lies), and its configuration's identity. A
    /// route that has left its stack has no update.
    pub fn owner_updates(&self) -> Vec<(ViewId, OwnerUpdate)> {
        let kernel = self.host.kernel();
        let roots = self.host.roots();
        let found = kernel.preorder_where(&roots, |_, props| {
            props.str(PropId::NavigationBack).is_some()
        });
        let Some(root) = found.first().copied() else {
            return Vec::new();
        };
        let env = kernel.arena().env();
        let bars = self.host.bars();
        let split = self.host.navigation.split.active.as_ref();
        let page = self.page_origin();
        let (_, stacks) = crate::navigation::stacks(kernel, root);
        let mut updates = Vec::new();
        for stack in &stacks {
            let kinds: Vec<Presented> = (stack.iter())
                .map(|r| {
                    kernel
                        .node(*r)
                        .map_or(Presented::Pushed, |n| Presented::of(&n))
                })
                .collect();
            for (index, route) in stack.iter().enumerate() {
                let Some(node) = kernel.node(*route) else {
                    continue;
                };
                let sheet = sheet_of(&kinds, index);
                let shown = sheet
                    .and_then(|at| kernel.node(stack[at]))
                    .and_then(|m| self.sheet_origin(m.key));
                let (x, y) = match (shown, split.filter(|s| s.block(*route))) {
                    (Some(at), _) => at,
                    // A detail's frame is local to its pane; other frames are in the page, which scrolls
                    (None, Some(s)) => (
                        s.pane().0 + node.frame.x - self.page.0,
                        s.pane().1 + node.frame.y - self.page.1,
                    ),
                    (None, None) => (node.frame.x - self.page.0, node.frame.y - self.page.1),
                };
                let band = (bars.bands.get(route).copied())
                    .unwrap_or([env.top, env.right, env.bottom, env.left]);
                let bar_route = bars.routes.iter().find(|r| r.route == *route);
                let barred = bar_route.is_some();
                let subtitled = bar_route.is_some_and(|r| r.subtitle.is_some());
                let (ox, oy) = (page.0 + x, page.1 + y);
                let update = OwnerUpdate {
                    band: Some(band),
                    keyboard: self.owner_keyboard((ox, oy)),
                    segments: owner_segments(&env, (x, y, node.frame.width, node.frame.height)),
                    window_map: Some(WindowMap([1.0, 0.0, 0.0, 1.0, ox, oy])),
                    configuration: Some(self.configuration(barred, subtitled, sheet.is_some())),
                    ..Default::default()
                };
                updates.push((*route, update));
            }
        }
        updates
    }

    /// Under the owner layout (LLP 1123, stage 5): each route the shell shows in the page, neither in a sheet nor in a
    /// split's pane, which give it theirs, takes a block of its parent's size, the page's area it fills, as a route a
    /// UIKit stack holds is laid out in its controller's view; so every route is an owner, and the kernel takes each
    /// one's update, whose band its content root clears (D2, D3). Whether a block or an update changed, which a layout
    /// follows here; each box's reach and each scroller's claim follow the layout (`sync_reach`).
    pub(crate) fn sync_owners(&mut self) -> bool {
        if !self.host.kernel().owner_layout() {
            return false;
        }
        let kernel = self.host.kernel();
        let split = self.host.navigation.split.active.as_ref();
        let mut blocks = Vec::new();
        if let Some(root) = (kernel.preorder_where(&self.host.roots(), |_, props| {
            props.str(PropId::NavigationBack).is_some()
        }))
        .first()
        .copied()
        {
            for stack in &crate::navigation::stacks(kernel, root).1 {
                let kinds: Vec<Presented> = (stack.iter())
                    .map(|r| {
                        kernel
                            .node(*r)
                            .map_or(Presented::Pushed, |n| Presented::of(&n))
                    })
                    .collect();
                for (index, route) in stack.iter().enumerate() {
                    if sheet_of(&kinds, index).is_some() || split.is_some_and(|s| s.block(*route)) {
                        continue;
                    }
                    let parent = kernel
                        .node(*route)
                        .and_then(|n| n.parent)
                        .and_then(|p| kernel.node(p));
                    if let Some(parent) = parent {
                        let block = HostBlock {
                            tactic: Default::default(),
                            width: BlockAxis::Is(parent.frame.width),
                            height: BlockAxis::Is(parent.frame.height),
                        };
                        blocks.push((*route, block));
                    }
                }
            }
        }
        let updates = self.owner_updates();
        let kernel = self.host.runner_mut().kernel_mut();
        let mut changed = false;
        // The painted hosts draw one canvas: a route's block shows where the route lies in it
        for (id, block) in blocks {
            if kernel.host_block(id) != Some(block) {
                changed |= kernel.set_host_block(id, Some(block)).is_ok();
            }
            changed |= kernel
                .set_block_space(id, BlockSpace::Document)
                .unwrap_or(false);
        }
        for (id, update) in updates {
            changed |= kernel.update_owner(id, update).unwrap_or(false);
        }
        if changed {
            if let Err(e) = self.host.layout_unauthored() {
                self.host.log(e);
            }
            self.dirty = true;
        }
        self.sync_reach();
        changed
    }

    /// The window's software keyboard in the space of an owner at `origin` in the window: shown while the window's
    /// bottom inset for it has depth, docked across the window's width at its bottom, as Android docks it; dismissed
    /// while it has none; unreported where no shell told a window (D7).
    fn owner_keyboard(&self, (ox, oy): (f32, f32)) -> KeyboardReport {
        let Some(window) = self.window() else {
            return KeyboardReport::Unreported;
        };
        // As its inset animation shows it while one runs, else as the window's inset says
        let depth = self.window.keyboard_progress.unwrap_or(window.keyboard[2]);
        let (width, height) = window.size;
        match depth > 0.0 {
            true => KeyboardReport::Shown(Keyboard {
                frame: [-ox, height - depth - oy, width, depth],
                docked: true,
            }),
            false => KeyboardReport::Dismissed,
        }
    }

    /// The identity of a route's configuration, which an `observed-max` reader keeps its largest band for (D9): the
    /// window's size, where the page lies in it and the page's size, the room the route's own bars take (including
    /// any subtitle top growth), whether the route has a top bar and the navigation bar shows, and whether it is in a sheet.
    fn configuration(&self, barred: bool, subtitled: bool, sheeted: bool) -> u64 {
        let mut h = DefaultHasher::new();
        let window = self.window().map_or((0.0, 0.0), |w| w.size);
        let bars = self.host.bars();
        let (plain_above, below, foot) = bars.room.unwrap_or_default();
        let above = if subtitled {
            bars.subtitled_above
        } else {
            plain_above
        };
        let page = self.page_origin();
        for v in [
            window.0,
            window.1,
            page.0,
            page.1,
            self.viewport.0,
            self.viewport.1,
            above,
            below,
            foot,
        ] {
            v.to_bits().hash(&mut h);
        }
        (barred, bars.tabs.is_some(), sheeted).hash(&mut h);
        h.finish()
    }
}

/// The document's segments in `env`, in the viewport's points, clipped to an owner that lies at `(x, y)` in the page and
/// is `w` by `h`, each in the owner's space: the columns and rows it lies across, or `None` where that is one segment
/// (D16, LLP 1078).
fn owner_segments(
    env: &exact_kernel::Env,
    (x, y, w, h): (f32, f32, f32, f32),
) -> Option<SegmentGrid> {
    let (cols, rows) = (usize::from(env.cols), usize::from(env.rows));
    if env.segments.len() != cols * rows || cols * rows < 2 {
        return None;
    }
    let clip = |s: &Rect| {
        let (x0, y0) = (s.x.max(x), s.y.max(y));
        let (x1, y1) = ((s.x + s.width).min(x + w), (s.y + s.height).min(y + h));
        (x1 > x0 && y1 > y0).then(|| Rect {
            x: x0 - x,
            y: y0 - y,
            width: x1 - x0,
            height: y1 - y0,
        })
    };
    let at = |c: usize, r: usize| clip(&env.segments[r * cols + c]);
    let hit_cols: Vec<usize> = (0..cols)
        .filter(|&c| (0..rows).any(|r| at(c, r).is_some()))
        .collect();
    let hit_rows: Vec<usize> = (0..rows)
        .filter(|&r| (0..cols).any(|c| at(c, r).is_some()))
        .collect();
    if hit_cols.len() * hit_rows.len() < 2 {
        return None;
    }
    let rects = hit_rows
        .iter()
        .flat_map(|&r| hit_cols.iter().map(move |&c| (c, r)));
    let rects: Option<Vec<Rect>> = rects.map(|(c, r)| at(c, r)).collect();
    Some(SegmentGrid {
        cols: hit_cols.len() as u8,
        rows: hit_rows.len() as u8,
        rects: rects?,
    })
}

#[cfg(test)]
#[path = "owners_tests.rs"]
mod tests;
