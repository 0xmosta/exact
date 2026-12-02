use super::*;

impl<D: DataSource> Bridge<D> {
    /// Read the first root's literal viewport policy without settling a runner.
    /// A zero length selects the embedded plan; otherwise read the input buffer.
    pub fn plan_covers_viewport(&self, len: usize, embedded: &'static [u8]) -> bool {
        self.plan_launch_viewport_flags(len, embedded) & 1 != 0
    }

    /// Launch viewport policy bitmask read from the first unconditional root
    /// before boot: bit 0 is `viewport-fit="cover"`, bit 1 is a navigation
    /// root (`navigationBack`) whose native container takes the whole view.
    pub fn plan_launch_viewport_flags(&self, len: usize, embedded: &'static [u8]) -> u32 {
        let bytes = if len == 0 {
            embedded
        } else if let Some(bytes) = self.input.get(..len) {
            bytes
        } else {
            return 0;
        };
        let Ok(plan) = exact_plan::Plan::decode(bytes) else {
            return 0;
        };
        let Some(root) = plan
            .nodes
            .iter()
            .filter(|n| n.parent.is_none() && n.arm.is_none())
            .min_by_key(|n| n.order)
        else {
            return 0;
        };
        // A preceding conditional root cannot be selected without app state.
        if plan
            .regions
            .iter()
            .any(|r| r.parent.is_none() && r.arm.is_none() && r.order < root.order)
        {
            return 0;
        }
        let mut cover = false;
        let mut nav_root = false;
        for b in plan
            .bindings
            .iter()
            .skip(root.bindings.start as usize)
            .take(root.bindings.len as usize)
        {
            if b.kind != exact_plan::BindingKind::Prop {
                continue;
            }
            if b.id == exact_kernel::PropId::ViewportFit as u16 {
                use exact_plan::Opcode;
                cover = match plan.read_code(plan.code(b.expr)).0 {
                    [op, a, b, c, d, ret]
                        if *op == Opcode::Str as u8 && *ret == Opcode::Return as u8 =>
                    {
                        plan.str(exact_plan::StrId(u32::from_le_bytes([*a, *b, *c, *d]))) == "cover"
                    }
                    _ => false,
                };
            } else if b.id == exact_kernel::PropId::NavigationBack as u16 {
                nav_root = true;
            }
        }
        u32::from(cover) | (u32::from(nav_root) << 1)
    }

    /// `exact_host_back`: the platform's own Back from visit `id` (LLP 1115
    /// D5), a batch.
    pub fn host_back(&mut self, id: u64, now_ms: f64) -> u32 {
        let out = match self.host.as_mut() {
            Some(h) => h.host_back(id, now_ms),
            None => not_booted(),
        };
        self.emit(out)
    }

    /// Complete a Back-history jump between visit identities.
    pub fn host_back_to(&mut self, source: u64, destination: u64, now_ms: f64) -> u32 {
        let out = self
            .host
            .as_mut()
            .map_or_else(not_booted, |h| h.host_back_to(source, destination, now_ms));
        self.emit(out)
    }

    /// Build the tab panels the input buffer names, comma-separated view
    /// ids, selecting none (`Runner::build_tabs`, LLP 1075.003 §9.14), a batch.
    pub fn build_tabs(&mut self, len: usize, now_ms: f64) -> u32 {
        let panels: Vec<u32> = String::from_utf8_lossy(&self.input[..len.min(self.input.len())])
            .split(',')
            .filter_map(|id| id.trim().parse().ok())
            .collect();
        let out = self.host.as_mut().map_or_else(not_booted, |h| {
            h.own_navigation(now_ms, |runner| runner.build_tabs(&panels).map(Some))
        });
        self.emit(out)
    }

    /// Follow the UTF-8 location in the owned input buffer.
    pub fn host_go(&mut self, len: usize, now_ms: f64) -> u32 {
        let location = String::from_utf8_lossy(&self.input[..len.min(self.input.len())]);
        let out = self
            .host
            .as_mut()
            .map_or_else(not_booted, |h| h.host_go(&location, now_ms));
        self.emit(out)
    }

    /// Make the UTF-8 location in the input buffer the window's only visit
    /// (LLP 1030.004 D2), a batch.
    pub fn host_root(&mut self, len: usize, now_ms: f64) -> u32 {
        let location = String::from_utf8_lossy(&self.input[..len.min(self.input.len())]);
        let out = self
            .host
            .as_mut()
            .map_or_else(not_booted, |h| h.host_root(&location, now_ms));
        self.emit(out)
    }

    /// `exact_route_part`: the entrance (`exit` 0) or exit (1) route `view`
    /// declares, posed for a box `width` by `height` points
    /// (`Host::route_part`, LLP 1013.001 D1), JSON in the output buffer;
    /// returns its length.
    pub fn route_part(&mut self, view: u32, exit: u32, width: f64, height: f64) -> u32 {
        let out = (self.host.as_ref()).map_or_else(
            || "null".into(),
            |h| h.route_part(view, exit != 0, (width, height)),
        );
        self.emit(out)
    }

    /// Deliver native Forward at the navigation root, a batch.
    pub fn host_forward(&mut self, root: u32, now_ms: f64) -> u32 {
        let out = self
            .host
            .as_mut()
            .map_or_else(not_booted, |h| h.host_forward(root, now_ms));
        self.emit(out)
    }
}
