//! Reference monospace measurer ([`MonospaceMeasurer`]) used by kernel tests
//! and headless layouts.

use super::{
    inline_box, AxisOffer, Direction, OverflowWrap, ParagraphStamp, TextEdges, TextMeasureRequest,
    TextMeasurer, TextMetrics, TextStyle,
};

/// Deterministic reference measurer: every glyph advances `advance_em` ems
/// plus letter spacing; a line is `line_height_em` ems unless the style sets
/// one. Wraps at whitespace; `overflow-wrap` can also split over-long words.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonospaceMeasurer {
    /// Glyph advance as a fraction of font size.
    pub advance_em: f32,
    /// Natural line height as a fraction of font size.
    pub line_height_em: f32,
    /// Baseline position as a fraction of line height.
    pub baseline_frac: f32,
}

impl Default for MonospaceMeasurer {
    fn default() -> Self {
        MonospaceMeasurer {
            advance_em: 0.6,
            line_height_em: 1.2,
            baseline_frac: 0.8,
        }
    }
}

impl MonospaceMeasurer {
    fn line_height(&self, style: &TextStyle) -> f32 {
        style
            .used_line_height()
            .unwrap_or(style.font_size * self.line_height_em)
    }

    fn advance(&self, style: &TextStyle) -> f32 {
        style.font_size * self.advance_em + style.letter_spacing
    }
}

#[derive(Debug, Clone, Copy)]
struct Glyph {
    advance: f32,
    /// Extra cloned start room if a wrapped line begins at this glyph.
    start_extra: f32,
    /// Extra cloned end room if a line breaks immediately after this glyph.
    end_extra: f32,
}

#[derive(Debug, Clone)]
enum Token {
    Word {
        glyphs: Vec<Glyph>,
    },
    Space {
        width: f32,
    },
    Break,
    Box {
        width: f32,
        above: f32,
        below: f32,
        start_extra: f32,
        end_extra: f32,
    },
}

impl MonospaceMeasurer {
    /// @ref LLP 1043.000 §3 D5–D6 — flow around exclusions through the shared
    /// walker over this measurer's advances, as the hosts do over theirs.
    fn flow(&self, request: &TextMeasureRequest<'_>, width: f32) -> TextMetrics {
        let strut = &request.paragraph.strut;
        let mut line_height = self.line_height(strut);
        let mut text = String::new();
        let mut ends = Vec::with_capacity(request.runs.len());
        for run in request.runs {
            let start = text.len();
            text.push_str(&run.text);
            let last = text[start..]
                .char_indices()
                .last()
                .map_or(start, |(i, _)| start + i);
            ends.push((start, last, text.len(), self.advance(&run.style), run.edges));
            line_height = line_height.max(self.line_height(&run.style));
        }
        let mut measure = |range: std::ops::Range<usize>| {
            text[range.clone()]
                .char_indices()
                .map(|(i, _)| {
                    let at = range.start + i;
                    ends.iter().find(|r| at < r.2).map_or(
                        0.0,
                        |&(first, last, _, advance, edges)| {
                            advance
                                + if at == first { edges.start } else { 0.0 }
                                + if at == last { edges.end } else { 0.0 }
                        },
                    )
                })
                .sum::<f32>()
        };
        let prepared = exact_textflow::Prepared::new(
            &text,
            exact_textflow::Options {
                white_space: request.paragraph.white_space.model(),
                overflow_wrap: match request.paragraph.overflow_wrap {
                    OverflowWrap::Normal => exact_textflow::OverflowWrap::Normal,
                    OverflowWrap::BreakWord => exact_textflow::OverflowWrap::BreakWord,
                    OverflowWrap::Anywhere => exact_textflow::OverflowWrap::Anywhere,
                },
                hyphen_advance: self.advance(strut),
            },
            &mut measure,
        );
        let mut fragments = Vec::new();
        let result = exact_textflow::flow(
            &prepared,
            request.exclusions,
            &exact_textflow::FlowOptions {
                direction: match request.paragraph.direction {
                    Direction::Ltr => exact_textflow::Direction::Ltr,
                    Direction::Rtl => exact_textflow::Direction::Rtl,
                },
                width,
                line_height,
                min_fragment: strut.font_size * exact_textflow::MIN_FRAGMENT_EM,
                max_lines: request.paragraph.line_clamp,
            },
            &mut fragments,
        );
        TextMetrics {
            width: fragments.iter().map(|f| f.x + f.width).fold(0.0, f32::max),
            height: result.height,
            // No line, no first baseline
            pending: false,
            first_baseline: (!fragments.is_empty()).then_some(line_height * self.baseline_frac),
        }
    }
}

impl TextMeasurer for MonospaceMeasurer {
    /// Lines wrap at the width alone; the height offered is never read.
    fn height_free(&self) -> bool {
        true
    }
    fn measure(&mut self, request: &TextMeasureRequest<'_>) -> TextMetrics {
        let metrics = self.measure_lines(request);
        self.trim(request, metrics).1
    }

    fn lines(
        &mut self,
        stamp: &ParagraphStamp,
        request: &TextMeasureRequest<'_>,
        bottoms: &mut Vec<f32>,
    ) {
        self.line_bottoms(stamp, request, bottoms);
        // A trimmed paragraph's lines move up by the top's cut, and the last
        // ends at the trimmed height, as its measurement does.
        if request.paragraph.text_box_trim != crate::TextBoxTrim::None {
            let measured = self.measure_lines(request);
            let (top, metrics) = self.trim(request, measured);
            for b in bottoms.iter_mut() {
                *b = (*b - top).min(metrics.height);
            }
            if let Some(last) = bottoms.last_mut() {
                *last = metrics.height;
            }
        }
    }

    fn inline_boxes(
        &mut self,
        _stamp: &ParagraphStamp,
        request: &TextMeasureRequest<'_>,
        origins: &mut Vec<(f32, f32)>,
    ) {
        if request.exclusions.is_empty() {
            self.box_origins(request, origins);
        }
    }
}

impl MonospaceMeasurer {
    /// `text-box-trim` on a measurement: the cut off its top, and the
    /// trimmed metrics.
    fn trim(
        &mut self,
        request: &TextMeasureRequest<'_>,
        metrics: TextMetrics,
    ) -> (f32, TextMetrics) {
        let p = &request.paragraph;
        // Trim nothing without a line: CSS trims a formatted line's edges
        let Some(baseline) = metrics.first_baseline else {
            return (0.0, metrics);
        };
        if p.text_box_trim == crate::TextBoxTrim::None {
            return (0.0, metrics);
        }
        // The reference face: cap height 0.7 em and x-height 0.5 em above the
        // baseline, its ascent and descent the line box's.
        // The edges are the root inline box's, the paragraph's own font
        // (Inline Layout 3 §4.2); the line box is every run's.
        let mut line = self.line_height(&p.strut);
        let size = p.strut.font_size;
        for run in request.runs {
            line = line.max(self.line_height(&run.style));
        }
        let last = metrics.height - line + line * self.baseline_frac;
        let edges = TextEdges {
            text_over: 0.0,
            cap_over: baseline - 0.7 * size,
            ex_over: baseline - 0.5 * size,
            alphabetic_under: last,
            text_under: metrics.height,
        };
        p.trimmed(metrics, edges)
    }
}

/// One line of the reference measurer's layout: its width, and how far its
/// box reaches above and below its baseline.
#[derive(Debug, Clone, Copy)]
struct MonoLine {
    width: f32,
    above: f32,
    below: f32,
}

/// The reference measurer's lines, and where each inline box went: its line
/// and its x there, with its height above the baseline.
struct MonoLayout {
    lines: Vec<MonoLine>,
    /// Each box's line (past the last when `line-clamp` cut it), x and
    /// height above the baseline.
    boxes: Vec<(usize, f32, f32)>,
    /// Each line's bottom: whole line heights, so a paragraph without a box
    /// measures as one line height times its lines, plus what each box
    /// added to its line.
    bottoms: Vec<f32>,
}

impl MonospaceMeasurer {
    fn measure_lines(&mut self, request: &TextMeasureRequest<'_>) -> TextMetrics {
        if let AxisOffer::Definite(width) = request.width {
            if !request.exclusions.is_empty() {
                return self.flow(request, width);
            }
        }
        let Some(laid) = self.lay_out(request) else {
            return TextMetrics::default();
        };
        // Lines never exceed the limit except for a single unbreakable word,
        // which legitimately overflows — so the widest line is the width.
        TextMetrics {
            width: laid.lines.iter().map(|l| l.width).fold(0f32, f32::max),
            height: laid.bottoms.last().copied().unwrap_or(0.0),
            pending: false,
            first_baseline: laid.lines.first().map(|l| l.above),
        }
    }

    /// The reference face's edges at `style` (LLP 1011.002): its ascent and
    /// descent split its line height at the baseline, its x-height half an em.
    fn edges(&self, style: &TextStyle) -> inline_box::FontEdges {
        let line = self.line_height(style);
        inline_box::FontEdges {
            ascent: line * self.baseline_frac,
            descent: line * (1.0 - self.baseline_frac),
            x_height: style.font_size * 0.5,
        }
    }

    fn lay_out(&mut self, request: &TextMeasureRequest<'_>) -> Option<MonoLayout> {
        let white_space = request.paragraph.white_space.model();
        // CSS collapsing first, as every native engine now does (LLP 1053 G5).
        let collapsed = exact_textflow::collapse(request.runs, white_space);
        // Tokenize across runs. A word may span runs; its width accumulates.
        let mut tokens: Vec<Token> = Vec::new();
        let mut line_height = self.line_height(&request.paragraph.strut);
        let mut pending_word: Vec<Glyph> = Vec::new();
        let mut any_text = false;
        let mut boxes = 0;
        for (index, run) in request.runs.iter().enumerate() {
            if let Some(b) = run.inline {
                // An inline box is a word of its own: lines break around it.
                any_text = true;
                if !pending_word.is_empty() {
                    tokens.push(Token::Word {
                        glyphs: std::mem::take(&mut pending_word),
                    });
                }
                let above = b.ascent(self.edges(&run.style));
                tokens.push(Token::Box {
                    width: b.width,
                    above,
                    below: b.height - above,
                    start_extra: run.clone_edges.join_start,
                    end_extra: run.clone_edges.join_end,
                });
                boxes += 1;
                continue;
            }
            line_height = line_height.max(self.line_height(&run.style));
            let text = collapsed
                .as_ref()
                .map_or(&*run.text, |c| c.runs[index].as_str());
            let count = text.chars().count();
            for (i, ch) in text.chars().enumerate() {
                any_text = true;
                // Its boxes' edges ride on its first and last glyphs, as a kern does.
                let advance = self.advance(&run.style)
                    + if i == 0 { run.edges.start } else { 0.0 }
                    + if i + 1 == count { run.edges.end } else { 0.0 };
                let start_extra = if i == 0 {
                    run.clone_edges.join_start
                } else {
                    run.clone_edges.start
                };
                let end_extra = if i + 1 == count {
                    run.clone_edges.join_end
                } else {
                    run.clone_edges.end
                };
                if ch == '\n' {
                    if !pending_word.is_empty() {
                        tokens.push(Token::Word {
                            glyphs: std::mem::take(&mut pending_word),
                        });
                    }
                    tokens.push(Token::Break);
                } else if ch.is_whitespace() {
                    if !pending_word.is_empty() {
                        tokens.push(Token::Word {
                            glyphs: std::mem::take(&mut pending_word),
                        });
                    }
                    tokens.push(Token::Space { width: advance });
                } else {
                    pending_word.push(Glyph {
                        advance,
                        start_extra,
                        end_extra,
                    });
                }
            }
        }
        if !pending_word.is_empty() {
            tokens.push(Token::Word {
                glyphs: pending_word,
            });
        }
        if !any_text {
            return None;
        }

        // Lay lines out under the offer.
        let limit = match request.width {
            _ if !white_space.wraps() => None,
            AxisOffer::Definite(w) => Some(w.max(0.0)),
            AxisOffer::MaxContent => None,
            AxisOffer::MinContent => Some(0.0),
        };
        let breaks_words = request.paragraph.overflow_wrap != OverflowWrap::Normal
            && (!matches!(request.width, AxisOffer::MinContent)
                || request.paragraph.overflow_wrap == OverflowWrap::Anywhere);
        let empty = MonoLine {
            width: 0.0,
            above: line_height * self.baseline_frac,
            below: line_height * (1.0 - self.baseline_frac),
        };
        let mut lines: Vec<MonoLine> = vec![empty];
        let mut placed = Vec::with_capacity(boxes);
        let mut trailing_space = 0f32;
        let mut line_has_content = false;
        let mut last_end_extra = 0f32;
        for token in tokens {
            match token {
                Token::Break => {
                    if let Some(current) = lines.last_mut() {
                        current.width = current.width - trailing_space + last_end_extra;
                    }
                    lines.push(empty);
                    trailing_space = 0.0;
                    line_has_content = false;
                    last_end_extra = 0.0;
                }
                Token::Space { width } => {
                    if let Some(current) = lines.last_mut() {
                        if line_has_content {
                            current.width += width;
                            trailing_space += width;
                        }
                    }
                }
                Token::Box {
                    width,
                    above,
                    below,
                    start_extra,
                    end_extra,
                } => {
                    let current = lines.last_mut().expect("one line exists");
                    if limit.is_some_and(|max| {
                        line_has_content && current.width + width + end_extra > max
                    }) {
                        current.width = current.width - trailing_space + last_end_extra;
                        lines.push(empty);
                        line_has_content = false;
                    }
                    trailing_space = 0.0;
                    let at = lines.len() - 1;
                    let current = &mut lines[at];
                    if !line_has_content && at > 0 {
                        current.width += start_extra;
                    }
                    placed.push((at, current.width, above));
                    current.width += width;
                    current.above = current.above.max(above);
                    current.below = current.below.max(below);
                    line_has_content = true;
                    last_end_extra = end_extra;
                }
                Token::Word { glyphs } => {
                    let width: f32 = glyphs.iter().map(|g| g.advance).sum();
                    let word_start = glyphs.first().map_or(0.0, |g| g.start_extra);
                    let word_end = glyphs.last().map_or(0.0, |g| g.end_extra);
                    let current = lines.last_mut().expect("one line exists");
                    if limit.is_some_and(|max| {
                        line_has_content && current.width + width + word_end > max
                    }) {
                        current.width = current.width - trailing_space + last_end_extra;
                        lines.push(empty);
                        line_has_content = false;
                    }
                    trailing_space = 0.0;
                    let start_in = if !line_has_content && lines.len() > 1 {
                        word_start
                    } else {
                        0.0
                    };
                    if breaks_words && limit.is_some_and(|max| start_in + width + word_end > max) {
                        for glyph in glyphs {
                            let at = lines.len() - 1;
                            let current = &mut lines[at];
                            if limit.is_some_and(|max| {
                                line_has_content
                                    && current.width + glyph.advance + glyph.end_extra > max
                            }) {
                                current.width += last_end_extra;
                                lines.push(MonoLine {
                                    width: glyph.start_extra + glyph.advance,
                                    ..empty
                                });
                            } else {
                                if !line_has_content && at > 0 {
                                    current.width += glyph.start_extra;
                                }
                                current.width += glyph.advance;
                            }
                            line_has_content = true;
                            last_end_extra = glyph.end_extra;
                        }
                    } else {
                        let at = lines.len() - 1;
                        let current = &mut lines[at];
                        if !line_has_content && at > 0 {
                            current.width += word_start;
                        }
                        current.width += width;
                        line_has_content = true;
                        last_end_extra = word_end;
                    }
                }
            }
        }
        if let Some(last) = lines.last_mut() {
            last.width -= trailing_space;
        }
        let max_lines = request.paragraph.line_clamp;
        if max_lines > 0 && lines.len() > max_lines as usize {
            lines.truncate(max_lines as usize);
        }
        let mut grown = 0.0;
        let bottoms = (lines.iter().enumerate())
            .map(|(i, l)| {
                grown += (l.above - empty.above) + (l.below - empty.below);
                line_height * (i + 1) as f32 + grown
            })
            .collect();
        Some(MonoLayout {
            lines,
            boxes: placed,
            bottoms,
        })
    }

    /// Each line's bottom, from the lines the measure laid out.
    fn line_bottoms(
        &mut self,
        _stamp: &ParagraphStamp,
        request: &TextMeasureRequest<'_>,
        bottoms: &mut Vec<f32>,
    ) {
        if !request.exclusions.is_empty() {
            // Flowed lines are each one line height.
            let height = self.measure_lines(request).height;
            let line_height = request
                .runs
                .iter()
                .map(|run| self.line_height(&run.style))
                .fold(self.line_height(&request.paragraph.strut), f32::max);
            if line_height > 0.0 {
                let count = (height / line_height).round() as usize;
                bottoms.extend((1..=count).map(|i| line_height * i as f32));
            }
        } else if let Some(laid) = self.lay_out(request) {
            bottoms.extend(laid.bottoms);
        }
    }

    /// Each inline box's top left, as [`TextMeasurer::inline_boxes`] asks.
    fn box_origins(&mut self, request: &TextMeasureRequest<'_>, origins: &mut Vec<(f32, f32)>) {
        let Some(laid) = self.lay_out(request) else {
            return;
        };
        let measured = self.measure_lines(request);
        let (top, _) = self.trim(request, measured);
        for &(index, x, above) in &laid.boxes {
            let Some(line) = laid.lines.get(index) else {
                origins.push((f32::NAN, f32::NAN));
                continue;
            };
            origins.push((x, laid.bottoms[index] - line.below - above - top));
        }
    }
}
