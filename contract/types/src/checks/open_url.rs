//! `openURL(url[, id][, target="_self" | "_blank"])`: the URL, optionally the
//! element whose `change` hears whether it opened, and optionally the web
//! browsing context target (LLP 1133.000 §2).

use super::{err, infer, Scope, Shapes, Ty, TypeError};
use contract_syntax::{Expr, Span};

/// One or two positional strings (`url`, optional `id`), plus an optional
/// literal `target="_self"` or `target="_blank"`.
pub(super) fn args(
    args: &[Expr],
    scope: &Scope,
    shapes: &Shapes,
    span: Span,
) -> Result<(), TypeError> {
    const USAGE: &str = "`openURL` takes the URL, optionally the `id` of the element whose `change` hears `opened` or `failed`, and optionally `target=\"_self\"` or `target=\"_blank\"`: `openURL(url)`, `openURL(url, \"opened\")`, `openURL(url, target=\"_self\")`";
    if args.is_empty() {
        return err("type-open-url-argument", USAGE, span);
    }
    let mut positional = 0usize;
    let mut saw_named = false;
    let mut saw_target = false;
    for arg in args {
        match arg {
            Expr::NamedArg(name, value, at) => {
                saw_named = true;
                if name != "target" || saw_target {
                    return err("type-open-url-argument", USAGE, *at);
                }
                saw_target = true;
                match value.as_ref() {
                    Expr::Str(s, _) if s == "_self" || s == "_blank" => {}
                    _ => return err("type-open-url-argument", USAGE, value.span()),
                }
            }
            _ => {
                if saw_named || positional >= 2 {
                    return err("type-open-url-argument", USAGE, arg.span());
                }
                if Ty::String.unify(&infer(arg, scope, shapes)?).is_none() {
                    return err("type-open-url-argument", USAGE, arg.span());
                }
                positional += 1;
            }
        }
    }
    if positional == 0 {
        return err("type-open-url-argument", USAGE, span);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::check;
    use contract_syntax::parse;

    fn run(call: &str) -> Result<(), String> {
        let src = format!(
            "component A\n  state url = \"https://example.com\"\n  action go\n    {call}\n  view\n    button press=go\n      text \"go\"\n"
        );
        let parsed = parse(&src).map_err(|e| format!("parse: {}", e.message))?;
        check(&parsed, |_| false)
            .map(|_| ())
            .map_err(|e| e.id.to_string())
    }

    #[test]
    fn open_url_target_forms() {
        for ok in [
            r#"openURL(url)"#,
            r#"openURL(url, "opened")"#,
            r#"openURL(url, target="_self")"#,
            r#"openURL(url, target="_blank")"#,
            r#"openURL(url, "opened", target="_self")"#,
            r#"openURL(url, "opened", target="_blank")"#,
        ] {
            assert_eq!(run(ok), Ok(()), "expected valid: {ok}");
        }
        for bad in [
            r#"openURL()"#,
            r#"openURL(target="_self")"#,
            r#"openURL(url, "opened", "extra")"#,
            r#"openURL(url, target="_top")"#,
            r#"openURL(url, target=url)"#,
            r#"openURL(url, replace=true)"#,
            r#"openURL(url, target="_self", target="_blank")"#,
            r#"openURL(target="_self", url)"#,
        ] {
            assert_eq!(
                run(bad),
                Err("type-open-url-argument".into()),
                "expected refusal: {bad}"
            );
        }
    }
}
