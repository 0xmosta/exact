//! LLP 1145 D6: `decoding` attribute on `image` across compiler, SSR HTML, and
//! live Wasm batches (ordering before `src`, lazy suppression for `sync`, live toggle).

use exact_runner::{DataError, DataSource, Event, Value};
use exact_web::Host;

#[derive(Clone)]
struct Empty;
impl DataSource for Empty {
    fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, DataError> {
        Ok(Value::str(""))
    }
}

#[test]
fn decoding_hints_precede_src_suppress_lazy_for_sync_and_update_live() {
    let source = r#"component App
  state mode = "sync"
  action toggle
    mode = mode == "sync" ? "auto" : "sync"
  view
    column
      button "Toggle" press=toggle testId="toggle"
      for name in ["a", "b"] key=name
        image `assets/${name}.png` decoding=mode alt=name
      for name in ["c", "d"] key=name
        image `assets/${name}.png` decoding="async" alt=name
"#;
    let plan = contract::bake(contract::compile(source).unwrap(), Empty).unwrap();
    exact_web::link(exact_web_capabilities::ALL);
    let (mut host, initial_batch) =
        Host::boot(&plan.encode(), Empty, Default::default(), "/").unwrap();

    // 1. SSR document: decoding (and loading when present) appear before src, and sync omits loading="lazy".
    let doc = exact_web::document::project_for_js(host.runner(), host.location()).unwrap();
    let images: Vec<_> = doc
        .root
        .split("<img ")
        .skip(1)
        .map(|tail| tail.split_once('>').unwrap().0)
        .collect();
    assert_eq!(images.len(), 4, "{}", doc.root);
    for img in &images[..2] {
        let dec = img.find("decoding=\"sync\"").expect("sync decoding");
        let src = img.find("src=\"").expect("src");
        assert!(dec < src, "decoding must precede src: {img}");
        assert!(
            !img.contains("loading=\"lazy\""),
            "sync is never lazy: {img}"
        );
    }
    for img in &images[2..] {
        let dec = img.find("decoding=\"async\"").expect("async decoding");
        let loading = img.find("loading=\"lazy\"").expect("lazy loading");
        let src = img.find("src=\"").expect("src");
        assert!(dec < src && loading < src, "hints must precede src: {img}");
    }

    // 2. Initial live Wasm batch emits decoding (and loading when not sync) before src.
    assert!(
        initial_batch.contains("\"decoding\":\"sync\""),
        "{initial_batch}"
    );
    assert!(
        initial_batch.contains("\"loading\":\"lazy\""),
        "{initial_batch}"
    );

    // 3. Live update: toggling mode from "sync" to "auto" updates decoding and adds loading="lazy".
    let btn = host.runner().kernel().find_by_test_id("toggle")[0];
    let btn_id = host.runner().kernel().node_by_key(btn).unwrap().id;
    let update = host.dispatch(btn_id, Event::Press);
    assert!(update.contains("\"decoding\":\"auto\""), "{update}");
    assert!(update.contains("\"loading\":\"lazy\""), "{update}");

    // 4. Toggling back to "sync" updates decoding and clears loading.
    let update2 = host.dispatch(btn_id, Event::Press);
    assert!(update2.contains("\"decoding\":\"sync\""), "{update2}");
    assert!(update2.contains("\"clear\":[\"loading\"]"), "{update2}");
}

#[test]
fn compiler_accepts_decoding_words_and_refuses_invalid_literal() {
    for word in ["async", "sync", "auto"] {
        let src = format!("component App\n  view\n    image \"a.png\" decoding=\"{word}\"\n");
        assert!(contract::compile(&src).is_ok(), "should accept {word}");
    }
    let bad = "component App\n  view\n    image \"a.png\" decoding=\"eager\"\n";
    let err = contract::compile(bad).unwrap_err();
    assert_eq!(err.id, "lower-attr-value");
}
