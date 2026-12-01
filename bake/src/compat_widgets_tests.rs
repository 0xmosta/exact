use super::super::{compatibility_with_trust, Manifest};
use super::app;
use serde_json::json;

#[test]
fn widget_gallery_labels_require_a_new_binary_cohort() {
    let dir = app("widget-label-cohort");
    let mut manifest = Manifest::read(&dir).unwrap();
    manifest.json["widgets"] = json!([{"kind":"card","families":["systemSmall"],
        "component":"Card","props":"Props","refresh":"refresh","preview":{}}]);
    let build = |manifest: &Manifest| {
        compatibility_with_trust(
            &dir,
            "ios",
            "aarch64-apple-ios",
            manifest,
            Some(""),
            "development",
        )
        .unwrap()
    };
    let original = build(&manifest);
    for key in ["title", "description"] {
        let mut labelled = manifest.clone();
        labelled.json["widgets"][0][key] = json!("Next trains");
        assert_ne!(original.id, build(&labelled).id, "{key} is generated Swift");
    }
    let mut account = manifest.clone();
    account.json["widgets"][0]["requiresSecrets"] = json!(true);
    assert_ne!(
        original.id,
        build(&account).id,
        "account privacy is a binary policy"
    );
    let mut watch = manifest.clone();
    watch.json["widgets"][0]["watchFamilies"] = json!(["accessoryCorner"]);
    assert_ne!(
        original.id,
        build(&watch).id,
        "watch families are generated Swift"
    );
    let mut configured = manifest.clone();
    configured.json["widgets"][0]["configuration"] = json!({"title":"Card",
        "parameters":[{"name":"rows","type":"enum","title":"Rows","values":[{"value":"one","title":"1"}]}]});
    assert_ne!(
        original.id,
        build(&configured).id,
        "a configuration is a generated intent"
    );
    let implicit = build(&configured).id;
    configured.json["widgets"][0]["configuration"]["parameters"][0]["default"] = json!("one");
    assert_eq!(
        implicit,
        build(&configured).id,
        "an omitted default is normalized"
    );
    configured.json["widgets"][0]["configuration"]["parameters"][0]["values"][0]["title"] =
        json!("One row");
    assert_ne!(
        implicit,
        build(&configured).id,
        "the option's label is generated metadata"
    );
    manifest.json["widgets"][0]["preview"] = json!({"title":"new preview"});
    assert_eq!(
        original.id,
        build(&manifest).id,
        "preview props ride the bundle"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_entity_kinds_relations_require_a_new_binary_cohort() {
    let dir = app("entity-cohort");
    let mut manifest = Manifest::read(&dir).unwrap();
    manifest.json["intents"] =
        json!({"entities":{"shelf":{"title":"Shelf"},"book":{"title":"Book"}}});
    manifest.json["widgets"] = json!([{"kind":"card","families":["systemSmall"],
        "component":"Card","props":"Props","refresh":"refresh","preview":{},
        "configuration":{"title":"Card","parameters":[
            {"name":"shelf","type":"entity","title":"Shelf","entity":"shelf"},
            {"name":"book","type":"entity","title":"Book","entity":"book"}]}}]);
    let build_for = |target: &str, manifest: &Manifest| {
        compatibility_with_trust(&dir, "ios", target, manifest, Some(""), "development")
            .unwrap()
            .id
    };
    let build = |manifest: &Manifest| build_for("aarch64-apple-ios", manifest);
    let original = build(&manifest);
    let mut within = manifest.clone();
    within.json["intents"]["entities"]["book"]["within"] = json!("shelf");
    assert_ne!(
        original,
        build(&within),
        "a row that follows another is a generated query"
    );
    let mut hidden = manifest.clone();
    hidden.json["intents"]["entities"]["shelf"]["search"] = json!(false);
    assert_ne!(
        original,
        build(&hidden),
        "the kinds kept out of search are an Info.plist key"
    );
    let mut searchable = manifest.clone();
    searchable.json["intents"]["entities"]["shelf"]["search"] = json!(true);
    assert_eq!(original, build(&searchable), "search is the default");
    let mut more = manifest.clone();
    more.json["intents"]["entities"]["tag"] = json!({"title":"Tag"});
    assert_eq!(original, build(&more), "another kind links nothing more");
    let mut none = manifest.clone();
    none.json["intents"] = json!({"entities":{}});
    none.json["widgets"] = json!([]);
    let mut no_widgets = manifest.clone();
    no_widgets.json["widgets"] = json!([]);
    assert_ne!(
        build(&none),
        build(&no_widgets),
        "a declared kind links the content index, which restores a kind back in search"
    );
    for target in ["aarch64-apple-tvos", "aarch64-apple-watchos"] {
        assert_eq!(
            build_for(target, &manifest),
            build_for(target, &hidden),
            "{target} has no system search to keep a kind out of"
        );
        assert_eq!(
            build_for(target, &manifest),
            build_for(target, &within),
            "{target} offers no row that follows another"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
