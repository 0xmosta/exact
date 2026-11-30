//! `contract rust` (LLP 1054.000 R4): a struct per shape, its fields in
//! declaration order, converting to and from the runner's positional record.

const CONTRACT: &str = r#"
shape Author
  handle: string
  displayName: string

shape Post
  text: string
  type: string
  likeCount: number
  liked: bool
  author: Author
  tags: string[]
  reply: option<Author>

component App
  resource posts = feed() as shape Post[]
  view
    text `${posts.length}`
"#;

#[test]
fn a_struct_per_shape_in_declaration_order() {
    let rust = contract::rust(&contract::compile(CONTRACT).unwrap(), &Default::default()).unwrap();
    let post = &rust[rust.find("pub struct Post {").unwrap()..];
    let post = &post[..post.find('}').unwrap()];
    let fields: Vec<&str> = post.lines().skip(1).map(str::trim).collect();
    assert_eq!(
        fields,
        [
            "pub text: ::std::string::String,",
            "pub r#type: ::std::string::String,",
            "pub like_count: ::core::primitive::f64,",
            "pub liked: ::core::primitive::bool,",
            "pub author: Author,",
            "pub tags: ::std::vec::Vec<::std::string::String>,",
            "pub reply: ::core::option::Option<Author>,",
        ]
    );
    assert!(rust.contains(
        "pub struct Author {\n    pub handle: ::std::string::String,\n    pub display_name: ::std::string::String,\n}"
    ));
    // The record is written in that order, and read back field by field.
    let to = &rust[rust.find("impl ContractValue for Post").unwrap()..];
    let order: Vec<usize> = [
        "self.text",
        "self.r#type",
        "self.like_count",
        "self.liked",
        "self.author",
        "self.tags",
        "self.reply",
    ]
    .iter()
    .map(|f| to.find(f).unwrap())
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert!(to.contains("like_count: ContractValue::from_value(&fields[2])?,"));
}

#[test]
fn a_shape_may_take_a_name_rust_predefines() {
    // Each struct shadows the prelude's name in the module it is included
    // into, so the generated code spells Rust's own by its path.
    let source = "shape Option\n  values: string[]\n  result: option<Result>\nshape Result\n  all: Vec[]\nshape Vec\n  first: option<String>\nshape String\n  count: number\nshape From\n  flag: bool\nshape str\n  x: number\ncomponent App\n  state row = Option(values=[], result=none)\n  view\n    text \"x\"\n";
    let rust = contract::rust(&contract::compile(source).unwrap(), &Default::default()).unwrap();
    for name in ["Option", "Result", "Vec", "String", "From", "str"] {
        assert!(rust.contains(&format!("pub struct {name} {{")), "{name}");
    }
    assert!(rust.contains(
        "pub struct Option {\n    pub values: ::std::vec::Vec<::std::string::String>,\n    pub result: ::core::option::Option<Result>,\n}"
    ));
    assert!(rust.contains("pub all: ::std::vec::Vec<Vec>,"));
    assert!(rust.contains("pub first: ::core::option::Option<String>,"));
    // No struct here is generic and none is a trait: a bare generic or
    // trait use of these names would mean the shape, and not compile.
    for bare in [
        "Option<",
        "Result<",
        "Vec<",
        "From<",
        "TryFrom<",
        "Sized",
        "&'static str",
    ] {
        let unqualified = rust
            .match_indices(bare)
            .filter(|(at, _)| !rust[..*at].ends_with(|c: char| c == ':' || c.is_alphanumeric()))
            .count();
        assert_eq!(unqualified, 0, "bare `{bare}` in:\n{rust}");
    }
    let source = "shape ContractValue\n  x: number\ncomponent App\n  state row = ContractValue(x=1)\n  view\n    text \"x\"\n";
    let error =
        contract::rust(&contract::compile(source).unwrap(), &Default::default()).unwrap_err();
    assert!(
        error.contains("ContractValue") && error.contains("rename"),
        "{error}"
    );
}

#[test]
fn rust_names_escape_keywords_and_refuse_colliding_fields() {
    let source = "shape type\n  value: number\ncomponent App\n  state row = type(value=1)\n  view\n    text \"x\"\n";
    let rust = contract::rust(&contract::compile(source).unwrap(), &Default::default()).unwrap();
    assert!(rust.contains("pub struct r#type {"));
    assert!(rust.contains("impl ContractValue for r#type {"));
    let source = "shape Row\n  a-b: number\n  a_b: number\ncomponent App\n  state row = Row(a-b=1, a_b=2)\n  view\n    text \"x\"\n";
    let error =
        contract::rust(&contract::compile(source).unwrap(), &Default::default()).unwrap_err();
    assert!(
        error.contains("a-b") && error.contains("a_b") && error.contains("Row"),
        "{error}"
    );
}

#[test]
fn both_rust_printers_refuse_type_names_that_collide_in_one_scope() {
    use exact_plan::{builder::PlanBuilder, TypesId};
    let source = "shape A-B\n  x: number\nshape A_B\n  y: string\ncomponent App\n  state one = A-B(x=1)\n  state two = A_B(y=\"two\")\n  view\n    text \"x\"\n";
    let plan = contract::compile(source).unwrap();
    let check = |result: Result<String, String>| {
        let error = result.unwrap_err();
        assert!(error.contains("A-B") && error.contains("A_B"), "{error}");
    };
    check(contract::rust(&plan, &Default::default()));
    for separate in [false, true] {
        let mut b = PlanBuilder::from_plan(plan.clone());
        for (name, extension) in [
            ("A-B", "one"),
            ("A_B", if separate { "two" } else { "one" }),
        ] {
            let ty = TypesId(
                plan.types
                    .iter()
                    .position(|t| plan.str(t.name) == name)
                    .unwrap() as u32,
            );
            let source = b.source(name, &[], ty);
            b.module(
                source,
                (extension, extension),
                name,
                false,
                false,
                "never",
                "",
                "{}",
            );
        }
        let binding = contract::module_rust(&b.finish().unwrap());
        if separate {
            assert_eq!(binding.unwrap().matches("pub struct A_B {").count(), 2);
        } else {
            check(binding);
        }
    }
}

#[test]
fn both_rust_printers_use_camel_case_for_scoped_shape_names() {
    use exact_plan::{builder::PlanBuilder, TypesId};

    let source = "shape Point__geometry_file_2\n  x: number\nshape Rect__geometry_file_2\n  points: option<Point__geometry_file_2>[]\ncomponent App\n  resource rect = load() as shape Rect__geometry_file_2\n  view\n    text \"x\"\n";
    let plan = contract::compile(source).unwrap();
    let mut b = PlanBuilder::from_plan(plan.clone());
    let ty = TypesId(
        plan.types
            .iter()
            .position(|t| plan.str(t.name) == "Rect__geometry_file_2")
            .unwrap() as u32,
    );
    let source = b.source("bounds", &[], ty);
    b.module(
        source,
        ("geometry", "@fixture/geometry"),
        "bounds",
        false,
        false,
        "never",
        "",
        "{}",
    );
    for rust in [
        contract::rust(&plan, &Default::default()).unwrap(),
        contract::module_rust(&b.finish().unwrap()).unwrap(),
    ] {
        for expected in [
            "pub struct PointGeometryFile2 {",
            "pub struct RectGeometryFile2 {",
            "pub points: ::std::vec::Vec<::core::option::Option<PointGeometryFile2>>",
        ] {
            assert!(rust.contains(expected), "{expected}\n{rust}");
        }
    }
    let source = "shape Point__geometry\n  x: number\nshape PointGeometry\n  y: number\ncomponent App\n  view\n    text \"x\"\n";
    let error =
        contract::rust(&contract::compile(source).unwrap(), &Default::default()).unwrap_err();
    assert!(
        error.contains("Point__geometry") && error.contains("PointGeometry"),
        "{error}"
    );
}

#[test]
fn rust_data_packages_in_app_json_expose_module_without_contract_use_or_app_ts() {
    let dir = std::env::temp_dir().join(format!("exact-rust-data-packages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = dir.join("node_modules/@scratch/clip");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("package.json"),
        r#"{"name":"@scratch/clip","version":"1.0.0","exports":{".":"./exact.json"}}"#,
    )
    .unwrap();
    std::fs::write(
        pkg.join("exact.json"),
        r#"{
  "kind": "interface",
  "name": "@scratch/clip",
  "version": "1.0.0",
  "shapes": {"Clip": {"text": "string"}},
  "names": [{"send": "readText", "request": true, "answers": "Clip"}]
}"#,
    )
    .unwrap();
    let entry = dir.join("app.contract");
    std::fs::write(&entry, "component App\n  view\n    text \"hi\"\n").unwrap();
    std::fs::write(
        dir.join("app.json"),
        r#"{
  "app": {"id": "com.example.clipper", "name": "Clipper"},
  "rust": {"data": {"crate": "clipper-data", "type": "clipper_data::Clipper", "packages": ["@scratch/clip"]}}
}"#,
    )
    .unwrap();

    let plan = contract::compile_path(&entry).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        plan.modules
            .iter()
            .any(|m| plan.str(m.extension) == "clip" && plan.str(m.declared) == "readText"),
        "expected clip.readText in plan.modules"
    );
    let rust = contract::module_rust(&plan).unwrap();
    assert!(rust.contains("pub mod clip {"), "{rust}");
    assert!(rust.contains("pub fn read_text("), "{rust}");

    let graph = contract::source_graph(&entry);
    assert!(
        graph
            .consulted
            .iter()
            .any(|p| p.file_name().is_some_and(|n| n == "app.json")),
        "app.json must be recorded in consulted inputs: {:?}",
        graph.consulted
    );
    assert!(
        graph.packages.iter().any(|p| p.name == "@scratch/clip"),
        "expected @scratch/clip in graph.packages"
    );

    // Unknown package fails clearly naming app.json.
    std::fs::write(
        dir.join("app.json"),
        r#"{
  "app": {"id": "com.example.clipper", "name": "Clipper"},
  "rust": {"data": {"crate": "clipper-data", "type": "clipper_data::Clipper", "packages": ["@scratch/missing"]}}
}"#,
    )
    .unwrap();
    let err = contract::compile_path(&entry).unwrap_err();
    assert_eq!(err.id, "app-rust-data-package", "{err}");
    assert!(
        err.message.contains("rust.data.packages") && err.message.contains("@scratch/missing"),
        "{err}"
    );

    // A non-module package (no exact.json) also fails clearly.
    let plain = dir.join("node_modules/plain-lib");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(
        plain.join("package.json"),
        r#"{"name":"plain-lib","version":"1.0.0","exports":{".":"./index.contract"}}"#,
    )
    .unwrap();
    std::fs::write(plain.join("index.contract"), "fn one(): number = 1\n").unwrap();
    std::fs::write(
        dir.join("app.json"),
        r#"{
  "app": {"id": "com.example.clipper", "name": "Clipper"},
  "rust": {"data": {"crate": "clipper-data", "type": "clipper_data::Clipper", "packages": ["plain-lib"]}}
}"#,
    )
    .unwrap();
    let err = contract::compile_path(&entry).unwrap_err();
    assert_eq!(err.id, "app-rust-data-package", "{err}");
    assert!(
        err.message.contains("plain-lib") && err.message.contains("exact.json"),
        "{err}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn named_enum_emits_rust_enum_and_ts_union_while_inline_enum_stays_string() {
    let source = r#"
enum Tool
  "pen"
  "free-hand"
  "2x"
  "self"

shape Stroke
  tool: Tool
  inlineKind: enum<"solid", "dashed">
  fallback: option<Tool>
  history: Tool[]

fn label(t: Tool): string = t == "free-hand" ? "Free" : t

component App
  state active: Tool = "pen"
  state inlineState: enum<"pen", "free-hand", "2x", "self"> = "pen"
  resource strokes = loadStrokes(active) as shape Stroke[]
  action pick(t: Tool)
    active = t
    inlineState = t
  view
    column
      text label(active)
      button press=pick("free-hand")
        text "Pick"
"#;
    let plan = contract::compile(source).unwrap_or_else(|e| panic!("compile failed: {e}"));
    // Lean embedding accepts named enums seamlessly as strings.
    let lean =
        contract::lean::lean(source, "ToolApp").unwrap_or_else(|e| panic!("lean emit failed: {e}"));
    assert!(lean.contains("def "), "{lean}");

    // Rust codegen emits `pub enum Tool` for named enum and keeps inline `enum<...>` as String.
    let rust = contract::rust(&plan, &Default::default()).unwrap();
    assert!(
        rust.contains("#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]\npub enum Tool {\n    #[default]\n    Pen,\n    FreeHand,\n    _2x,\n    Self_,\n}"),
        "{rust}"
    );
    assert!(rust.contains("pub tool: Tool,"), "{rust}");
    assert!(
        rust.contains("pub inline_kind: ::std::string::String,"),
        "{rust}"
    );
    assert!(
        rust.contains("pub fallback: ::core::option::Option<Tool>,"),
        "{rust}"
    );
    assert!(
        rust.contains("pub history: ::std::vec::Vec<Tool>,"),
        "{rust}"
    );
    assert!(rust.contains("impl ContractValue for Tool {"), "{rust}");
    assert!(
        rust.contains("impl ::core::str::FromStr for Tool {"),
        "{rust}"
    );
    assert!(rust.contains("Self::FreeHand => \"free-hand\","), "{rust}");
    assert!(
        rust.contains("\"free-hand\" => ::core::result::Result::Ok(Self::FreeHand),"),
        "{rust}"
    );

    // Every generated type/trait reference stays fully qualified (prelude shadowing safe).
    for bare in [
        "Option<",
        "Result<",
        "Vec<",
        "From<",
        "TryFrom<",
        "Sized",
        "&'static str",
    ] {
        let unqualified = rust
            .match_indices(bare)
            .filter(|(at, _)| !rust[..*at].ends_with(|c: char| c == ':' || c.is_alphanumeric()))
            .count();
        assert_eq!(unqualified, 0, "bare `{bare}` in:\n{rust}");
    }

    // TypeScript codegen exports the named union.
    let ts = contract::typescript(&plan).unwrap();
    assert!(
        ts.contains(r#"export type Tool = "pen" | "free-hand" | "2x" | "self";"#),
        "{ts}"
    );
}

#[test]
fn named_enum_refuses_bad_members_variant_collisions_and_supports_use_imports() {
    // Unknown string literal refused against named enum with edit-distance suggestion.
    let bad_lit = "enum Tool\n  \"pen\"\n  \"eraser\"\ncomponent App\n  state t: Tool = \"pne\"\n  view\n    text t\n";
    let err = contract::compile(bad_lit).unwrap_err();
    assert!(
        err.to_string().contains("Tool") && err.to_string().contains("pen"),
        "{err}"
    );

    // Empty enum refused.
    let empty = "enum Empty\ncomponent App\n  view\n    text \"x\"\n";
    assert!(contract::compile(empty).is_err());

    // Duplicate members refused.
    let dup = "enum Dup\n  \"a\"\n  \"a\"\ncomponent App\n  view\n    text \"x\"\n";
    assert!(contract::compile(dup).is_err());

    // Variant naming collision in `contract rust` refuses naming both members.
    let collide = "enum Bad\n  \"free-hand\"\n  \"free_hand\"\ncomponent App\n  state x: Bad = \"free-hand\"\n  view\n    text x\n";
    let plan = contract::compile(collide).unwrap();
    let err = contract::rust(&plan, &Default::default()).unwrap_err();
    assert!(
        err.contains("Bad")
            && err.contains("free-hand")
            && err.contains("free_hand")
            && err.contains("FreeHand"),
        "{err}"
    );

    // Cross-file `use Tool from "./tools.contract"` works cleanly.
    let dir = std::env::temp_dir().join(format!("exact-named-enum-use-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("tools.contract"),
        "enum Tool\n  \"pen\"\n  \"line\"\n  \"rect\"\n",
    )
    .unwrap();
    let entry = dir.join("app.contract");
    std::fs::write(
        &entry,
        "use Tool from \"./tools.contract\"\n\nshape Doc\n  active: Tool\n\ncomponent App\n  state current: Tool = \"pen\"\n  resource doc = getDoc(current) as shape Doc\n  view\n    text doc.active\n",
    )
    .unwrap();
    let plan = contract::compile_path(&entry).unwrap_or_else(|e| panic!("compile_path: {e}"));
    let rust = contract::rust(&plan, &Default::default()).unwrap();
    assert!(rust.contains("pub enum Tool {"), "{rust}");
    assert!(rust.contains("pub active: Tool,"), "{rust}");
    let _ = std::fs::remove_dir_all(&dir);
}
