use super::*;
use exact_runner::HostedSource;

impl<D: DataSource> Bridge<HostedSource<D>> {
    /// A guest app's boot, an app a page hosts: from the input buffer, its plan, then its module
    /// receipt and bytecode (`lens`, the last two empty for a Contract app), with no store, secrets, delivery,
    /// executor or presence. It keeps what a page needs: controls, native timers, the live clock and fonts. A plan or
    /// module this Exact cannot run is refused, with the reason in the batch's error (LLP 1217 G1, G8).
    pub fn boot_guest(&mut self, lens: [usize; 3], hooks: Hooks, width: f32, height: f32) -> u32 {
        let [plan, receipt, logic] = lens;
        let Some(input) = plan
            .checked_add(receipt)
            .and_then(|n| n.checked_add(logic))
            .and_then(|n| self.input.get(..n))
        else {
            return self.refuse("guest plan truncated");
        };
        let (bytes, module) = input.split_at(plan);
        let (receipt, logic) = module.split_at(receipt);
        let data = match guest_source(bytes, receipt, logic) {
            Ok(source) => HostedSource::Guest(source),
            Err(e) => return self.refuse(&e),
        };
        let bytes = bytes.to_vec();
        let (measurer, renewed_measures) = self.measurer(&hooks);
        let fonts = self.fonts;
        let fonts_ctx = self.fonts_ctx;
        let control_text = self.control_text;
        let native_timers = self.native_timers;
        let wall = self.live_clock;
        let ctx = hooks.ctx;
        let canvas_text = hooks.canvas_text;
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
                    // A guest's module is loaded at boot, so its first canvas frame is drawn now: it measures its
                    // text as its later frames do, not by estimate
                    if let Some(f) = canvas_text {
                        runner.set_canvas_text(std::sync::Arc::new(
                            crate::canvas_text::CallbackText::new(f, ctx),
                        ));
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

/// A guest's source: `()` for a Contract app, else its TypeScript, admitted, bound to its plan and loaded now, so a
/// module that cannot run refuses the boot and the page shows the app's title in its place
fn guest_source(plan: &[u8], receipt: &[u8], logic: &[u8]) -> Result<Box<dyn DataSource>, String> {
    if logic.is_empty() {
        return match receipt.is_empty() {
            true => Ok(Box::new(())),
            false => Err("guest logic: a module receipt with no bytecode".into()),
        };
    }
    let make = exact_runner::GUEST_LOGIC
        .get()
        .ok_or("this app links no TypeScript, so it runs no guest's")?;
    let receipt = std::str::from_utf8(receipt).map_err(|_| "guest module receipt is not UTF-8")?;
    let mut source =
        make(plan, receipt, logic.to_vec()).map_err(|e| format!("guest logic: {e:?}"))?;
    source.bind(&exact_plan::Plan::decode(plan).map_err(|e| format!("boot: {e:?}"))?);
    source
        .activate()
        .map_err(|e| format!("guest logic: {e:?}"))?;
    Ok(source)
}
