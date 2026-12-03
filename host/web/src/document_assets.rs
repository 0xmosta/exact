//! Build-time tables `host/render` loads for JavaScript-runtime pages:
//! what the runtime gives each plan node's element (`.gen/nodes.json`:
//! `data-exact-media` ids, #2542, and [`nodes::NodeMarks`]) and
//! content-hashed static media URLs (`routes.json` `mediaAssets`, #2541).

use std::borrow::Cow;
use std::collections::HashMap;

#[path = "document_nodes.rs"]
pub mod nodes;

/// Build-time tables applied when projecting a JavaScript-runtime document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeTables {
    /// Plan `NodesId.0` -> 1-based `data-exact-media` attribute id.
    pub media: HashMap<u32, usize>,
    /// Plan `NodesId.0` -> its element's static class and marks.
    pub nodes: HashMap<u32, nodes::NodeMarks>,
    /// Whether each element names its plan node (`data-site`), as a development build's do.
    pub sites: bool,
    /// The plan the table was built from ([`nodes::plan_digest`]).
    pub plan: String,
    /// That plan without the app it names ([`nodes::unnamed_digest`]), where it names one.
    pub unnamed: Option<String>,
    /// Percent-decoded `assets/...` relative path -> content hash.
    pub media_assets: HashMap<String, String>,
}

/// Rewrite a static media attribute URL to its content-hashed filename,
/// mirroring `host/web-js/elements.js` `assetUrl`.
pub fn rewrite_media_asset<'a>(
    assets: &HashMap<String, String>,
    tag: &str,
    attr: &str,
    value: &'a str,
) -> Cow<'a, str> {
    if assets.is_empty()
        || !((attr == "src" && matches!(tag, "img" | "video" | "audio"))
            || (attr == "poster" && tag == "video"))
    {
        return Cow::Borrowed(value);
    }
    let (base, tail) = match value.find(['?', '#']) {
        Some(i) => (&value[..i], &value[i..]),
        None => (value, ""),
    };
    let (prefix, raw_rel) = if let Some(rest) = base.strip_prefix("./") {
        ("./", rest)
    } else if let Some(rest) = base.strip_prefix('/') {
        ("/", rest)
    } else {
        ("", base)
    };
    if !raw_rel.starts_with("assets/") || raw_rel.len() == "assets/".len() {
        return Cow::Borrowed(value);
    }
    let Some(rel) = decode_uri_component(raw_rel) else {
        return Cow::Borrowed(value);
    };
    let Some(hash) = assets.get(&rel) else {
        return Cow::Borrowed(value);
    };
    let named = match (rel.rfind('/'), rel.rfind('.')) {
        (Some(slash), Some(dot)) if dot > slash + 1 => {
            format!("{}-{hash}{}", &rel[..dot], &rel[dot..])
        }
        (None, Some(dot)) if dot > 0 => format!("{}-{hash}{}", &rel[..dot], &rel[dot..]),
        _ => format!("{rel}-{hash}"),
    };
    let path = if raw_rel == rel {
        named
    } else {
        named
            .split('/')
            .map(encode_uri_component)
            .collect::<Vec<_>>()
            .join("/")
    };
    Cow::Owned(format!("{prefix}{path}{tail}"))
}

fn decode_uri_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            let byte = u8::from_str_radix(hex, 16).ok()?;
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn encode_uri_component(segment: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(segment.len());
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0xf) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_media_asset_urls_matching_js_runtime_rules() {
        let assets: HashMap<String, String> = [
            ("assets/hero.png", "abcd1234"),
            ("assets/my pic.png", "ef567890"),
            ("assets/v1.0/README", "11223344"),
            ("assets/.hidden", "55667788"),
            ("assets/clip.mp4", "99aabbcc"),
            ("assets/poster.jpg", "ddeeff00"),
            ("assets/track.mp3", "00112233"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();

        assert_eq!(
            rewrite_media_asset(&assets, "img", "src", "assets/hero.png"),
            "assets/hero-abcd1234.png"
        );
        assert_eq!(
            rewrite_media_asset(&assets, "img", "src", "./assets/hero.png?v=1#top"),
            "./assets/hero-abcd1234.png?v=1#top"
        );
        assert_eq!(
            rewrite_media_asset(&assets, "img", "src", "/assets/hero.png#hash"),
            "/assets/hero-abcd1234.png#hash"
        );
        assert_eq!(
            rewrite_media_asset(&assets, "img", "src", "assets/my%20pic.png?q=2"),
            "assets/my%20pic-ef567890.png?q=2"
        );
        assert_eq!(
            rewrite_media_asset(&assets, "img", "src", "assets/v1.0/README"),
            "assets/v1.0/README-11223344"
        );
        assert_eq!(
            rewrite_media_asset(&assets, "img", "src", "assets/.hidden"),
            "assets/.hidden-55667788"
        );
        assert_eq!(
            rewrite_media_asset(&assets, "video", "src", "/assets/clip.mp4"),
            "/assets/clip-99aabbcc.mp4"
        );
        assert_eq!(
            rewrite_media_asset(&assets, "video", "poster", "assets/poster.jpg"),
            "assets/poster-ddeeff00.jpg"
        );
        assert_eq!(
            rewrite_media_asset(&assets, "audio", "src", "./assets/track.mp3"),
            "./assets/track-00112233.mp3"
        );

        // Non-media tags, non-media attributes, unknown paths, external URLs, and malformed escapes stay unchanged.
        for (tag, attr, url) in [
            ("iframe", "src", "assets/hero.png"),
            ("a", "href", "assets/hero.png"),
            ("img", "poster", "assets/poster.jpg"),
            ("audio", "poster", "assets/poster.jpg"),
            ("img", "src", "assets/missing.png"),
            ("img", "src", "https://example.com/assets/hero.png"),
            ("img", "src", "assets/%ZZ.png"),
            ("img", "src", "assets/"),
        ] {
            assert_eq!(rewrite_media_asset(&assets, tag, attr, url), url);
        }
        assert_eq!(
            rewrite_media_asset(&HashMap::new(), "img", "src", "assets/hero.png"),
            "assets/hero.png"
        );
    }
}
