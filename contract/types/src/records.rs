//! Records built in expressions (LLP 1035.005.000 D3): `Shape(field=expr,
//! …)` names every field of a declared shape once, none defaulted, and
//! `Shape(base, field=expr, …)` copies `base` with the named fields replaced.
//! Lowering reads the same arguments (`contract-lower`'s `record`).

use super::{checks, err, infer, Scope, Shapes, Ty, TypeError};
use contract_syntax::{Expr, Span};

/// The compiler shapes an app builds as it builds its own: the Media
/// Session's `MediaMetadata`, by the API's constructor (LLP 1098 D1), and a
/// textarea's `TextDecorations` with its spans (LLP 1114.007), a
/// Markdown node's `AtomFace` (LLP 1045.000 D2), and a capture's `clip=`
/// as Geometry's `DOMRect` (LLP 1020.002 D7).
pub const COMPILER_RECORDS: &[&str] = &[
    "MediaMetadata",
    "TextDecorations",
    "TextDecorationSpan",
    "AtomFace",
    "DOMRect",
];

/// Whether `name(…)` builds a record: a shape the app declares or one of
/// [`COMPILER_RECORDS`], never another compiler shape (`Router`,
/// `Geometry`) or a `fn`.
pub fn is_record_call(name: &str, shapes: &Shapes) -> bool {
    (shapes.declared.contains(name) || COMPILER_RECORDS.contains(&name))
        && !shapes.fns.contains_key(name)
}

/// The base a copy starts from (the one positional argument), if any.
pub fn base(args: &[Expr]) -> Option<&Expr> {
    args.first().filter(|a| !matches!(a, Expr::NamedArg(..)))
}

/// Type `shape(args)`: the shape, once every field is named exactly once
/// (or copied from a base) with a value of its type.
pub(crate) fn infer_record(
    shape: &str,
    args: &[Expr],
    span: Span,
    scope: &Scope,
    shapes: &Shapes,
) -> Result<Ty, TypeError> {
    let fields = &shapes.map[shape];
    let list = || {
        fields
            .iter()
            .map(|(f, _)| f.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let base = base(args);
    if let Some(stray) = args
        .iter()
        .skip(usize::from(base.is_some()))
        .find(|a| !matches!(a, Expr::NamedArg(..)))
    {
        return err(
            "type-record-base",
            format!(
                "`{shape}(…)` takes one positional argument, first: the `{shape}` it copies; every other argument is `field=value`"
            ),
            stray.span(),
        );
    }
    if let Some(b) = base {
        let t = infer(b, scope, shapes)?;
        let want = Ty::Record(shape.to_owned());
        if !checks::can_unify(&want, &t) {
            return err(
                "type-record-base",
                format!(
                    "`{shape}(base, …)` copies a `{shape}`, given `{t}`{}",
                    nominal_note(&want, &t, shapes)
                ),
                b.span(),
            );
        }
    }
    let mut given: Vec<&str> = Vec::new();
    for arg in args {
        let Expr::NamedArg(name, value, at) = arg else {
            continue;
        };
        let Some((_, want)) = shapes.field(shape, name) else {
            return err(
                "type-record-unknown-field",
                format!("`{shape}` has no field `{name}`; its fields are {}", list()),
                *at,
            );
        };
        if given.contains(&name.as_str()) {
            return err(
                "type-record-duplicate",
                format!("`{name}` is given twice in `{shape}(…)`"),
                *at,
            );
        }
        given.push(name);
        let t = infer(value, scope, shapes)?;
        if !checks::accepts_expr(want, value, &t, scope, shapes) {
            return err(
                "type-argument",
                format!(
                    "field `{name}` of `{shape}` is `{want}`, given `{t}`{}",
                    nominal_note(want, &t, shapes)
                ),
                value.span(),
            );
        }
    }
    if base.is_none() {
        let missing: Vec<&str> = fields
            .iter()
            .map(|(f, _)| f.as_str())
            .filter(|f| !given.contains(f))
            .collect();
        if !missing.is_empty() {
            return err(
                "type-record-missing",
                format!(
                    "`{shape}(…)` names every field, and {} {} missing: a field is never defaulted; `{shape}(base, field=value)` copies the rest from `base`",
                    missing
                        .iter()
                        .map(|f| format!("`{f}`"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    if missing.len() == 1 { "is" } else { "are" }
                ),
                span,
            );
        }
    }
    Ok(Ty::Record(shape.to_owned()))
}

const NOMINAL_SHAPE_NOTE: &str = ". The two shapes have the same fields and are distinct types.";

/// Explain a mismatch between distinct app-declared shapes with identical fields.
pub(crate) fn nominal_note(a: &Ty, b: &Ty, shapes: &Shapes) -> &'static str {
    if has_same_field_mismatch(a, b, shapes) {
        NOMINAL_SHAPE_NOTE
    } else {
        ""
    }
}

/// Whether distinct shapes with identical fields occupy the same position in two types.
fn has_same_field_mismatch(a: &Ty, b: &Ty, shapes: &Shapes) -> bool {
    match (a, b) {
        (Ty::Record(na), Ty::Record(nb)) => {
            na != nb
                && shapes.declared.contains(na)
                && shapes.declared.contains(nb)
                && same_fields(na, nb, shapes)
        }
        (Ty::Option(a), Ty::Option(b)) | (Ty::List(a), Ty::List(b)) => {
            has_same_field_mismatch(a, b, shapes)
        }
        (Ty::Action(pa), Ty::Action(pb)) if pa.len() == pb.len() => pa
            .iter()
            .zip(pb)
            .any(|(a, b)| has_same_field_mismatch(a, b, shapes)),
        _ => false,
    }
}

fn same_fields(a: &str, b: &str, shapes: &Shapes) -> bool {
    let (Some(fa), Some(fb)) = (shapes.map.get(a), shapes.map.get(b)) else {
        return false;
    };
    if fa.len() != fb.len() {
        return false;
    }
    if fa == fb {
        return true;
    }
    let mut sa: Vec<_> = fa.iter().collect();
    let mut sb: Vec<_> = fb.iter().collect();
    sa.sort_by(|x, y| x.0.cmp(&y.0));
    sb.sort_by(|x, y| x.0.cmp(&y.0));
    sa == sb
}

#[cfg(test)]
mod tests {
    use super::NOMINAL_SHAPE_NOTE;
    use crate::{check, infer, Ref, Scope, Shapes, Ty, TypeError};

    fn fail(src: &str) -> TypeError {
        let file = contract_syntax::parse(src).unwrap();
        check(&file, |_| false)
            .map(|_| ())
            .expect_err("expected refusal")
    }

    #[test]
    fn public_infer_explains_nominal_mismatches_without_source_ids() {
        let file = contract_syntax::parse(
            "component App\n  derive choice = true ? a : b\n  view\n    text \"ok\"\n",
        )
        .unwrap();
        let mut shapes = Shapes::default();
        let mut scope = Scope::default();
        for (i, (name, shape)) in [("a", "USD"), ("b", "EUR")].into_iter().enumerate() {
            shapes.declared.insert(shape.into());
            shapes
                .map
                .insert(shape.into(), vec![("amount".into(), Ty::Number)]);
            scope.push(vec![(
                name.into(),
                Ref::Local(i as u32),
                Ty::Record(shape.into()),
            )]);
        }
        let error = infer(&file.components[0].derives[0].expr, &scope, &shapes).unwrap_err();
        assert_eq!(error.id, "type-branches", "{error}");
        assert!(error.message.ends_with(NOMINAL_SHAPE_NOTE), "{error}");
    }

    #[test]
    fn list_search_mismatches_explain_nominal_shapes() {
        for method in ["includes", "indexOf"] {
            let error = fail(&format!(
                "shape USD\n  amount: number\nshape EUR\n  amount: number\ncomponent App\n  state xs = [USD(amount=1)]\n  view\n    text `${{xs.{method}(EUR(amount=2))}}`\n"
            ));
            assert_eq!(error.id, "type-argument", "{error}");
            assert!(error.message.ends_with(NOMINAL_SHAPE_NOTE), "{error}");
        }
    }

    #[test]
    fn nominal_shape_hint_fires_only_on_actual_type_mismatches() {
        let shapes = "shape USD\n  amount: number\nshape EUR\n  amount: number\n";

        for (src, id) in [
            (
                format!("{shapes}component App\n  view\n    text formatNumber(1.5, \"currency\", 2)\n"),
                "type-format-style",
            ),
            (
                format!("{shapes}component App\n  view\n    text formatNumber(1.5, \"currency\", \"XYZ\")\n"),
                "type-format-style",
            ),
            (
                format!("{shapes}component App\n  view\n    text formatNumber(1)\n"),
                "type-arity",
            ),
            (
                format!("{shapes}component App\n  props\n    value: Missing\n  view\n    text \"ok\"\n"),
                "type-unknown",
            ),
            (
                "shape asc\n  id: string\nshape desc\n  id: string\ncomponent App\n  state xs = [asc(id=\"a\")]\n  view\n    text `${sortBy(xs, x => x.id, \"up\").length}`\n"
                    .to_string(),
                "type-argument",
            ),
            (
                format!("{shapes}component App\n  state eur = EUR(amount=1)\n  derive bad = USD(amount=eur)\n  view\n    text \"ok\"\n"),
                "type-argument",
            ),
            (
                format!("{shapes}component App\n  state usd = USD(amount=1)\n  state eur = EUR(amount=1)\n  derive bad = usd + eur\n  view\n    text \"ok\"\n"),
                "type-operand",
            ),
            (
                format!("{shapes}component App\n  state usd = USD(amount=1)\n  state eurs = [EUR(amount=1)]\n  derive bad = true ? usd : eurs\n  view\n    text \"ok\"\n"),
                "type-branches",
            ),
        ] {
            let e = fail(&src);
            assert_eq!(e.id, id, "{src}\n{e}");
            assert!(
                !e.message.contains(NOMINAL_SHAPE_NOTE),
                "unexpected nominal hint for {id}: {e}"
            );
        }

        // Actual type mismatches between distinct declared shapes with identical fields get the hint.
        for (src, id) in [
            (
                format!("{shapes}component App\n  state usd = USD(amount=1)\n  view\n    Show(v=usd)\ncomponent Show\n  props\n    v: EUR\n  view\n    text `${{v.amount}}`\n"),
                "type-prop",
            ),
            (
                format!("{shapes}component App\n  provide\n    v = USD(amount=1)\n  view\n    Show()\ncomponent Show\n  inject\n    v: EUR\n  view\n    text `${{v.amount}}`\n"),
                "type-provide",
            ),
            (
                format!("{shapes}component App\n  state eur = EUR(amount=1)\n  action set\n    eur = USD(amount=2)\n  view\n    button \"go\" press=set\n"),
                "type-assign",
            ),
            (
                format!("{shapes}component App\n  state eur: EUR = USD(amount=1)\n  view\n    text `${{eur.amount}}`\n"),
                "type-state-initializer",
            ),
            (
                format!("{shapes}fn take(v: EUR): number = v.amount\ncomponent App\n  state usd = USD(amount=1)\n  view\n    text `${{take(usd)}}`\n"),
                "type-argument",
            ),
            (
                format!("{shapes}component App\n  state usd = USD(amount=1)\n  action take(v: EUR)\n    usd = USD(amount=v.amount)\n  view\n    button \"go\" press=take(usd)\n"),
                "type-argument",
            ),
            (
                format!("{shapes}shape Box\n  item: EUR\ncomponent App\n  state usd = USD(amount=1)\n  derive b = Box(item=usd)\n  view\n    text `${{b.item.amount}}`\n"),
                "type-argument",
            ),
            (
                format!("{shapes}component App\n  state eur = EUR(amount=1)\n  derive copy = USD(eur, amount=2)\n  view\n    text `${{copy.amount}}`\n"),
                "type-record-base",
            ),
            (
                format!("{shapes}component App\n  state a = [USD(amount=1)]\n  state b = [EUR(amount=1)]\n  derive both = a.concat(b)\n  view\n    text `${{both.length}}`\n"),
                "type-argument",
            ),
            (
                format!("{shapes}component App\n  state xs = [USD(amount=1), EUR(amount=2)]\n  view\n    text `${{xs.length}}`\n"),
                "type-list-item",
            ),
            (
                format!("{shapes}component App\n  state usd = USD(amount=1)\n  state eur = EUR(amount=1)\n  derive pick = true ? usd : eur\n  view\n    text `${{pick.amount}}`\n"),
                "type-branches",
            ),
            (
                format!("{shapes}component App\n  state usd = USD(amount=1)\n  state eur = EUR(amount=1)\n  derive same = usd == eur\n  view\n    text `${{same}}`\n"),
                "type-operand",
            ),
            (
                format!("{shapes}component App\n  resource a = load() as shape USD\n  resource b = load() as shape EUR\n  view\n    text `${{a.amount}} ${{b.amount}}`\n"),
                "type-source-signature",
            ),
            (
                format!("{shapes}fn convert(v: USD): EUR = v\ncomponent App\n  view\n    text \"ok\"\n"),
                "type-fn-return",
            ),
            (
                "shape Left\n  a: number\n  b: string\nshape Right\n  b: string\n  a: number\ncomponent App\n  state xs = [Left(a=1, b=\"x\"), Right(b=\"y\", a=2)]\n  view\n    text `${xs.length}`\n"
                    .to_string(),
                "type-list-item",
            ),
        ] {
            let e = fail(&src);
            assert_eq!(e.id, id, "{src}\n{e}");
            assert!(
                e.message.ends_with(NOMINAL_SHAPE_NOTE),
                "expected nominal hint for {id}: {e}"
            );
        }
    }
}
