use super::{escape, frame_app_source, markup_pieces, navigable};
use exact_kernel::{Kernel, NodeType, PropId, SCHEMA_DIGEST};
use exact_plan::{
    asm::Asm, builder::PlanBuilder, BindingKind, BindingsRow, Opcode, RegionKind, Value as Key,
};
use exact_runner::{
    instance::{InstanceError, InstanceStep},
    Runner, RunnerError,
};
use serde_json::{json, Value};

fn serve_key(kind: &str, input: &Value, duplicate: u32) -> Option<String> {
    let key = match kind {
        "number" => Key::Number(exact_num::parse_f64(input.as_str().unwrap()).unwrap()),
        "bits" => Key::Number(f64::from_bits(
            u64::from_str_radix(input.as_str().unwrap(), 16).unwrap(),
        )),
        "string" => Key::str(input.as_str().unwrap()),
        "boolean" => Key::Bool(input.as_bool().unwrap()),
        "unpaired" => {
            let units: Vec<u16> = serde_json::from_value(input.clone()).unwrap();
            assert!(String::from_utf16(&units).is_err());
            return None;
        }
        "invalid" => match input {
            Value::Null => Key::Unit,
            Value::Array(values) if values.is_empty() => Key::list(vec![]),
            Value::Object(fields) if fields.is_empty() => Key::record(vec![]),
            _ => panic!("unknown invalid key vector {input}"),
        },
        _ => panic!("unknown key vector kind {kind}"),
    };
    let text = crate::document_keys::served_key_text(&key, duplicate);
    for virtualized in [false, true] {
        assert_eq!(serve_runner_key(&key, duplicate, virtualized), text);
    }
    text
}

fn serve_runner_key(key: &Key, duplicate: u32, virtualized: bool) -> Option<String> {
    let mut b = PlanBuilder::new(SCHEMA_DIGEST, 1);
    let binding = BindingsRow {
        kind: BindingKind::Prop,
        id: PropId::Virtualized as u16,
        expr: b.constant(&Key::Bool(virtualized)),
        written: true,
    };
    let list = b.node(NodeType::List as u8, None, None, 0, &[binding], &[], None);
    let items = b.constant(&Key::list(vec![Key::Unit; duplicate as usize + 1]));
    let key = match key {
        Key::Number(n) if !n.is_finite() => {
            // Plan literals must be finite, so let the VM compute the value.
            let mut code = Asm::new();
            let numerator = if n.is_nan() { 0.0 } else { n.signum() };
            code.number(numerator).number(0.0).simple(Opcode::Div);
            b.code(code)
        }
        Key::Record(fields) if fields.is_empty() => {
            let mut code = Asm::new();
            code.record(b.record("Empty", &[]));
            b.code(code)
        }
        key => b.constant(key),
    };
    let (_, arms) = b.region(RegionKind::Each, Some(list), None, 0, items, key, 1);
    let row = b.node(NodeType::View as u8, None, Some(arms[0]), 0, &[], &[], None);
    let mut runner = match Runner::boot(
        b.finish().unwrap(),
        (),
        Kernel::detached(),
        Default::default(),
        "/",
    ) {
        Ok(runner) => runner,
        Err(RunnerError::Instance(InstanceError::KeyKind { .. })) => return None,
        Err(error) => panic!("booting the key vector list: {error:?}"),
    };
    let document = runner.document_tree().unwrap();
    let view = document
        .nodes()
        .iter()
        .filter(|node| {
            if virtualized {
                node.props.str(PropId::ListItemKey).is_some()
            } else {
                node.site == Some(row)
            }
        })
        .nth(duplicate as usize)
        .expect("boot realized the key vector row");
    if virtualized {
        let anchors = runner.anchors();
        let (key, repeat) = anchors.row_key(view.id).expect("wrapper has a typed key");
        assert_eq!(repeat, duplicate);
        crate::document_keys::served_key_text(key, repeat)
    } else {
        let (_, path) = runner.site_of(view.id).expect("ordinary row has a site");
        let [InstanceStep::Row { key, .. }] = path.as_slice() else {
            panic!("ordinary row has one key: {path:?}");
        };
        crate::document_keys::served_key_text(key, duplicate)
    }
}

#[test]
fn served_key_text_matches_the_shared_vectors() {
    for option in [Key::NONE, Key::some(Key::Number(1.0))] {
        assert_eq!(crate::document_keys::served_key_text(&option, 0), None);
        for virtualized in [false, true] {
            assert_eq!(serve_runner_key(&option, 0, virtualized), None);
        }
    }
    let vectors: Value =
        serde_json::from_str(include_str!("../../web-js/served-keys.json")).unwrap();
    for row in ["cases", "ordinary"]
        .into_iter()
        .flat_map(|group| vectors[group].as_array().unwrap())
    {
        let (kind, input, duplicate, expected): (String, Value, u32, Option<String>) =
            serde_json::from_value(row.clone()).unwrap();
        assert_eq!(serve_key(&kind, &input, duplicate), expected, "{row}");
    }

    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut generated = Vec::new();
    for _ in 0..64 {
        let bits = next();
        let string: String = (0..next() % 10)
            .map(|_| char::from_u32((next() % 0x110000) as u32).unwrap_or('\u{fffd}'))
            .collect();
        for (kind, input) in [
            ("bits", json!(format!("{bits:016x}"))),
            ("string", json!(string)),
            ("boolean", json!(next() & 1 != 0)),
        ] {
            let duplicate = (next() % 4) as u32;
            generated.push(json!([
                kind,
                input,
                duplicate,
                serve_key(kind, &input, duplicate)
            ]));
        }
    }
    if vectors["generated"] != json!(generated) {
        for row in generated {
            println!("{row}");
        }
        panic!("served-keys.json: replace generated vectors with the rows above");
    }
}

#[test]
fn a_frame_source_is_the_glues_when_it_is_an_app_file_or_a_page_naming_one() {
    for glue in [
        "app:/data/doc.pdf",
        "assets/viewer.html?file=app:/cache/a.pdf",
        "./deck/index.html?n=1&file=app%3A%2Ftmp%2Fa.png#top",
        "/assets/viewer.html?file=APP:/tmp/a",
        "other/page.html?file=app:/cache/a",
    ] {
        assert!(frame_app_source(glue), "{glue:?}");
    }
    for browser in [
        "assets/viewer.html",
        "assets/viewer.html?file=https://e.dev/a.pdf",
        "assets/viewer.html#file=app:/cache/a",
        "assets/viewer.html?q=x#?file=app:/cache/a",
        "https://e.dev/viewer.html?file=app:/cache/a",
        "//e.dev/viewer.html?file=app:/cache/a",
        "data:text/html,?file=app:/cache/a",
        // A scheme the URL parser finds after its cleanup.
        " javascript:alert(1)//?x=app:",
        "java\tscript:alert(1)//?x=app:",
        "\u{1}javascript:alert(1)//?x=app:",
    ] {
        assert!(!frame_app_source(browser), "{browser:?}");
    }
}

#[test]
fn schemes_are_read_as_the_url_parser_reads_them() {
    for allowed in [
        "https://e.dev/a",
        "HTTP://e.dev",
        "mailto:a@e.dev",
        "tel:+15555550100",
        " https://e.dev ",
        "/post/5",
        "post/5?q=1#x",
        "#top",
        "",
        "//e.dev/a",
        "?q=javascript:x",
    ] {
        assert!(navigable(allowed), "{allowed:?}");
    }
    for refused in [
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        "java\tscript:alert(1)",
        "java\nscript:alert(1)",
        "\u{1}javascript:alert(1)",
        " javascript:alert(1)",
        "data:text/html,<b>x</b>",
        "vbscript:x",
        "file:///etc/passwd",
        "c:/x",
        "a+b.c-d:x",
        // Hosts the parser cannot read: the browser refuses the link.
        "http:",
        "http://",
        "//exa mple.com/",
        "//[::1",
        "https://a b/",
        "https://e.dev:99999/",
        "https://e.dev:8o/",
        "http://1.2.3.999/",
        "http://e%20v.dev/",
    ] {
        assert!(!navigable(refused), "{refused:?}");
    }
    // Read as the browser reads them (each checked against Bun's URL).
    for allowed in [
        "\u{a0}javascript:x",
        "\\\\e.dev\\x",
        "1http:x",
        "-x:y",
        "javascript\u{a0}:x",
        "https:post/5",
        "http:e.dev",
        "http://[::1]:8080/",
        "http://user@e.dev:80/a",
        "http://0x7f.1/",
        "http://e.dev./",
        "https://bücher.example/",
    ] {
        assert!(navigable(allowed), "{allowed:?}");
    }
    assert!(!navigable("javas\rcript:x"));
}

#[test]
fn escaping_keeps_what_the_parser_would_fold_or_drop() {
    let mut out = String::new();
    escape(&mut out, "a<b>&\"c\"\r\n", true).unwrap();
    assert_eq!(out, "a&lt;b&gt;&amp;&quot;c&quot;&#13;\n");
    let mut out = String::new();
    escape(&mut out, "\"q\"", false).unwrap();
    assert_eq!(out, "\"q\"");
    assert!(escape(&mut String::new(), "a\0b", false).is_err());
}

#[test]
fn markup_pieces_read_back_what_the_host_wrote() {
    // What `exact_web_capabilities::markdown::pieces` writes for
    // "# T \"q\"\n\n**b** [l](https://e.dev/a?b=1) `c`", as its test pins.
    let json = r#"[["T \"q\"",1.6,700,0,""],["\n",1,0,0,""],["\n",0.5,0,0,""],["b",1,700,0,""],[" ",1,0,0,""],["l",1,0,8,"https://e.dev/a?b=1"],[" ",1,0,0,""],["c",0.92,0,2,""]]"#;
    let pieces = markup_pieces(json).unwrap();
    assert_eq!(pieces[0].text, "T \"q\"");
    assert_eq!(pieces[0].scale, "1.6");
    assert_eq!(pieces[0].weight, "700");
    assert_eq!(pieces[5].flags, 8);
    assert_eq!(pieces[5].href, "https://e.dev/a?b=1");
    assert_eq!(pieces.last().unwrap().scale, "0.92");
    assert!(markup_pieces("[]").unwrap().is_empty());
    assert_eq!(
        markup_pieces(r#"[["a\\b\tc\u0001",1,0,0,""]]"#).unwrap()[0].text,
        "a\\b\tc\u{1}"
    );
    // An atom's piece, as that test pins it, its face's paint, direction and name last.
    let atom = r##"[["Quote",1,0,72,"",0,["citation","button","i.svg","T","t3-citation:1","[q](t3-citation:1)",2,20,"light-dark(#d52c36, #ff6762)","","ltr","Quoted passage"]]]"##;
    assert_eq!(
        markup_pieces(atom).unwrap()[0].atom.as_deref(),
        Some("citation")
    );
}
