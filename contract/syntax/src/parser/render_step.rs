//! The test step `expect render` (LLP 1144 D10): a budget on what the window
//! gives Core Animation that can cost the render server an offscreen pass, as
//! the agent's `perf render` reads it on iOS.

use super::*;

/// What `expect render` counts: the render inventory's `features`, then its
/// `private` kinds.
const RENDER_KINDS: [&str; 9] = [
    "mask",
    "group",
    "shadow",
    "corner",
    "filter",
    "rasterize",
    "material",
    "backdrop",
    "portal",
];

const USAGE: &str = "`expect render <kind> [in \"<scroller>\"] [except \"<name>\" …] [pixels] == <n>` or `<= <n>`, its parts in that order";

impl Parser {
    /// After `expect render`: the kind, then `in "<scroller>"` (a target, or
    /// `"page"`), `except "<name>" …` (nodes as `perf render` names its rows)
    /// and `pixels`, each optional, then `==` or `<=` and a whole number.
    pub(super) fn expect_render(&mut self, span: Span) -> R<Step> {
        let kind = match self.peek_kind() {
            TokenKind::Ident(w) if RENDER_KINDS.contains(&w.as_str()) => w.clone(),
            other => {
                return self.err(
                    "syntax-expected-step",
                    format!(
                        "`expect render` counts one of `{}`, found {}",
                        RENDER_KINDS.join("`, `"),
                        describe(other)
                    ),
                )
            }
        };
        self.next();
        let scroller = if self.at_ident("in") {
            self.next();
            Some(self.str_lit("a scroller (a target, or \"page\")")?)
        } else {
            None
        };
        let mut except = Vec::new();
        if self.at_ident("except") {
            self.next();
            except.push(self.str_lit("a node's name (as `perf render` prints it)")?);
            while let TokenKind::Str(name) = self.peek_kind().clone() {
                self.next();
                except.push(name);
            }
        }
        let pixels = self.at_ident("pixels");
        if pixels {
            self.next();
        }
        let at_most = if self.eat_punct("<=") {
            true
        } else if self.eat_punct("==") {
            false
        } else {
            return self.err("syntax-expected-step", USAGE);
        };
        let value = match *self.peek_kind() {
            // The most a JSON number holds whole, as the driver reads it
            TokenKind::Number(n)
                if n >= 0.0 && n.fract() == 0.0 && n <= 9_007_199_254_740_991.0 =>
            {
                n as u64
            }
            ref other => {
                return self.err(
                    "syntax-expected-step",
                    format!(
                        "`expect render` compares with a whole number, found {}",
                        describe(other)
                    ),
                )
            }
        };
        self.next();
        Ok(Step::ExpectRender {
            kind,
            scroller,
            except,
            pixels,
            at_most,
            value,
            span,
        })
    }
}
