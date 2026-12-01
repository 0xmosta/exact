use super::{escape, frame_app_source, markup_pieces, navigable};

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
