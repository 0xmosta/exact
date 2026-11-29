//! A drag's formatted text (LLP 1094.000 D19): `escapeHtml`, the only way
//! data enters `html=`, the subset the compiler reads of the author's markup,
//! and the canonical form the commit hands every host. `host/web-js/roster.js`
//! ports `escapeHtml` and `host/web-js/drag-html.js` the canonical form, for
//! the page.
//!
//! The compiler reads each piece of markup (a literal, a template, an arm) as
//! [`read_piece`] does, its interpolations [`Hole`]s; the commit reads the
//! bound value whole with [`canonical_html`]. Both take the same tokens and
//! the same nesting rule, so what the compiler admits the commit reads.

/// `text` as HTML's text and quoted attribute values take it: `&`, `<`,
/// `>`, `"` and `'` written as `&amp;`, `&lt;`, `&gt;`, `&quot;` and
/// `&#39;`, every other character as it is.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_escaped(&mut out, c);
    }
    out
}

fn push_escaped(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        _ => out.push(c),
    }
}

/// One part of a piece of markup as the compiler sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part<'a> {
    /// Literal markup.
    Text(&'a str),
    /// An interpolation.
    Hole(Hole),
}

/// What an interpolation of `html=` gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hole {
    /// Escaped text, a number or a boolean: it stands in text or in a quoted
    /// `href`, `src` or `alt`.
    Text,
    /// Markup, which [`read_piece`]'s caller reads as its own piece, given
    /// the elements around it; it stands in text.
    Markup(usize),
}

/// The elements open around a place in the markup.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Around {
    /// Inside a `p`.
    pub p: bool,
    /// Inside `b`, `strong`, `i` or `em`.
    pub inline: bool,
    /// Inside an `a`.
    pub a: bool,
}

/// Reads one piece of `html=`'s markup as the compiler does (LLP 1094.000
/// D19): the subset's elements and attributes, the character references it
/// reads, where each interpolation stands, and that the piece closes what
/// it opens under the nesting rule, given `around`. Each markup hole is read
/// by `nested` with the elements around it. The error is the refusal's text.
pub fn read_piece(
    parts: &[Part],
    around: Around,
    nested: &mut dyn FnMut(usize, Around) -> Result<(), String>,
) -> Result<(), String> {
    let mut nest = Nest::new(around);
    for token in tokens(parts)? {
        match token {
            Token::Hole(Hole::Markup(at)) => nested(at, nest.around())?,
            token => nest.take(&token)?,
        }
    }
    nest.end()
}

/// A drag's formatted text as the commit hands it to the hosts, and why each
/// part it left out was refused.
#[derive(Debug, Default, PartialEq)]
pub struct Canonical {
    /// The canonical form; empty when the whole was refused.
    pub html: String,
    /// The refusals, each a journal line's text after `drag: refused: `.
    pub refused: Vec<String>,
}

/// The canonical form of a bound `html=` (LLP 1094.000 D19): only `p`,
/// `br`, `b`, `i`, `a href` and `img src alt`, `strong` as `b` and `em` as
/// `i`, inline runs at the top in a `p` of their own, whitespace collapsed
/// as `white-space: normal` lays it out, C0 controls but whitespace and
/// U+007F dropped, text and attributes escaped. A picture's `src` is one of
/// `files`, each at most once and in their order, or, while `files` as
/// bound are empty (`no_files`), one of `pictures`; a link's `href` is an
/// absolute `http:` or `https:` URL. A refused picture is left out and a
/// refused link's text kept; markup outside the subset or the nesting rule,
/// or pictures of the files out of order, refuse the whole.
pub fn canonical_html(
    markup: &str,
    files: &[&str],
    pictures: &[&str],
    no_files: bool,
) -> Canonical {
    let mut refused = Vec::new();
    let whole = |why: String| Canonical {
        html: String::new(),
        refused: vec![format!("html: {why}; the drag carries no formatted text")],
    };
    let tokens = match tokens(&[Part::Text(markup)]) {
        Ok(tokens) => tokens,
        Err(why) => return whole(why),
    };
    let mut nest = Nest::new(Around::default());
    let mut out = Writer::default();
    let mut last_file: Option<usize> = None;
    // A link refused keeps its text: its end tag is left out with it
    let mut links: Vec<bool> = Vec::new();
    for token in &tokens {
        if let Err(why) = nest.take(token) {
            return whole(why);
        }
        match token {
            Token::Text(text) => out.text(text),
            Token::Hole(_) => {}
            Token::Start(tag, attrs) => match tag {
                Tag::P => out.open_p(),
                Tag::Br => out.br(),
                Tag::B | Tag::I => out.inline(if *tag == Tag::B { "<b>" } else { "<i>" }),
                Tag::A => {
                    let href = attr(attrs, Attr::Href);
                    let refusal = if href.is_empty() {
                        Some("it is empty")
                    } else {
                        crate::http_url_refusal(href)
                    };
                    match refusal {
                        None => {
                            out.inline(&format!("<a href=\"{}\">", escape_html(href)));
                            links.push(true);
                        }
                        Some(why) => {
                            refused.push(format!("html: a link is not an absolute http: or https: URL ({why}), so its text goes without it"));
                            links.push(false);
                        }
                    }
                }
                Tag::Img => {
                    let (src, alt) = (attr(attrs, Attr::Src), attr(attrs, Attr::Alt));
                    let file = files.iter().position(|f| *f == src);
                    if let Some(at) = file {
                        if last_file.is_some_and(|last| at <= last) {
                            return whole(format!("the picture of {src:?} comes again, or before a picture of a file listed ahead of it in `files=`"));
                        }
                        last_file = Some(at);
                    }
                    if file.is_some() || (no_files && pictures.contains(&src)) {
                        let alt = if alt.is_empty() {
                            String::new()
                        } else {
                            format!(" alt=\"{}\"", escape_html(alt))
                        };
                        out.inline(&format!("<img src=\"{}\"{alt}>", escape_html(src)));
                    } else {
                        refused.push(format!("html: the picture {src:?} is none of the drag's files or pictures, so it is left out"));
                    }
                }
            },
            Token::End(tag) => match tag {
                Tag::P => out.close_p(),
                Tag::B => out.inline("</b>"),
                Tag::I => out.inline("</i>"),
                Tag::A => {
                    if links.pop() == Some(true) {
                        out.inline("</a>");
                    }
                }
                Tag::Br | Tag::Img => {}
            },
        }
    }
    if let Err(why) = nest.end() {
        return whole(why);
    }
    Canonical {
        html: out.finish(),
        refused,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tag {
    P,
    Br,
    B,
    I,
    A,
    Img,
}

impl Tag {
    fn named(name: &str) -> Option<Tag> {
        Some(match name {
            "p" => Tag::P,
            "br" => Tag::Br,
            "b" | "strong" => Tag::B,
            "i" | "em" => Tag::I,
            "a" => Tag::A,
            "img" => Tag::Img,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Tag::P => "p",
            Tag::Br => "br",
            Tag::B => "b",
            Tag::I => "i",
            Tag::A => "a",
            Tag::Img => "img",
        }
    }

    fn void(self) -> bool {
        matches!(self, Tag::Br | Tag::Img)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Attr {
    Href,
    Src,
    Alt,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Text(String),
    Hole(Hole),
    Start(Tag, Vec<(Attr, String)>),
    End(Tag),
}

const SUBSET: &str = "`p`, `br`, `b`, `strong`, `i`, `em`, `a href` and `img src alt`";

fn attr(attrs: &[(Attr, String)], want: Attr) -> &str {
    attrs
        .iter()
        .find(|(a, _)| *a == want)
        .map_or("", |(_, v)| v.as_str())
}

/// The pieces' tokens: text with its character references read, the
/// subset's tags with their attributes, and the holes, each where it may
/// stand. A hole in an attribute's value stands for escaped text there.
fn tokens(parts: &[Part]) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut at = 0;
    while at < parts.len() {
        match parts[at] {
            Part::Hole(hole) => {
                if !text.is_empty() {
                    out.push(Token::Text(std::mem::take(&mut text)));
                }
                out.push(Token::Hole(hole));
                at += 1;
            }
            Part::Text(s) => {
                let mut rest = s;
                while let Some(c) = rest.chars().next() {
                    match c {
                        // What follows a part, data or another piece, could join a `<` into a tag
                        '<' if rest.len() == 1 => {
                            return Err("ends a piece of markup with `<`, which what follows could join into a tag; write `&lt;`".into());
                        }
                        '<' if rest[1..].starts_with(|n: char| {
                            n.is_ascii_alphabetic() || n == '/' || n == '!'
                        }) =>
                        {
                            if !text.is_empty() {
                                out.push(Token::Text(std::mem::take(&mut text)));
                            }
                            let (token, used) = tag(parts, at, rest)?;
                            out.push(token);
                            at = used.0;
                            rest = used.1;
                            continue;
                        }
                        '&' => {
                            let (c, len) = reference(rest)?;
                            text.push_str(&c);
                            rest = &rest[len..];
                            continue;
                        }
                        _ => text.push(c),
                    }
                    rest = &rest[c.len_utf8()..];
                }
                at += 1;
            }
        }
    }
    if !text.is_empty() {
        out.push(Token::Text(text));
    }
    Ok(out)
}

/// A character reference at `s`'s start, or a lone `&`, as the text it
/// reads and the bytes it took.
fn reference(s: &str) -> Result<(String, usize), String> {
    let body = &s[1..];
    if let Some(num) = body.strip_prefix('#') {
        let (digits, radix) = match num.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16),
            None => (num, 10),
        };
        let end = digits
            .find(|c: char| !c.is_digit(radix))
            .unwrap_or(digits.len());
        if end > 0 && digits[end..].starts_with(';') {
            let code = u32::from_str_radix(&digits[..end], radix)
                .ok()
                .and_then(char::from_u32);
            let c = code.filter(|c| *c != '\0').unwrap_or('\u{FFFD}');
            return Ok((c.to_string(), 1 + (num.len() - digits.len()) + 1 + end + 1));
        }
        return Ok(("&".into(), 1));
    }
    let end = body
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(body.len());
    if end == 0 || !body[end..].starts_with(';') {
        return Ok(("&".into(), 1));
    }
    let c = match &body[..end] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        name => return Err(format!("writes `&{name};`, which a drag's formatted text does not read; write the character itself, or its numeric reference")),
    };
    Ok((c.to_string(), 1 + end + 1))
}

/// The tag at the start of `rest`, in part `at`, and where reading goes on:
/// the part and the rest of its text. A tag lies in one literal part, but
/// for a quoted attribute value, which may hold escaped text's holes.
fn tag<'p>(
    parts: &[Part<'p>],
    at: usize,
    rest: &'p str,
) -> Result<(Token, (usize, &'p str)), String> {
    let s = &rest[1..];
    if s.starts_with('!') {
        return Err(
            "has a comment or a declaration (`<!…>`), which a drag's formatted text does not carry"
                .into(),
        );
    }
    let (closing, s) = match s.strip_prefix('/') {
        Some(s) => (true, s),
        None => (false, s),
    };
    let end = s
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(s.len());
    let name = s[..end].to_ascii_lowercase();
    let tag = Tag::named(&name).ok_or_else(|| {
        format!("has a `{name}`, which a drag's formatted text does not carry. It takes {SUBSET}")
    })?;
    let mut s = &s[end..];
    let (mut part, mut attrs) = (at, Vec::new());
    loop {
        s = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
        if s.is_empty() {
            return Err(format!("leaves a `{name}` tag open where an interpolation stands; data stands only in text or a quoted `href`, `src` or `alt`"));
        }
        if let Some(after) = s.strip_prefix('>') {
            break s = after;
        }
        if let Some(after) = s.strip_prefix("/>") {
            break s = after;
        }
        if closing {
            return Err(format!("gives `</{name}>` an attribute"));
        }
        let end = s
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))
            .unwrap_or(s.len());
        let attr_name = s[..end].to_ascii_lowercase();
        let attr = match (tag, attr_name.as_str()) {
            (Tag::A, "href") => Attr::Href,
            (Tag::Img, "src") => Attr::Src,
            (Tag::Img, "alt") => Attr::Alt,
            _ => return Err(format!("gives a `{name}` a `{attr_name}`, which a drag's formatted text does not carry; it keeps `href`, `src` and `alt`")),
        };
        s = s[end..].trim_start_matches(|c: char| c.is_ascii_whitespace());
        let Some(after) = s.strip_prefix('=') else {
            return Err(format!("gives `{attr_name}` no value"));
        };
        s = after.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let mut value = String::new();
        match s.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                s = &s[1..];
                // The value runs to its quote, through any holes of escaped text
                loop {
                    if let Some(close) = s.find(quote) {
                        value.push_str(&read_value(&s[..close])?);
                        s = &s[close + 1..];
                        break;
                    }
                    value.push_str(&read_value(s)?);
                    match parts.get(part + 1) {
                        Some(Part::Hole(Hole::Text)) => {}
                        Some(Part::Hole(Hole::Markup(_))) => {
                            return Err(format!(
                            "puts markup in `{attr_name}`; an attribute takes escaped text alone"
                        ))
                        }
                        _ => {
                            return Err(format!(
                                "leaves `{attr_name}` unquoted at the end of the markup"
                            ))
                        }
                    }
                    match parts.get(part + 2) {
                        Some(Part::Text(next)) => {
                            part += 2;
                            s = next;
                        }
                        _ => return Err(format!("leaves `{attr_name}`'s quote open")),
                    }
                }
            }
            _ => {
                let end = s
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(s.len());
                if end == s.len() {
                    return Err(format!("puts an interpolation in `{attr_name}` without quotes; quote it, so escaped text stays its value"));
                }
                value.push_str(&read_value(&s[..end])?);
                s = &s[end..];
            }
        }
        attrs.push((attr, value));
    }
    let token = if closing {
        Token::End(tag)
    } else {
        Token::Start(tag, attrs)
    };
    Ok((token, (part, s)))
}

/// An attribute value's text with its references read.
fn read_value(s: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == '&' {
            let (text, len) = reference(rest)?;
            out.push_str(&text);
            rest = &rest[len..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    Ok(out)
}

/// The nesting rule: a `p` stands only at the top, an `a` holds no `a`, an
/// end tag closes the element open last, and a piece closes what it opens.
struct Nest {
    base: Around,
    open: Vec<Tag>,
}

impl Nest {
    fn new(base: Around) -> Nest {
        Nest {
            base,
            open: Vec::new(),
        }
    }

    fn around(&self) -> Around {
        let mut around = self.base;
        for tag in &self.open {
            match tag {
                Tag::P => around.p = true,
                Tag::A => around.a = true,
                _ => around.inline = true,
            }
        }
        around
    }

    fn take(&mut self, token: &Token) -> Result<(), String> {
        let around = self.around();
        match token {
            Token::Start(Tag::P, _) if around.p || around.inline || around.a => {
                Err("puts a `p` inside another element; a `p` stands only at the top".into())
            }
            Token::Start(Tag::A, _) if around.a => Err("puts an `a` inside an `a`".into()),
            Token::Start(Tag::Img, attrs) if !attrs.iter().any(|(a, _)| *a == Attr::Src) => {
                Err("gives an `img` no `src`".into())
            }
            Token::Start(tag, _) => {
                if !tag.void() {
                    self.open.push(*tag);
                }
                Ok(())
            }
            Token::End(tag) if tag.void() => {
                Err(format!("closes a `{}`, which has no end tag", tag.name()))
            }
            Token::End(tag) => match self.open.last() {
                Some(open) if open == tag => {
                    self.open.pop();
                    Ok(())
                }
                Some(open) => Err(format!(
                    "closes a `{}` while a `{}` is open; close the `{}` first",
                    tag.name(),
                    open.name(),
                    open.name()
                )),
                None => Err(format!(
                    "closes a `{}` it did not open; each piece of markup closes only what it opens",
                    tag.name()
                )),
            },
            Token::Text(_) | Token::Hole(_) => Ok(()),
        }
    }

    fn end(&self) -> Result<(), String> {
        match self.open.last() {
            Some(open) => Err(format!(
                "opens a `{}` it does not close; each piece of markup closes what it opens",
                open.name()
            )),
            None => Ok(()),
        }
    }
}

/// The canonical form as it is written: paragraphs, whitespace collapsed.
#[derive(Default)]
struct Writer {
    out: String,
    /// The open paragraph's content, and whether it was written as a `p`
    /// (else an inline run at the top, given a `p` of its own).
    para: Option<(String, bool)>,
    /// Whether the line has shown anything since the paragraph began or
    /// its last `br`, and whether a space is owed before what comes next.
    shown: bool,
    space: bool,
}

impl Writer {
    fn para(&mut self) -> &mut String {
        &mut self.para.get_or_insert_with(|| (String::new(), false)).0
    }

    fn text(&mut self, text: &str) {
        for c in text.chars() {
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                // Whitespace at a line's start, and so at the top between paragraphs, is dropped
                self.space = self.shown;
                continue;
            }
            if (c < ' ' && c != '\t') || c == '\u{7f}' {
                continue;
            }
            if std::mem::take(&mut self.space) {
                self.para().push(' ');
            }
            self.shown = true;
            let para = self.para();
            push_escaped(para, c);
        }
    }

    /// An inline element's tag; a picture shows, as text does.
    fn inline(&mut self, markup: &str) {
        if std::mem::take(&mut self.space) {
            self.para().push(' ');
        }
        self.shown |= markup.starts_with("<img");
        self.para().push_str(markup);
    }

    fn br(&mut self) {
        (self.space, self.shown) = (false, false);
        self.para().push_str("<br>");
    }

    fn open_p(&mut self) {
        self.flush();
        self.para = Some((String::new(), true));
    }

    fn close_p(&mut self) {
        self.flush();
    }

    fn flush(&mut self) {
        (self.space, self.shown) = (false, false);
        if let Some((content, _)) = self.para.take() {
            if !content.is_empty() {
                self.out.push_str("<p>");
                self.out.push_str(&content);
                self.out.push_str("</p>");
            }
        }
    }

    fn finish(mut self) -> String {
        self.flush();
        self.out
    }
}

#[cfg(test)]
#[path = "drag_html_tests.rs"]
mod tests;
