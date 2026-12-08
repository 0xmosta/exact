//! Host-owned viewport answers; never baked or carried device data.
//! @ref LLP 1039 D1–D3; LLP 1061 D4; LLP 1078 D2
use super::{DataError, DataSource, Runner, RunnerError};
use crate::viewport::{type_has_field, DisplayMode, Fold, Preferences, Viewport, SOURCE};
use exact_kernel::CommitReceipt;
use exact_plan::{TypeKind, Value};

impl<D: DataSource> Runner<D> {
    /// The current validated layout viewport.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Re-answer every viewport resource in one commit. Invalid sizes are
    /// journaled without changing the fact or poisoning the runner. The
    /// display preferences stay as they were.
    pub fn set_viewport(
        &mut self,
        width: f64,
        height: f64,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        self.set_view(Some((width, height)), None, None, None, None)
    }

    /// The software keyboard's overlap with the layout viewport, CSS's
    /// `env(keyboard-inset-height)` (LLP 1039 D9): every viewport reader in
    /// one commit; the same overlap commits nothing.
    pub fn set_keyboard_height(
        &mut self,
        height: f64,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        self.set_view(None, Some(height), None, None, None)
    }

    /// The size, keyboard overlap, fold, display and window full-screen state,
    /// with the kernel's insets and segments as the host has just set them.
    /// Readers see a window's changed facts together in one commit (LLP 1039
    /// D7, D9; LLP 1078 D6). Anything invalid is journaled and refused,
    /// changing nothing.
    pub fn set_view(
        &mut self,
        size: Option<(f64, f64)>,
        keyboard: Option<f64>,
        fold: Option<Fold>,
        display: Option<(DisplayMode, f32)>,
        fullscreen: Option<bool>,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        let fold = fold.unwrap_or(self.viewport.fold);
        fold.validate()?;
        let (width, height) = size.unwrap_or((self.viewport.width, self.viewport.height));
        let mut viewport = Viewport {
            width,
            height,
            keyboard_height: keyboard.unwrap_or(self.viewport.keyboard_height),
            fold,
            ..self.viewport
        };
        if let Some((mode, scale)) = display {
            viewport.preferences.display_mode = mode;
            viewport.device_pixel_ratio = Some(f64::from(scale));
        }
        if let Some(fullscreen) = fullscreen {
            viewport.preferences.fullscreen = fullscreen;
        }
        if let Err(error) = viewport.validate() {
            let (width, height) = (exact_num::Shortest(width), exact_num::Shortest(height));
            let keyboard = exact_num::Shortest(viewport.keyboard_height);
            self.log(format!(
                "viewport {width} × {height}, keyboard {keyboard} refused: {error:?}"
            ));
            return Err(error);
        }
        let previous_scale = self.kernel.reported_display_scale();
        if let Some((_, scale)) = display {
            self.kernel
                .set_display_scale(scale)
                .map_err(RunnerError::Kernel)?;
        }
        let shown = !self.page.hidden;
        let result = self.as_shown(shown, |r| r.replace_viewport(viewport, "viewport"));
        if display.is_some() && result.is_err() {
            self.kernel
                .restore_display_scale_report(previous_scale)
                .expect("the previous display scale was valid");
        }
        result
    }

    /// The user's display preferences changed (LLP 1061 D4): re-answer
    /// every viewport resource in one commit. When only secondary pointing
    /// capabilities (`extra_input`) changed, keep the updated reading and
    /// commit only for live viewport readers whose `anyPointer` or `anyHover`
    /// answer changed. A Bold Text change also commits when no resource reads
    /// the preferences, since it changes font metrics.
    pub fn set_preferences(
        &mut self,
        preferences: Preferences,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        let viewport = Viewport {
            preferences,
            ..self.viewport
        };
        let bold = self.kernel.set_bold_text(preferences.bold_text);
        let shown = !self.page.hidden;
        self.as_shown(shown, |r| r.set_preferences_as(viewport, preferences, bold))
    }

    fn set_preferences_as(
        &mut self,
        viewport: Viewport,
        preferences: Preferences,
        bold: bool,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        let prefs_changed = self.viewport.preferences != preferences;
        self.replace_viewport_fact(viewport, false, |r, only_filtered, readers| {
            let appearance = !r.surface_colors.is_empty() && prefs_changed && !only_filtered;
            let prev_window = r.ids.theme.window;
            let contrast_moved = r.sync_contrast_window();
            let result = r.recommit(readers, "preferences").and_then(|receipt| {
                if (bold || appearance || contrast_moved) && receipt.is_none() {
                    r.commit_again(Vec::new(), "appearance").map(Some)
                } else {
                    Ok(receipt)
                }
            });
            if result.is_err() {
                if bold {
                    let _ = r.kernel.set_bold_text(!preferences.bold_text);
                }
                if contrast_moved {
                    r.ids.theme.window = prev_window;
                    r.ids.theme.moved = true;
                }
            }
            result
        })
    }

    /// The device's posture or the segments a fold makes changed (LLP 1078
    /// D2): re-answer every viewport resource in one commit; the same fold
    /// again, or no reader, commit nothing. A grid without a column or a
    /// row is refused before anything changes.
    pub fn set_fold(&mut self, fold: Fold) -> Result<Option<CommitReceipt>, RunnerError> {
        fold.validate()?;
        let viewport = Viewport {
            fold,
            ..self.viewport
        };
        let shown = !self.page.hidden;
        self.as_shown(shown, |r| r.replace_viewport(viewport, "fold"))
    }

    fn replace_viewport(
        &mut self,
        viewport: Viewport,
        why: &str,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        let geometry = crate::viewport::Geometry::of(&self.kernel);
        let changed = self.viewport_geometry != geometry;
        let media_changed = self
            .plan
            .media_matches_differ(self.viewport.width, viewport.width);
        let pixel_lengths_changed = self.viewport.device_pixel_ratio != viewport.device_pixel_ratio
            && self.kernel.has_display_lengths();
        let viewport_changed = self.viewport != viewport || changed;
        let previous = std::mem::replace(&mut self.viewport_geometry, geometry);
        let result = self.replace_viewport_fact(viewport, changed, |r, _, mut readers| {
            if media_changed {
                r.ids.media_changed = true;
            }
            if changed && readers.is_empty() {
                readers = r
                    .resource_rows()
                    .enumerate()
                    .filter_map(|(i, row)| (r.plan.str(row.source) == SOURCE).then_some(i))
                    .collect();
            }
            let receipt = r.recommit(readers, why)?;
            if (media_changed || pixel_lengths_changed) && receipt.is_none() {
                r.commit_again(Vec::new(), why).map(Some)
            } else {
                Ok(receipt)
            }
        });
        if result.is_err() {
            self.ids.media_changed = false;
            previous.restore(&mut self.kernel);
            self.viewport_geometry = previous;
        } else if viewport_changed {
            self.clear_unmarked_committed();
        }
        result
    }

    fn replace_viewport_fact(
        &mut self,
        viewport: Viewport,
        geometry_changed: bool,
        commit: impl FnOnce(&mut Self, bool, Vec<usize>) -> Result<Option<CommitReceipt>, RunnerError>,
    ) -> Result<Option<CommitReceipt>, RunnerError> {
        let mut without = self.viewport;
        without.preferences.fullscreen = viewport.preferences.fullscreen;
        without.preferences.extra_input = viewport.preferences.extra_input;
        let only_filtered = !geometry_changed && without == viewport;
        self.replace_fact(
            |r| &mut r.viewport,
            viewport,
            SOURCE,
            |r, previous, mut rs| {
                if only_filtered {
                    let fs_changed =
                        previous.preferences.fullscreen != r.viewport.preferences.fullscreen;
                    let extra_changed = (previous.preferences.bits()
                        ^ r.viewport.preferences.bits())
                        & Preferences::EXTRA_INPUT_MASK
                        != 0;
                    rs.retain(|&i| {
                        (fs_changed && type_has_field(&r.plan, r.resource_row(i).ty, "fullscreen"))
                            || (extra_changed && r.viewport_reads_changed_extra_input(i, *previous))
                    });
                }
                commit(r, only_filtered, rs)
            },
        )
    }

    /// Publish what the host's latest update of the kernel environment, or
    /// its latest layout, changed of the geometry facts: the document's
    /// insets and segment rectangles first, and where they did not change,
    /// every geometry resource whose answer the layout moved (LLP 1123 D6,
    /// [`Runner::deliver_geometry`]). A host calls it after an environment
    /// update and after each layout, laying out again while it commits;
    /// a page that lays out, as on the web's wasm target, after each of its
    /// layouts, which the facts count in place of the kernel's (LLP 1123 D6).
    /// Unchanged geometry commits nothing.
    pub fn refresh_geometry(&mut self) -> Result<Option<CommitReceipt>, RunnerError> {
        self.count_page_layout();
        match self.replace_viewport(self.viewport, "viewport geometry")? {
            Some(receipt) => Ok(Some(receipt)),
            None => self.deliver_geometry(),
        }
    }

    /// Whether live resource `i` declares an `anyPointer` or `anyHover` field whose
    /// answer changed from `previous`; a non-record shape is asked again to be refused.
    fn viewport_reads_changed_extra_input(&self, i: usize, previous: Viewport) -> bool {
        if self.settles_to_nothing(i) || self.member(i).is_some_and(|m| m.gone) {
            return false;
        }
        let ty = self.plan.type_(self.resource_row(i).ty);
        ty.kind != TypeKind::Record
            || ty.fields.iter().any(|f| {
                let name = self.plan.str(self.plan.field(f).name);
                matches!(name, "anyPointer" | "anyHover")
                    && previous.field(name) != self.viewport.field(name)
            })
    }

    pub(super) fn viewport_answer(&self, i: usize) -> Result<Value, DataError> {
        let (gpu, a11y) = (self.page.gpu_tier(), self.accessibility_text_size());
        self.viewport_geometry
            .answer(&self.plan, self.resource_row(i), self.viewport, gpu, a11y)
    }
}
