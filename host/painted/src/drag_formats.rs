//! The forms a desktop host gives a drag's formatted text and files (LLP
//! 1094.000 D19, D20), as pure functions every host's tests run: `CF_HTML`'s
//! header and offsets, RTF by D19's tables' RTF columns, and the shell's
//! `FileGroupDescriptorW`. Each reads the canonical form the runner admitted
//! (`exact_plan::canonical_html`), its colour roles already the app's
//! colours (the presenter's `resolve_html_roles`).

mod canonical;
mod rtf;

pub use rtf::{rtf, Picture};

/// `fragment`, a canonical form, as `CF_HTML` ("HTML Format") holds it: the
/// UTF-8 header of byte offsets, `Version:1.0`, then a page whose body holds
/// the fragment between `<!--StartFragment-->` and `<!--EndFragment-->`,
/// with `base` as its `<base href>` for the pictures' relative URIs, as the
/// format's documentation suggests
/// (<https://learn.microsoft.com/windows/win32/dataxchg/html-clipboard-format>).
pub fn cf_html(fragment: &str, base: Option<&str>) -> Vec<u8> {
    let base = base.map_or(String::new(), |b| {
        format!("<base href=\"{}\">", exact_plan::escape_html(b))
    });
    let before =
        format!("<html><head><meta charset=\"utf-8\">{base}</head><body><!--StartFragment-->");
    let after = "<!--EndFragment--></body></html>";
    // Each offset is ten digits, so the header's own length is known first
    let header = |start_html: usize, end_html: usize, start: usize, end: usize| {
        format!("Version:1.0\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start:010}\r\nEndFragment:{end:010}\r\n")
    };
    let length = header(0, 0, 0, 0).len();
    let start = length + before.len();
    let end = start + fragment.len();
    let mut out = header(length, end + after.len(), start, end).into_bytes();
    out.extend_from_slice(before.as_bytes());
    out.extend_from_slice(fragment.as_bytes());
    out.extend_from_slice(after.as_bytes());
    out
}

/// `html`, a canonical form, with each picture's `src` as `uri_of` gives it
/// for the picture's entry, and a picture it gives none for left out. The
/// canonical form quotes and escapes each `src`.
pub fn link_pictures(html: &str, uri_of: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find("<img src=\"") {
        out.push_str(&rest[..at]);
        let src_at = at + "<img src=\"".len();
        let src_end = rest[src_at..].find('"').map_or(rest.len(), |e| src_at + e);
        let tag_end = rest[src_end..]
            .find('>')
            .map_or(rest.len(), |e| src_end + e + 1);
        if let Some(uri) = uri_of(&canonical::unescaped(&rest[src_at..src_end])) {
            out.push_str("<img src=\"");
            out.push_str(&exact_plan::escape_html(&uri));
            out.push_str(&rest[src_end..tag_end]);
        }
        rest = &rest[tag_end..];
    }
    out.push_str(rest);
    out
}

/// `html`, a canonical form, with each `rem` in its `style`s written as
/// `px` at 16, as the web writes it (D19): a page the formatted text lands
/// in reads a `rem` as its own root size.
pub fn page_lengths(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(" style=\"") {
        let start = at + " style=\"".len();
        out.push_str(&rest[..start]);
        let end = rest[start..].find('"').map_or(rest.len(), |e| start + e);
        let style = rest[start..end].split(' ').map(|word| {
            let (number, tail) = word.split_at(word.find("rem").unwrap_or(word.len()));
            match (number.parse::<f64>(), tail) {
                (Ok(n), "rem" | "rem;") => {
                    format!("{}px{}", exact_plan::css_number(n * 16.), &tail[3..])
                }
                _ => word.to_string(),
            }
        });
        out.push_str(&style.collect::<Vec<_>>().join(" "));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// A file a drag offers as a stream: the name it is offered under and its
/// size in bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Described {
    /// The name it is offered under (D14).
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
}

/// The shell's `FileGroupDescriptorW` of `files`: a count, then one
/// `FILEDESCRIPTORW` a file, 592 bytes each, giving its size and its name
/// (at most 259 UTF-16 units and a NUL), with the shell's progress shown
/// as it copies (`FD_FILESIZE | FD_PROGRESSUI`).
/// <https://learn.microsoft.com/windows/win32/api/shlobj_core/ns-shlobj_core-filedescriptorw>
pub fn file_group_descriptor(files: &[Described]) -> Vec<u8> {
    const FD_FILESIZE: u32 = 0x40;
    const FD_PROGRESSUI: u32 = 0x4000;
    let mut out = Vec::with_capacity(4 + files.len() * 592);
    out.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for file in files {
        let mut entry = [0u8; 592];
        entry[..4].copy_from_slice(&(FD_FILESIZE | FD_PROGRESSUI).to_le_bytes());
        entry[64..68].copy_from_slice(&((file.size >> 32) as u32).to_le_bytes());
        entry[68..72].copy_from_slice(&(file.size as u32).to_le_bytes());
        for (at, unit) in file.name.encode_utf16().take(259).enumerate() {
            entry[72 + at * 2..74 + at * 2].copy_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&entry);
    }
    out
}

#[cfg(test)]
#[path = "drag_formats_tests.rs"]
mod tests;
