//! A package source's enum zero claims nothing (LLP 1133 D7, expo/exact#3361).

use crate::sources::{name_error, Sources};
use crate::{modules::typed_answer, resolve::Origin, CompileError};
use contract_syntax::scope::{Kind, Scope};
use contract_syntax::{File, ModuleDecl, ModuleKind, ShapeDecl, Span, TypeExpr};
use std::collections::{BTreeSet, HashMap};

pub(crate) fn check(
    file: &File,
    scopes: &[Scope],
    sources: &Sources,
    modules: &HashMap<String, ModuleDecl>,
    shapes: &HashMap<String, ShapeDecl>,
) -> Vec<CompileError> {
    debug_assert_eq!(sources.origins.len(), sources.paths().len());
    let shape_key = |name: &str| shapes.get_key_value(name).map(|(k, _)| k.as_str());
    let mut remaining = BTreeSet::new();
    let mut errors = Vec::new();
    for m in file.modules.iter().filter(|m| m.kind == ModuleKind::Source) {
        match &m.answers {
            Some(TypeExpr::Named(name, _)) => remaining.extend(shape_key(name)),
            Some(TypeExpr::Enum(members, span)) => {
                let who = || format!("the answer of `{}`", m.declared);
                errors.extend(refusal(members, *span, sources, who));
            }
            _ => {}
        }
    }
    // A literal option can select a Contract shape that holds a package declaration shape.
    for r in file.components.iter().flat_map(|c| &c.resources) {
        if let Some(TypeExpr::Named(name, _)) = modules
            .get(&r.source)
            .filter(|m| m.kind == ModuleKind::Source)
            .and_then(|m| typed_answer(m, &r.args))
        {
            remaining.extend(shape_key(&name));
        }
    }
    let mut seen = BTreeSet::new();
    for _ in 0..shapes.len() {
        let Some(name) = remaining.pop_first() else {
            break;
        };
        let added = seen.insert(name);
        debug_assert!(added);
        let shape = &shapes[name];
        for field in &shape.fields {
            match &field.ty {
                TypeExpr::Named(next, _) if !seen.contains(next.as_str()) => {
                    remaining.extend(shape_key(next));
                }
                TypeExpr::Enum(members, _) => {
                    let who = || format!("`{}.{}`", declared(scopes, shape), field.name);
                    errors.extend(refusal(members, field.span, sources, who));
                }
                // Option and list zeros contain no field values.
                TypeExpr::Named(..) | TypeExpr::Option(..) | TypeExpr::List(..) => {}
            }
        }
    }
    debug_assert!(remaining.is_empty());
    errors
}

fn declared<'a>(scopes: &'a [Scope], shape: &'a ShapeDecl) -> &'a str {
    scopes[shape.span.source_id as usize]
        .names
        .iter()
        .find_map(|((k, n), s)| (*k == Kind::Call && s == &shape.name).then_some(n.as_str()))
        .unwrap_or(&shape.name)
}

fn refusal(
    members: &[String],
    span: Span,
    sources: &Sources,
    subject: impl FnOnce() -> String,
) -> Option<CompileError> {
    let pkg = match &sources.origins[span.source_id as usize] {
        Origin::Package { name, .. } if sources.path(span).ends_with("exact.json") => name,
        _ => return None,
    };
    debug_assert!(!members.is_empty(), "enum must declare at least one member");
    let first = members.first()?;
    let want = ["unknown", "none", "prompt"]
        .into_iter()
        .find(|&c| members.iter().any(|m| m == c))?;
    (first != want).then(|| {
        let who = subject();
        let msg = format!("{pkg}: {who} lists `{first}` first. Move `{want}` first.");
        name_error("contract-use-declaration", msg, span)
    })
}

#[cfg(test)]
mod tests {
    use crate::{sources, CompileError};
    use serde_json::{json, Value};
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    struct App(PathBuf);

    impl App {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("exact-enum-order-{}-{n}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }

        fn write(&self, path: impl AsRef<Path>, text: impl AsRef<[u8]>) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn interface(&self, name: &str, shapes: &str, names: &str, implementation: Option<Value>) {
            let dir = Path::new("node_modules").join(name);
            let mut exports = json!({".":"./exact.json"});
            if let Some(implementation) = implementation {
                exports["./web"] = json!("./web/exact.json");
                self.write(dir.join("web/exact.json"), implementation.to_string());
            }
            self.write(
                dir.join("package.json"),
                json!({"name":name,"version":"1.0.0","exports":exports}).to_string(),
            );
            self.write(dir.join("exact.json"), format!(
                r#"{{"kind":"interface","name":"{name}","version":"1.0.0","shapes":{shapes},"names":{names}}}"#
            ));
        }

        fn load(
            &self,
            src: &str,
        ) -> Result<(contract_syntax::File, sources::Sources), Vec<CompileError>> {
            sources::load(&self.0.join("app.contract"), src, &self.0)
        }
    }

    impl Drop for App {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    const VIEW: &str = "component App\n  view\n    text \"status\"\n";

    fn refusal(
        result: Result<(contract_syntax::File, sources::Sources), Vec<CompileError>>,
    ) -> String {
        match result {
            Ok(_) => panic!("expected an enum order refusal"),
            Err(errors) => errors
                .iter()
                .map(|e| {
                    assert_eq!(e.id, "contract-use-declaration", "{e:?}");
                    e.message.as_str()
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    fn read_interface(shapes: &str, names: &str) -> Result<(), String> {
        let app = App::new();
        app.interface("@fixture/check", shapes, names, None);
        app.load(&format!("use status from \"@fixture/check\"\n{VIEW}"))
            .map(|_| ())
            .map_err(|errors| refusal(Err(errors)))
    }

    #[test]
    fn refuses_non_neutral_first_member_in_source_shapes() {
        for (ty, want) in [
            ("enum<granted|unknown>", "unknown"),
            ("enum<a|none>", "none"),
            ("enum<granted|prompt|denied>", "prompt"),
            ("enum<none|unknown|granted>", "unknown"),
            ("enum<prompt|none|granted>", "none"),
        ] {
            let err = read_interface(
                &format!(r#"{{"Status":{{"state":"{ty}"}}}}"#),
                r#"[{"source":"status","answers":"Status"}]"#,
            )
            .unwrap_err();
            for expected in ["@fixture/check", "Status.state", want] {
                assert!(
                    err.contains(expected),
                    "{ty}: expected `{expected}` in `{err}`"
                );
            }
        }
    }

    #[test]
    fn refuses_nested_shapes_and_reports_all_violations() {
        let err = read_interface(
            r#"{
                "Outer": {"first": "enum<a|none>", "inner": "Inner"},
                "Inner": {"second": "enum<granted|prompt|denied>"}
            }"#,
            r#"[{"source":"status","answers":"Outer"}]"#,
        )
        .unwrap_err();
        for expected in ["Outer.first", "`none`", "Inner.second", "`prompt`"] {
            assert!(err.contains(expected), "expected `{expected}` in `{err}`");
        }
    }

    #[test]
    fn follows_required_fields_through_generated_options() {
        let err = read_interface(
            r#"{
                "Status": {"probe": "Probe__options"},
                "Authorization": {"state": "enum<granted|unknown>"},
                "Unchecked": {"state": "enum<granted|unknown>"}
            }"#,
            r#"[
                {"source":"status","answers":"Status"},
                {"send":"Probe","options":{
                    "required":"Authorization",
                    "mode":"enum<active|none>",
                    "optional":"option<Unchecked>",
                    "modes":"enum<active|none>[]"
                },"answers":null}
            ]"#,
        )
        .unwrap_err();
        assert_eq!(
            err,
            concat!(
                "@fixture/check: `Probe__options.mode` lists `active` first. Move `none` first.\n",
                "@fixture/check: `Authorization.state` lists `granted` first. Move `unknown` first."
            )
        );
    }

    #[test]
    fn checks_each_source_declaration_when_names_repeat() {
        let err = read_interface(
            r#"{"Authorization":{"state":"enum<granted|unknown>"}}"#,
            r#"[
                {"source":"status","answers":"Authorization"},
                {"source":"status","answers":"string"}
            ]"#,
        )
        .unwrap_err();
        assert_eq!(
            err,
            "@fixture/check: `Authorization.state` lists `granted` first. Move `unknown` first."
        );
    }

    #[test]
    fn accepts_neutral_first_no_neutral_option_list_sends_and_cycles() {
        read_interface(
            r#"{
                "Status": {
                    "a": "enum<unknown|granted>",
                    "b": "enum<none|a>",
                    "c": "enum<prompt|granted|denied>",
                    "d": "enum<live|ended>",
                    "optU": "option<enum<granted|unknown>>",
                    "optN": "option<enum<a|none>>",
                    "listP": "enum<granted|prompt|denied>[]",
                    "optShape": "option<Unchecked>",
                    "listShape": "Unchecked[]"
                },
                "Unchecked": {
                    "state": "enum<granted|unknown>"
                },
                "SendOnly": {
                    "state": "enum<granted|unknown>"
                },
                "EventPayload": {
                    "state": "enum<granted|unknown>"
                },
                "CycleA": {"b": "CycleB", "state": "enum<unknown|granted>"},
                "CycleB": {"a": "CycleA"}
            }"#,
            r#"[
                {"source":"status","answers":"Status"},
                {"source":"cycle","answers":"CycleA"},
                {"source":"optSource","answers":"option<Unchecked>"},
                {"source":"listSource","answers":"Unchecked[]"},
                {"send":"go","options":{"arg":"enum<granted|unknown>"},"answers":"SendOnly"},
                {"event":"ping","on":"root","raised":"emit","args":["EventPayload"],"hold":1}
            ]"#,
        )
        .unwrap();
    }

    #[test]
    fn refuses_a_non_neutral_direct_answer() {
        let app = App::new();
        app.interface(
            "@fixture/check",
            "{}",
            r#"[{"source":"status","answers":"enum<granted|unknown>"}]"#,
            None,
        );
        let err = refusal(app.load(
            r#"use status from "@fixture/check"
component App
  resource result = status() as shape enum<"granted", "unknown">
  view
    text result
"#,
        ));
        assert!(
            err.contains("@fixture/check")
                && err.contains("status")
                && err.contains("Move `unknown` first"),
            "{err}"
        );
    }

    #[test]
    fn checks_a_package_answer_selected_by_a_source_argument() {
        let app = App::new();
        app.interface("@fixture/check", r#"{
            "Status": {"state":"enum<granted|unknown>"},
            "Fallback": {"state":"enum<unknown|granted>"}
        }"#, r#"[{"source":"status","options":{"result":"shape-name"},"answers":{"shape":"result","else":"Fallback"}}]"#, None);
        let err = refusal(app.load(
            r#"use status, Status from "@fixture/check"
component App
  resource result = status(result="Status") as shape Status
  view
    text result.state
"#,
        ));
        assert!(
            err.contains("@fixture/check")
                && err.contains("Status.state")
                && err.contains("Move `unknown` first"),
            "{err}"
        );
        for (shape, local) in [
            ("Fallback", ""),
            (
                "Local",
                "shape Local\n  state: enum<\"granted\", \"unknown\">\n",
            ),
        ] {
            let src = format!(
                r#"use status, Fallback from "@fixture/check"
{local}component App
  resource result = status(result="{shape}") as shape {shape}
  view
    text result.state
"#
            );
            if let Err(errors) = app.load(&src) {
                panic!("{shape} should be accepted: {errors:?}");
            }
        }
    }

    #[test]
    fn checks_package_shapes_reached_through_an_app_shape() {
        let app = App::new();
        app.interface(
            "@fixture/check",
            r#"{"Status":{"state":"enum<granted|unknown>"}}"#,
            r#"[{"source":"status","options":{"result":"shape-name"},"answers":{"shape":"result","else":"string"}}]"#,
            None,
        );
        let app_source = |inner| {
            format!(
                r#"use status, Status from "@fixture/check"
shape Envelope
  state: enum<"granted", "unknown">
  inner: {inner}
component App
  resource result = status(result="Envelope") as shape Envelope
  view
    text result.state
"#
            )
        };
        let err = refusal(app.load(&app_source("Status")));
        assert_eq!(
            err,
            "@fixture/check: `Status.state` lists `granted` first. Move `unknown` first."
        );
        for inner in ["option<Status>", "Status[]"] {
            if let Err(errors) = app.load(&app_source(inner)) {
                panic!("{inner} should be accepted: {errors:?}");
            }
        }
    }

    #[test]
    fn accepts_ordinary_contract_libraries_and_traverses_them_for_declarations() {
        let app = App::new();
        app.interface(
            "@fixture/check",
            r#"{"Status":{"state":"enum<granted|unknown>"}}"#,
            r#"[{"source":"readRecipe","options":{"result":"shape-name"},"answers":{"shape":"result","else":"string"}}]"#,
            None,
        );
        app.write(
            "node_modules/@fixture/ui/package.json",
            r#"{"name":"@fixture/ui","version":"1.0.0","exports":{".":"./recipe.contract"}}"#,
        );
        app.write(
            "node_modules/@fixture/ui/recipe.contract",
            "shape Recipe\n  kind: enum<\"draft\", \"none\">\n",
        );
        app.write(
            "recipe.contract",
            "shape Recipe\n  kind: enum<\"draft\", \"none\">\n",
        );
        for from in ["./recipe.contract", "@fixture/ui"] {
            let src = format!(
                r#"use readRecipe from "@fixture/check"
use Recipe from "{from}"
component App
  resource r = readRecipe(result="Recipe") as shape Recipe
  view
    text r.kind
"#
            );
            if let Err(errors) = app.load(&src) {
                panic!("{from} should be accepted: {errors:?}");
            }
        }

        // A `.contract` library shape wrapping a package declaration shape still checks the declaration.
        app.write(
            "node_modules/@fixture/ui/recipe.contract",
            "use Status from \"@fixture/check\"\nshape Recipe\n  kind: enum<\"draft\", \"none\">\n  status: Status\n",
        );
        let err = refusal(app.load(
            r#"use readRecipe from "@fixture/check"
use Recipe from "@fixture/ui"
component App
  resource r = readRecipe(result="Recipe") as shape Recipe
  view
    text r.kind
"#,
        ));
        assert_eq!(
            err,
            "@fixture/check: `Status.state` lists `granted` first. Move `unknown` first."
        );

        for wrapped in ["option<Status>", "Status[]"] {
            app.write(
                "node_modules/@fixture/ui/recipe.contract",
                format!(
                    "use Status from \"@fixture/check\"\nshape Recipe\n  kind: enum<\"draft\", \"none\">\n  status: {wrapped}\n"
                ),
            );
            if let Err(errors) = app.load(
                r#"use readRecipe from "@fixture/check"
use Recipe from "@fixture/ui"
component App
  resource r = readRecipe(result="Recipe") as shape Recipe
  view
    text r.kind
"#,
            ) {
                panic!("{wrapped} should be accepted: {errors:?}");
            }
        }
    }

    #[test]
    fn attributes_implementation_refusals_to_the_declaring_package() {
        let app = App::new();
        app.interface("@fixture/check", "{}", "[]", None);
        app.write(
            "node_modules/@vendor/driver/package.json",
            r#"{"name":"@vendor/driver","version":"1.0.0","exports":{".":"./exact.json"}}"#,
        );
        app.write(
            "node_modules/@vendor/driver/exact.json",
            json!({
                "kind": "implementation", "implements": "@fixture/check@^1.0", "platform": "web",
                "targets": ["web"], "shapes": {"VendorStatus": {"mode": "enum<active|none>"}},
                "names": [
                    {"source": "vendorStatus", "answers": "VendorStatus"},
                    {"source": "vendorDirect", "answers": "enum<granted|unknown>"}
                ]
            })
            .to_string(),
        );
        let err = refusal(app.load(&format!(
            "use vendorStatus, vendorDirect from \"@vendor/driver\"\n{VIEW}"
        )));
        for expected in [
            "@vendor/driver: `VendorStatus.mode` lists `active` first. Move `none` first.",
            "@vendor/driver: the answer of `vendorDirect` lists `granted` first. Move `unknown` first.",
        ] {
            assert!(err.lines().any(|line| line == expected), "{err}");
        }
    }

    #[test]
    fn names_the_declared_shape_in_a_refusal_even_when_scoped() {
        let app = App::new();
        let names = r#"[{"source":"status","answers":"Status"}]"#;
        app.interface(
            "@fixture/first",
            r#"{"Status":{"state":"enum<unknown|granted>"}}"#,
            names,
            None,
        );
        app.interface(
            "@fixture/second",
            r#"{"Status":{"state":"enum<granted|unknown>"}}"#,
            names,
            None,
        );
        let err = refusal(app.load(&format!(
            r#"use status from "@fixture/first"
use status as second from "@fixture/second"
{VIEW}"#
        )));
        assert!(
            err.contains("@fixture/second")
                && err.contains("`Status.state`")
                && !err.contains("__exact"),
            "{err}"
        );
    }

    #[test]
    fn names_the_declared_shape_when_its_scoped_name_is_also_declared() {
        let app = App::new();
        app.interface(
            "@fixture/check",
            r#"{
                "PrintCheckout":{"state":"enum<granted|unknown>"},
                "PrintCheckout__exact":{"state":"enum<unknown|granted>"}
            }"#,
            r#"[{"source":"status","answers":"PrintCheckout"}]"#,
            None,
        );
        let err = refusal(app.load(&format!(
            r#"use status from "@fixture/check"
shape PrintCheckout
  ready: bool
{VIEW}"#
        )));
        assert_eq!(
            err,
            "@fixture/check: `PrintCheckout.state` lists `granted` first. Move `unknown` first."
        );
    }

    #[test]
    fn checks_required_fields_from_an_endorsed_implementation() {
        let app = App::new();
        app.interface(
            "@fixture/check",
            r#"{"Outer":{"inner":"Inner"}}"#,
            r#"[{"source":"status","answers":"Outer"}]"#,
            Some(json!({
                "kind":"implementation", "implements":"@fixture/check@^1.0", "platform":"web",
                "targets":["web"], "shapes":{"Inner":{"state":"enum<granted|unknown>"}}
            })),
        );
        let err = refusal(app.load(&format!("use status from \"@fixture/check\"\n{VIEW}")));
        assert!(
            err.contains("@fixture/check") && err.contains("`Inner.state`"),
            "{err}"
        );
    }

    #[test]
    fn every_package_declaration_passes() {
        let packages = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages");
        let app = App::new();
        let mut inventory = Vec::new();
        let mut implementations = 0;
        for dir in children(&packages).filter(|dir| dir.join("exact.json").is_file()) {
            let manifest = fs::read(dir.join("package.json")).unwrap();
            let package: Value = serde_json::from_slice(&manifest).unwrap();
            let name = package["name"].as_str().unwrap();
            let installed = Path::new("node_modules").join(name);
            app.write(installed.join("package.json"), manifest);
            let mut declarations = vec![(name.to_owned(), installed.join("exact.json"))];
            app.write(
                &declarations[0].1,
                fs::read(dir.join("exact.json")).unwrap(),
            );
            for sub in children(&dir).filter(|sub| sub.join("exact.json").is_file()) {
                let subpath = sub.file_name().unwrap().to_str().unwrap();
                let path = installed.join(subpath).join("exact.json");
                app.write(&path, fs::read(sub.join("exact.json")).unwrap());
                declarations.push((format!("{name}/{subpath}"), path));
                implementations += 1;
            }
            inventory.push((name.to_owned(), declarations));
        }
        assert!(inventory.len() >= 60 && implementations >= 100);
        inventory.sort_by(|a, b| a.0.cmp(&b.0));

        let mut failures = Vec::new();
        for (name, declarations) in inventory {
            app.write(
                "app.ts",
                declarations
                    .iter()
                    .map(|(spec, _)| format!("import {spec:?};\n"))
                    .collect::<String>(),
            );
            match app.load(VIEW) {
                Ok((_, sources)) => {
                    for (spec, path) in declarations {
                        if !sources.paths().contains(&app.0.join(path)) {
                            failures.push(format!("{spec}: declaration did not load"));
                        }
                    }
                }
                Err(errors) => failures.extend(
                    errors
                        .iter()
                        .map(|e| format!("{name}: {}: {}", e.id, e.message)),
                ),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    fn children(path: &Path) -> impl Iterator<Item = PathBuf> {
        fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
    }
}
