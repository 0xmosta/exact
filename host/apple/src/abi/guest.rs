use super::*;
impl<D: DataSource> Bridge<D> {
    /// A guest app's boot, an app a page hosts: its plan alone, from the input buffer's first `len`
    /// bytes, with `data` (none for a guest) and no store, secrets, delivery, executor or presence. It keeps what a
    /// page needs: controls, native timers, the live clock and fonts. A plan of another format or schema is refused,
    /// with the reason in the batch's error (LLP 1217 G1, G8).
    pub fn boot_guest(
        &mut self,
        len: usize,
        data: D,
        hooks: Hooks,
        width: f32,
        height: f32,
    ) -> u32 {
        if len > self.input.len() {
            return self.refuse("guest plan truncated");
        }
        let bytes = self.input[..len].to_vec();
        let (measurer, renewed_measures) = self.measurer(&hooks);
        let fonts = self.fonts;
        let fonts_ctx = self.fonts_ctx;
        let control_text = self.control_text;
        let native_timers = self.native_timers;
        let wall = self.live_clock;
        let ctx = hooks.ctx;
        self.links.io = None;
        let links = self.links.clone();
        let launch = self.launch_facts.clone();
        let result = exact_runner::time::launching_with(launch, || {
            Host::boot_stored_after_decode_mode(
                PlanBytes::Copied(&bytes),
                data,
                measurer,
                self.launch_layout.clone(),
                self.boot_viewport(width, height),
                None,
                Vec::new(),
                None,
                None,
                None,
                None,
                "/",
                self.start_on_frame,
                None,
                None,
                None,
                links,
                fonts.map(|callback| (callback, fonts_ctx)),
                None,
                move |runner| {
                    if native_timers {
                        runner.use_native_timers(true);
                        runner.set_live_clock(wall.map(preferences::sampler));
                    }
                    if let Some(callback) = fonts {
                        let stacks = runner.runtime_font_stacks();
                        install_fonts(runner.plan(), &stacks, callback, fonts_ctx);
                    }
                    control_text::prepare(runner, control_text, ctx)
                },
            )
        });
        match result {
            Ok((mut host, batch)) => {
                host.renewed_measures = Some(renewed_measures);
                self.listen_without_io(&mut host, &hooks);
                self.presenter_hooks(&mut host, &hooks);
                self.wake = hooks.wake.map(|w| (w, hooks.wake_ctx));
                self.executor = None;
                let batch = self.replace_host(host, batch);
                self.launch_layout.clear_geometry();
                self.parked.clear();
                self.emit(batch)
            }
            Err(e) => self.refuse(&format!("boot: {e:?}")),
        }
    }
}
