//! A JavaScript build's analyzed sheet (LLP 1048.007 D4): a rendered page
//! carries the rules of it its document selects, and a site that renders a
//! page does not start without the sheet and the node tables.

use super::serve::{dist, get, serving, BOUND, JS_SHELL};
use exact_plan::{Plan, Value};
use exact_render::{Serve, Server};
use exact_runner::{DataError, DataSource};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

struct Nothing;

impl DataSource for Nothing {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }
}

const SHEET: &str = r#"[["","main{margin:0}",[["t:main"]]],["","aside{color:red}",[["t:aside"]]]]"#;

/// A JavaScript build's site of `plan` whose sheet holds a rule the page
/// selects and one it does not.
fn site(name: &str, plan: &Plan) -> super::Dist {
    let dir = dist(name);
    super::js_site(&dir, plan);
    let shell = JS_SHELL.replace("p{margin:0}", "main{margin:0}aside{color:red}");
    std::fs::write(dir.join("shell.html"), shell).unwrap();
    std::fs::write(dir.join(".gen/page-style.json"), SHEET).unwrap();
    dir
}

fn serve(dir: &Path) -> Serve {
    Serve {
        dist: dir.to_path_buf(),
        port: 0,
        name: "Sheet".into(),
        origin: None,
        deadline: BOUND,
        renders: 1,
        queue: 4,
        viewport: Default::default(),
        lifetime: Duration::from_secs(60),
        generations: None,
    }
}

const PAGE: &str = "routes nav\n  home \"/\" render=request\n\ncomponent App\n  view\n    main\n      text t(\"title\")\n";

/// `PAGE` with a strings table for each of `locales`.
fn localized(name: &str, locales: &[&str]) -> Plan {
    let app = dist(name);
    std::fs::create_dir_all(app.join("strings")).unwrap();
    std::fs::write(app.join("app.contract"), PAGE).unwrap();
    for locale in locales {
        let table = app.join(format!("strings/{locale}.json"));
        std::fs::write(table, r#"{"title": "Home"}"#).unwrap();
    }
    contract::compile_path(&app.join("app.contract")).unwrap()
}

#[test]
fn a_served_page_carries_its_own_rules_whatever_the_plans_locales() {
    super::warm_transport();
    for locales in [&["en"][..], &["en", "de"]] {
        let plan = localized(&format!("sheet-app-{}", locales.len()), locales);
        let dir = site(&format!("sheet-{}", locales.len()), &plan);
        let served = serving(Server::bind(serve(&dir), plan, "").unwrap(), || Nothing);
        let (status, _, body) = get(served.addr, "/");
        assert_eq!(status, 200);
        assert!(body.contains(">Home<"), "{locales:?}: {body}");
        assert!(body.contains("main{margin:0}"), "{locales:?}: {body}");
        assert!(!body.contains("aside{color:red}"), "{locales:?}: {body}");
    }
}

#[test]
fn a_site_that_renders_does_not_start_without_its_sheet_and_node_tables() {
    super::warm_transport();
    let rendered = contract::compile(&PAGE.replace("t(\"title\")", "\"Home\"")).unwrap();
    let dir = site("sheet-required", &rendered);
    let bind = |plan: &Plan| {
        Server::bind(serve(&dir), plan.clone(), "")
            .map(drop)
            .map_err(|e| e.to_string())
    };
    let shell = dir.join("shell.html").to_string_lossy().into_owned();
    let cli = |plan: &Plan| {
        let args = ["--shell", &shell, "/"].map(str::to_owned);
        let status = exact_render::main_with(&plan.encode(), || Nothing, args, &mut Vec::new());
        format!("{status:?}") == format!("{:?}", ExitCode::SUCCESS)
    };
    assert_eq!(bind(&rendered), Ok(()));
    assert!(cli(&rendered));
    let nodes = std::fs::read_to_string(dir.join(".gen/nodes.json")).unwrap();
    for (file, whole) in [
        (".gen/page-style.json", SHEET),
        (".gen/nodes.json", &*nodes),
    ] {
        let at = dir.join(file);
        for broken in [None, Some("{")] {
            match broken {
                Some(text) => std::fs::write(&at, text).unwrap(),
                None => std::fs::remove_file(&at).unwrap(),
            }
            let refused = bind(&rendered).unwrap_err();
            assert!(refused.contains(&*at.to_string_lossy()), "{refused}");
            assert!(!cli(&rendered), "{file}: {broken:?}");
            // A plan whose routes all render on the client reads neither file
            for client in [
                PAGE.replace(" render=request", ""),
                "component App\n  view\n    main\n      text \"Home\"\n".into(),
            ] {
                let client =
                    contract::compile(&client.replace("t(\"title\")", "\"Home\"")).unwrap();
                assert_eq!(bind(&client), Ok(()), "{file}: {broken:?}");
            }
        }
        std::fs::write(&at, whole).unwrap();
    }
    assert_eq!(bind(&rendered), Ok(()));
    // A node table is one plan's: not a plan's whose only difference is a style, which can number the classes
    // anew, and a table that marks nothing is no exception.
    let restyled =
        contract::compile(&PAGE.replace("t(\"title\")", "\"Home\" color=\"#aa0000\"")).unwrap();
    for (table, plan) in [
        (&*nodes, &restyled),
        (
            r#"{"plan":"","sites":false,"media":{},"nodes":{}}"#,
            &rendered,
        ),
    ] {
        std::fs::write(dir.join(".gen/nodes.json"), table).unwrap();
        let refused = bind(plan).unwrap_err();
        let named = format!(
            "{}: it was built from plan {}, and the plan served is plan {}; ",
            dir.join(".gen/nodes.json").display(),
            serde_json::from_str::<serde_json::Value>(table).unwrap()["plan"]
                .as_str()
                .unwrap(),
            exact_web::document::plan_digest(plan),
        );
        assert!(refused.contains(&named), "{refused}");
        assert!(!cli(plan));
        // `--serve <dist> --plan <path>` names the plan by the path given.
        let at = "--plan baked/app.plan";
        let refused = Server::bind_named(serve(&dir), plan.clone(), "", at)
            .map(drop)
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains(&format!(", and {at} is plan ")),
            "{refused}"
        );
    }
}

#[test]
fn streamed_and_buffered_pages_follow_the_plans_manifest_lang_over_the_shell() {
    super::warm_transport();
    let source = "shape Page\n  lang: string\n  dir: string\nroutes nav\n  home \"/\" render=request\n\ncomponent App\n  resource page = exactPage() as shape Page\n  view\n    main\n      text `${page.lang}|${page.dir}`\n";
    let omitted = contract::compile(source).unwrap();
    let dir = site("sheet-lang-omitted", &omitted);
    let pt_shell = JS_SHELL
        .replace("<html lang=\"en\">", "<html lang=\"pt-BR\">")
        .replace("p{margin:0}", "main{margin:0}aside{color:red}");
    std::fs::write(dir.join("shell.html"), pt_shell).unwrap();
    let served = serving(Server::bind(serve(&dir), omitted, "").unwrap(), || Nothing);
    let (streamed, _) = super::boot::navigate(served.addr, "/");
    let (status, _, buffered) = get(served.addr, "/");
    assert_eq!(status, 200);
    for (kind, html) in [("streamed", &streamed), ("buffered", &buffered)] {
        assert!(
            html.starts_with("<!doctype html>\n<html lang=\"en\" dir=\"ltr\">"),
            "{kind}: {html}"
        );
        assert!(html.contains(">en|ltr<"), "{kind}: {html}");
    }

    let mut declared = contract::compile(source).unwrap();
    declared.set_lang("pt-BR");
    let dir = site("sheet-lang-declared", &declared);
    let served = serving(Server::bind(serve(&dir), declared, "").unwrap(), || Nothing);
    let (streamed, _) = super::boot::navigate(served.addr, "/");
    let (status, _, buffered) = get(served.addr, "/");
    assert_eq!(status, 200);
    for (kind, html) in [("streamed", &streamed), ("buffered", &buffered)] {
        assert!(
            html.starts_with("<!doctype html>\n<html lang=\"pt-BR\" dir=\"ltr\">"),
            "{kind}: {html}"
        );
        assert!(html.contains(">pt-BR|ltr<"), "{kind}: {html}");
    }
}
