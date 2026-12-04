//! Keyboard geometry test steps: `keyboard height <points|clear>` and
//! `await keyboard overlap` / `await keyboard no overlap` (LLP 1039 D11).

use super::*;

impl Parser {
    /// `keyboard height <points|clear>`: finite logical points `>= 0`, or `clear`.
    pub(super) fn keyboard_step(&mut self, span: Span) -> R<Step> {
        if !self.at_ident("height") {
            return self.err(
                "syntax-expected-step",
                "`keyboard` takes `height <points>` or `height clear`",
            );
        }
        self.next();
        if self.at_ident("clear") {
            self.next();
            return Ok(Step::KeyboardHeight { points: None, span });
        }
        let points =
            self.step_number("a finite keyboard height in logical points (0 or more), or `clear`")?;
        if !points.is_finite() || points < 0.0 {
            return self.err(
                "syntax-expected-step",
                "`keyboard height` takes a finite number of logical points from 0 up, or `clear`",
            );
        }
        Ok(Step::KeyboardHeight {
            points: Some(points),
            span,
        })
    }

    /// `await keyboard overlap` or `await keyboard no overlap`.
    pub(super) fn await_step(&mut self, span: Span) -> R<Step> {
        if !self.at_ident("keyboard") {
            return self.err(
                "syntax-expected-step",
                "`await` takes `keyboard overlap` or `keyboard no overlap`",
            );
        }
        self.next();
        let overlap = if self.at_ident("overlap") {
            self.next();
            true
        } else if self.at_ident("no") {
            self.next();
            if !self.at_ident("overlap") {
                return self.err(
                    "syntax-expected-step",
                    "`await keyboard no` takes `overlap`: write `await keyboard no overlap`",
                );
            }
            self.next();
            false
        } else {
            return self.err(
                "syntax-expected-step",
                "`await keyboard` takes `overlap` or `no overlap`",
            );
        };
        Ok(Step::AwaitKeyboard { overlap, span })
    }
}
