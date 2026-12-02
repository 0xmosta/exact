//! LLP 1116.014 D2: the lines builders wrote that failed to compile, each in
//! a minimal contract that otherwise compiles, and each refused with the edit
//! that fixes it leading the message. Taken from the bake-off's Exact2 builds
//! (rounds 13 and 14, LLP 1116.013's comparison). A failure the logs show
//! next joins the list.
//!
//! The edit is also run: each case names what the message tells the builder
//! to write, and that must build, so a message cannot point at a spelling the
//! compiler refuses too.

const HEAD: &str = "shape Item\n  id: string\n  name: string\n\ncomponent App\n  state on = true\n  action go\n    on = not on\n";

/// A component with `state` (whole lines under the component, actions too)
/// and `view` (the lines under a `column`).
fn app(state: &str, view: &str) -> String {
    let view: String = view.lines().map(|l| format!("      {l}\n")).collect();
    format!("{HEAD}{state}  view\n    column testId=\"root\"\n{view}")
}

struct Case {
    /// What the builder wrote: the component's extra lines, and the view.
    wrote: (&'static str, &'static str),
    id: &'static str,
    /// The edit the message leads with.
    leads: &'static str,
    /// The edits that build, as the message tells them.
    fixed: &'static [(&'static str, &'static str)],
}

const WRITES_LIST: &str =
    "  state queue = []\n  action add\n    queue = [Item(id=\"a\", name=\"A\")]\n";
const ITEMS: &str = "  state items = [Item(id=\"a\", name=\"A\")]\n";

const CASES: &[Case] = &[
    // The platform's tint, in the words a builder has for it.
    Case {
        wrote: ("", "text \"a\" color=\"-exact-tint\""),
        id: "lower-attr-value",
        leads: "write `color=\"AccentColor\"`, the accent:",
        fixed: &[("", "text \"a\" color=\"AccentColor\"")],
    },
    Case {
        wrote: ("", "text \"a\" color=\"-exact-accent\""),
        id: "lower-attr-value",
        leads: "write `color=\"AccentColor\"`, the accent:",
        fixed: &[("", "text \"a\" color=\"AccentColor\"")],
    },
    Case {
        wrote: ("", "text \"a\" color=\"-exact-tint-color\""),
        id: "lower-attr-value",
        leads: "write `color=\"AccentColor\"`, the accent:",
        fixed: &[("", "text \"a\" color=\"AccentColor\"")],
    },
    Case {
        wrote: ("", "column background-color=\"-exact-tint-background\"\n  text \"a\""),
        id: "lower-attr-value",
        leads: "write `background-color=\"AccentColor\"` for the full accent, or `\"Highlight\"` for a tinted wash:",
        fixed: &[
            ("", "column background-color=\"AccentColor\"\n  text \"a\""),
            ("", "column background-color=\"Highlight\"\n  text \"a\""),
        ],
    },
    // UIKit's names, which Exact's roles drop the `system-` from.
    Case {
        wrote: ("", "column background-color=\"-exact-system-grouped-background\"\n  text \"a\""),
        id: "lower-attr-value",
        leads: "write `background-color=\"-exact-grouped-background\"`:",
        fixed: &[("", "column background-color=\"-exact-grouped-background\"\n  text \"a\"")],
    },
    Case {
        wrote: ("", "column background-color=\"-exact-system-fill\"\n  text \"a\""),
        id: "lower-attr-value",
        leads: "write `background-color=\"-exact-fill\"`:",
        fixed: &[("", "column background-color=\"-exact-fill\"\n  text \"a\"")],
    },
    Case {
        wrote: ("", "column background-color=\"-exact-system-background\"\n  text \"a\""),
        id: "lower-attr-value",
        leads: "write `background-color=\"-exact-background\"`:",
        fixed: &[("", "column background-color=\"-exact-background\"\n  text \"a\"")],
    },
    // A role in a shorthand.
    Case {
        wrote: ("", "column border=\"1px solid -exact-tint\"\n  text \"a\""),
        id: "lower-css-shorthand",
        leads: "write `border=\"1px solid AccentColor\"`, the accent:",
        fixed: &[("", "column border=\"1px solid AccentColor\"\n  text \"a\"")],
    },
    // A quoted number.
    Case {
        wrote: ("", "text \"a\" font-weight=\"700\""),
        id: "lower-attr-value",
        leads: "write `font-weight=700`:",
        fixed: &[("", "text \"a\" font-weight=700")],
    },
    // `empty()` outside a resource's `else`.
    Case {
        wrote: ("  state items = empty()\n", "text \"a\""),
        id: "type-unknown-function",
        leads: "write `[]` for an empty list; `empty()` is only a resource's `else`",
        fixed: &[(WRITES_LIST, "text \"a\"")],
    },
    // A `for` with no key.
    Case {
        wrote: (ITEMS, "for i in items\n  text i.name"),
        id: "syntax-expected",
        leads: "add `key=i.<its id field>`,",
        fixed: &[(ITEMS, "for i in items key=i.id\n  text i.name")],
    },
    // A section's header and footer, where UIKit draws them.
    Case {
        wrote: ("", "list appearance=\"auto\"\n  section\n    row\n      text \"x\"\n    header\n      text \"late\""),
        id: "lower-grouped-list",
        leads: "move `header` to the section's first line:",
        fixed: &[("", "list appearance=\"auto\"\n  section\n    header\n      text \"late\"\n    row\n      text \"x\"")],
    },
    Case {
        wrote: ("", "list appearance=\"auto\"\n  section\n    if on\n      header\n        text \"h\"\n    row\n      text \"x\""),
        id: "lower-grouped-list",
        leads: "move `header` to the section's first line, outside `if`:",
        fixed: &[
            ("", "list appearance=\"auto\"\n  section\n    header\n      text (on ? \"h\" : \"g\")\n    row\n      text \"x\""),
            ("", "list appearance=\"auto\"\n  if on\n    section\n      header\n        text \"h\"\n      row\n        text \"x\"\n  else\n    section\n      row\n        text \"x\""),
        ],
    },
    Case {
        wrote: ("", "list appearance=\"auto\"\n  section\n    row\n      text \"x\"\n    if on\n      footer\n        text \"f\""),
        id: "lower-grouped-list",
        leads: "move `footer` to the section's last line, outside `if`:",
        fixed: &[("", "list appearance=\"auto\"\n  section\n    row\n      text \"x\"\n    footer\n      text (on ? \"f\" : \"g\")")],
    },
    // `buttonStyle` on a custom face.
    Case {
        wrote: ("", "button press=go buttonStyle=\"filled\"\n  row\n    text \"a\"\n    text \"b\""),
        id: "lower-button-style",
        leads: "a native button shows `text`s and one `image`, not a `row`",
        fixed: &[
            ("", "button press=go buttonStyle=\"filled\"\n  text \"a\""),
            ("", "button press=go\n  row\n    text \"a\"\n    text \"b\""),
            ("", "button press=go appearance=\"none\"\n  row\n    text \"a\"\n    text \"b\""),
        ],
    },
    Case {
        wrote: ("", "button press=go buttonStyle=\"filled\" aria-label=\"Add\"\n  image \"symbol:add\" width=24"),
        id: "lower-button-style",
        leads: "write `font-size=…` for the symbol's size in a native button, not `width`",
        fixed: &[
            ("", "button press=go buttonStyle=\"filled\" aria-label=\"Add\"\n  image \"symbol:add\" font-size=24"),
            ("", "button press=go buttonStyle=\"filled\" aria-label=\"Add\"\n  image \"symbol:add\""),
            ("", "button press=go aria-label=\"Add\"\n  image \"symbol:add\" width=24"),
        ],
    },
    // LLP 1116.018: the refusals whose repairs lost behaviour, each with the
    // edit that keeps it.
    Case {
        wrote: ("", "image src=\"https://example.com/a.png\" aria-label=\"A\" width=48 height=48"),
        id: "lower-attr-tag",
        leads: "write the source as the image's first argument, `image url`",
        fixed: &[("", "image \"https://example.com/a.png\" aria-label=\"A\" width=48 height=48")],
    },
    Case {
        wrote: ("  timer ticker interval=1000 running=on tick=go\n", "text \"a\""),
        id: "syntax-unknown-section",
        leads: "a timer is a `task`: write `task goTimer when on` with `every(1000, go)`",
        fixed: &[("  task goTimer when on\n    every(1000, go)\n", "text \"a\"")],
    },
    Case {
        wrote: ("", "list appearance=\"auto\"\n  section\n    row\n      text \"x\"\n    footer\n      if on\n        text \"On\" testId=\"on\"\n      else\n        text \"Off\""),
        id: "lower-grouped-list",
        leads: "write this `footer`'s 2 texts as one `text` whose words the same conditions choose",
        fixed: &[("", "list appearance=\"auto\"\n  section\n    row\n      text \"x\"\n    footer\n      text (on ? \"On\" : \"Off\")")],
    },
    Case {
        wrote: ("  state bill = \"\"\n  derive amount = parseFloat(bill)\n", "text `${amount}`"),
        id: "type-refused-idiom",
        leads: "write `parseNumber(s)` for `parseFloat`",
        fixed: &[("  state bill = \"\"\n  derive amount = match parseNumber(bill) { case some(n) => n, case none => 0 }\n", "text `${amount}`")],
    },
    Case {
        wrote: ("  state icon = \"\"\n  action pick(x: string, on: bool)\n    if on\n      icon = x\n", "input type=\"radio\" name=\"icon\" value=\"a\" checked=(icon == \"a\") change=pick(\"a\") aria-label=\"A\""),
        id: "type-handler-payload",
        leads: "declare `on: string` in `pick` (it is the radio's `value`): a radio's `change` runs only when it becomes checked",
        fixed: &[
            ("  state icon = \"\"\n  action pick(x: string, on: string)\n    icon = x\n", "input type=\"radio\" name=\"icon\" value=\"a\" checked=(icon == \"a\") change=pick(\"a\") aria-label=\"A\""),
        ],
    },
    Case {
        wrote: ("  state bill = 0\n  action edit(v: number)\n    bill = v\n", "input type=\"number\" value=`${bill}` input=edit aria-label=\"Bill\""),
        id: "type-handler-payload",
        leads: "declare `v: string` in `edit`, and read the number with `match parseNumber(v)`",
        fixed: &[("  state bill = 0\n  action edit(v: string)\n    bill = match parseNumber(v) { case some(n) => n, case none => 0 }\n", "input type=\"number\" value=`${bill}` input=edit aria-label=\"Bill\"")],
    },
    Case {
        wrote: ("", "button press=go buttonStyle=\"bordered\"\n  text \"Front\" role=\"heading\" aria-level=2"),
        id: "lower-button-style",
        leads: "put the `role` on a node beside the button",
        fixed: &[("", "text \"Card\" role=\"heading\" aria-level=2\nbutton press=go buttonStyle=\"bordered\" aria-label=\"Front\"\n  text \"Front\"")],
    },
    // The Pokédex benchmark's type badge and hand-bulleted list (LLP 1048.007).
    Case {
        wrote: ("", "row gap=4\n  text \"Fire\" display=\"inline-block\" padding=\"0 8px\""),
        id: "lower-attr-value",
        leads: "`display=\"inline-block\"` is not a `display` here",
        fixed: &[("", "row gap=4\n  text \"Fire\" padding=\"0 8px\"")],
    },
    Case {
        wrote: ("", "view role=\"list\"\n  text role=\"listitem\" display=\"list-item\" list-style-type=\"circle\" \"a\""),
        id: "lower-attr-value",
        leads: "`display=\"list-item\"` is not a `display` here (block, flex, grid or none): a list item is an `li` in a `ul` (bullets) or an `ol` (numbers), which draws its marker: write those tags and leave `display` off; `list-style-type` on the list or an item chooses the marker",
        fixed: &[
            ("", "ul list-style-type=\"circle\"\n  li \"a\""),
            ("", "ol\n  li \"a\" list-style-type=\"circle\""),
        ],
    },
];

#[test]
fn what_builders_wrote_is_refused_with_the_edit_leading_and_the_edit_builds() {
    for case in CASES {
        let source = app(case.wrote.0, case.wrote.1);
        let error =
            contract::compile(&source).expect_err(&format!("{:?} compiled:\n{source}", case.wrote));
        assert_eq!(error.id, case.id, "{}\n{source}", error.message);
        assert!(
            error.message.starts_with(case.leads),
            "the message should lead with {:?}:\n{}\n{source}",
            case.leads,
            error.message
        );
        for (state, view) in case.fixed {
            let fixed = app(state, view);
            if let Err(e) = contract::compile(&fixed) {
                panic!(
                    "the edit {:?} does not build: {} ({})\n{fixed}",
                    case.leads, e.message, e.id
                );
            }
        }
    }
}

#[test]
fn list_style_resets_reach_list_items_through_a_class_or_a_longhand() {
    let compile = |style: &str, list: &str| {
        let source = format!(
            "style Bare\n  margin=0{style}\n\n{}",
            app("", &format!("ul class=Bare{list}\n  li \"a\""))
        );
        contract::compile(&source).unwrap()
    };
    let reset = compile("", " list-style-type=\"none\"");
    assert_eq!(compile("\n  list-style=\"none\"", ""), reset);
    assert_ne!(compile("", ""), reset);
}

/// CSS Lists 3 §3.3: a marker's position is refused with where a marker is drawn, as its
/// longhand and in the shorthand, on an element and in a `style`, a state part or `@media`.
#[test]
fn a_marker_position_is_refused_with_where_a_marker_is_drawn() {
    const INSIDE: &str = "list-style-position=\"inside\"";
    let media = format!("@media (min-width: 600px)\n    {INSIDE}");
    let hover = format!(":hover\n    {INSIDE}");
    for (style, list) in [
        ("", format!("ul {INSIDE}")),
        ("", format!("ul\n  {media}")),
        (INSIDE, "ul class=Dots".into()),
        (&*media, "ul class=Dots".into()),
        (&*hover, "ul class=Dots".into()),
        ("", "ul list-style=\"square Inside\"".into()),
        ("", "ul list-style=(on ? \"outside\" : \"none\")".into()),
    ] {
        let style = match style {
            "" => String::new(),
            rows => format!("style Dots\n  {rows}\n\n"),
        };
        let source = style + &app("", &format!("{list}\n  li \"a\""));
        let message = contract::compile(&source).unwrap_err().message;
        assert!(
            message.contains("a marker is drawn outside its item"),
            "{message}\n{source}"
        );
    }
    contract::compile(&app("", "ul list-style=\"square\"\n  li \"a\"")).unwrap();
}

/// A message that names an edit never edits what is not wrong: a role that is
/// valid, a `-exact-` word that is no colour, and a colour nothing is near
/// keep their messages.
#[test]
fn a_value_nothing_names_an_edit_for_keeps_its_rule() {
    let message = |view: &str| contract::compile(&app("", view)).unwrap_err().message;
    let unknown = message("text \"a\" color=\"-exact-text\"");
    assert!(
        unknown.starts_with("choose a role (the roles: `contract vocab color`):"),
        "{unknown}"
    );
    let bleu = message("text \"a\" color=\"bleu\"");
    assert!(
        bleu.starts_with("`color=\"bleu\"` is not a valid `color`: a color is a CSS colour"),
        "{bleu}"
    );
    // A quoted word is not a number to unquote; CSS's two weight keywords
    // are named by their numbers.
    let heavy = message("text \"a\" font-weight=\"heavy\"");
    assert!(heavy.ends_with("expected integer"), "{heavy}");
    let bold = message("text \"a\" font-weight=\"bold\"");
    assert!(bold.starts_with("write `font-weight=700`"), "{bold}");
    // A value the row refuses even as a number is not told to be one.
    let negative = message("text \"a\" line-clamp=\"-1\"");
    assert!(negative.ends_with("expected integer"), "{negative}");
}

/// LLP 1116.018: two top-level nodes are refused with the wrapper that keeps
/// both, named with what they are.
#[test]
fn a_view_of_two_nodes_is_told_to_wrap_both() {
    let two = "component App\n  view\n    text \"Notes\" role=\"heading\" aria-level=1\n    text \"Nothing yet\"\n";
    let error = contract::compile(two).unwrap_err();
    assert_eq!(error.id, "lower-one-root");
    assert!(
        error
            .message
            .starts_with("wrap the view's 2 top-level nodes (`text`, `text`) in one `column`"),
        "{}",
        error.message
    );
    let wrapped = "component App\n  view\n    column\n      text \"Notes\" role=\"heading\" aria-level=1\n      text \"Nothing yet\"\n";
    contract::compile(wrapped).unwrap();
}

#[test]
fn computed_timer_refusals_recommend_a_gated_backoff_ladder() {
    for word in ["after", "every"] {
        let source = app(
            &format!("  state delay = 250\n  task retry mount\n    {word}(delay, go)\n"),
            "text \"waiting\"",
        );
        let error = contract::compile(&source).unwrap_err();
        assert_eq!(error.id, "lower-timer-literal");
        assert_eq!(error.message, format!("`{word}` needs a literal number of milliseconds (`{word}(1000, …)`). For bounded retry backoff, use one gated task per step: `task retry1 when waiting and attempt == 1` with `after(250, again)`, then steps with `after(500, again)` and `after(1000, again)` (docs/contract-for-agents.md, \"Retry backoff\"). For a wait that follows a continuous value, gate an `every(frame, check)` task and compare `performanceNow()` with the wait; a tempo follows the transport (\"Following the transport\")"));
    }
    contract::compile(&app(
        "  state waiting = true\n  state attempt = 1\n  action again\n    attempt = attempt + 1\n  task retry1 when waiting and attempt == 1\n    after(250, again)\n  task retry2 when waiting and attempt == 2\n    after(500, again)\n  task retry3 when waiting and attempt >= 3\n    after(1000, again)\n",
        "text attempt.toString()",
    ))
    .expect("the suggested ladder compiles");
}

#[test]
fn constant_attribute_templates_get_the_literal_diagnostic() {
    let compile = |attr| contract::compile(&app("", &format!("text \"a\" {attr}")));
    for (literal, template) in [
        ("width=\"30\"", "width=`30`"),
        ("width=\"30\"", "width=`${\"30\"}`"),
        ("width=\"30\"", "width=`${3}${0}`"),
        ("width=\"30\"", "width=(`${\"3\"}` + `${\"0\"}`)"),
        (
            "line-height=\"1.6470588235294117\"",
            "line-height=`${28 / 17}`",
        ),
        ("color-scheme=\"normal\"", "color-scheme=`normal`"),
        ("opacity=\"0.5\"", "opacity=`${1 / 2}`"),
        ("aria-live=\"7\"", "aria-live=`${7}`"),
        ("width=\"30\"", "width=(on ? \"unset\" : `${30}`)"),
    ] {
        let literal = compile(literal).unwrap_err();
        let template = compile(template).unwrap_err();
        assert_eq!(
            (template.id, template.message),
            (literal.id, literal.message)
        );
    }
    let unused = "component App\n  view\n    text \"ready\"\ncomponent Unused\n  view\n    box width=`${15 * 2}`\n";
    let error = contract::compile(unused).unwrap_err();
    assert_eq!(error.id, "lower-attr-value");
    assert!(error.message.contains("write `width=30`"));
    for attr in [
        "flex=`${2}`",
        "width=`${0}`",
        "max-width=`${900 / 17}rem`",
        "width=(on ? `30px` : `unset`)",
    ] {
        compile(attr).unwrap_or_else(|e| panic!("{attr}: {e}"));
    }
}

#[test]
fn number_holes_follow_the_rows_quoted_number_grammar() {
    let compile =
        |attr: &str| contract::compile(&app("  state n = 1\n", &format!("text \"a\" {attr}")));
    for (row, px) in [
        ("width", true),
        ("line-height", true),
        ("opacity", false),
        ("aria-level", false),
    ] {
        let error = compile(&format!("{row}=`${{n}}`")).unwrap_err();
        assert_eq!(error.id, "lower-attr-value", "{error}");
        assert!(
            error.message.starts_with(&format!("write `{row}=(n)`")),
            "{error}"
        );
        assert_eq!(error.message.contains("${n}px"), px, "{error}");
        compile(&format!("{row}=(n)")).unwrap();
        if px {
            compile(&format!("{row}=`${{n}}px`")).unwrap();
        }
    }
    for attr in [
        "width=`${n}${n}`",
        "width=` ${n} `",
        "width=`${n}${\"\"}`",
        "width=`${`${n}`}`",
        "width=(on ? \"unset\" : `${n}`)",
    ] {
        assert_eq!(compile(attr).unwrap_err().id, "lower-attr-value", "{attr}");
    }
    for attr in [
        "z-index=`${n}`",
        "aria-valuenow=`${n}`",
        "aria-label=`${n}`",
        "width=`${on ? \"30px\" : \"unset\"}`",
    ] {
        compile(attr).unwrap_or_else(|e| panic!("{attr}: {e}"));
    }
    assert_eq!(compile("flex=`${n}`").unwrap_err().id, "lower-attr-type");
}

#[test]
fn a_numeric_template_respects_its_element_and_the_scope_of_its_repair() {
    for view in [
        "button \"OK\" type=`button` buttonStyle=\"bordered\"",
        "svg\n      rect width=`${n}` height=` ${n} ` x=(n > 1 ? `${n}` : 0)\n      circle r=`${n}${n}`",
    ] {
        contract::compile(&format!(
            "component App\n  state n = 3\n  view\n    {view}\n"
        ))
        .unwrap();
    }
    let source = "component App\n  state amount = 30\n  view\n    Chip(size=amount)\ncomponent Chip\n  props\n    size: number\n  view\n    box width=`${size}`\n";
    let error = contract::compile(source).unwrap_err();
    assert_eq!(error.id, "lower-attr-value");
    assert!(error.message.contains("write `width=(size)`"), "{error}");
    contract::compile(&source.replace("`${size}`", "(size)")).unwrap();
}
