use super::*;

impl<D: DataSource> Host<D> {
    /// Fulfill each reply as its own transaction, then present one batch
    /// (LLP 1162 D3). A returned error ends fulfillment; prior transactions stand.
    pub fn fulfill_all(
        &mut self,
        outcomes: impl IntoIterator<Item = crate::executor::pump::Completion>,
        now_ms: f64,
    ) -> String {
        let mut outcomes = outcomes.into_iter();
        self.fulfill_ready(|_| outcomes.next(), now_ms)
    }

    pub(crate) fn fulfill_ready(
        &mut self,
        mut next: impl FnMut(&mut Runner<D>) -> Option<crate::executor::pump::Completion>,
        now_ms: f64,
    ) -> String {
        self.now_ms = now_ms.max(self.now_ms);
        let (batch, intersect_error, announced, failed) = if self.holds_told.quit_drain {
            // During close/quit drain, deliver in-flight replies without running
            // unrelated intersection observers or announced device/module actions.
            (Batch::new(), None, Vec::new(), None)
        } else {
            // Native blocks and covers arrive after the previous batch was applied.
            // Diagnose that layout before any reply changes the tree again.
            self.journal_route_overflow();
            // Sample the presented batch's authored scroll before this pump changes geometry.
            let (batch, intersect_error) = self.intersect_round(Batch::new(), None);
            // Announced topics first: what the device said before these replies.
            let (announced, failed) = self.runner.apply_announced();
            (batch, intersect_error, announced, failed)
        };
        let mut error = failed.map(|e| format!("{e:?}"));
        let mut receipts: Vec<Timed> = announced
            .into_iter()
            .map(|receipt| Timed {
                at_ms: self.now_ms,
                receipt,
            })
            .collect();
        while let Some((ticket, outcome, timing)) = next(&mut self.runner) {
            let preload = self.preloads.as_ref().and_then(|p| p.fulfilled(ticket));
            match self.runner.fulfill_measured(ticket, outcome, timing) {
                Ok(Some(receipt)) => {
                    self.preload_content.extend(preload);
                    receipts.push(Timed {
                        at_ms: self.now_ms,
                        receipt,
                    });
                }
                Ok(None) => {}
                Err(e) => {
                    error = Some(format!("{e:?}"));
                    break;
                }
            }
        }
        // Lay out only what the commits move: blocks and covers, which move the tree too, lay out as they arrive
        self.in_inert_entry(|host| host.commit_into(&receipts, error.or(intersect_error), batch))
    }
}
