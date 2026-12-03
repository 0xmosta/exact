use super::{Causes, Context2d, Record, ViewId};

impl Record {
    pub(super) fn reject_lost(
        &mut self,
        view: ViewId,
        seq: u64,
        retired: &mut Vec<(u64, u32)>,
        log: &mut dyn FnMut(String),
    ) -> bool {
        let rejected_seq = self.rejected_seq;
        let retry = self.reject(
            view,
            seq,
            "the source lost the generation's recorder".into(),
            retired,
            log,
        );
        if retry {
            // A pending capture can still use the retry's drawing.
            self.rejected_seq = rejected_seq;
        }
        retry
    }

    pub(super) fn reject(
        &mut self,
        view: ViewId,
        seq: u64,
        error: String,
        retired: &mut Vec<(u64, u32)>,
        log: &mut dyn FnMut(String),
    ) -> bool {
        log(format!(
            "canvas {view} ({}): {error}; a new generation starts",
            self.surface
        ));
        // After consecutive rejections, wait for another cause.
        let retry = !self.last_reply_rejected;
        if retry {
            self.causes = self.causes.with(Causes::SIZE);
        }
        self.last_reply_rejected = true;
        self.error = Some(error);
        self.in_flight = None;
        self.wants_frame = false;
        retired.push((self.lifetime, self.generation));
        self.generation += 1;
        self.completion = None;
        self.applied_seq = 0;
        self.rejected_seq = seq;
        self.fresh = true;
        self.ctx = Context2d::new();
        self.gradients.clear();
        retry
    }
}
