//! The face `BadgeFace` draws of a filled box: the title's avatar on iOS and a
//! button's badge on the Mac.
use super::{
    computed, empty_box, filled, has, has_face_source, has_spoken_text, literal, opted_out, part,
    Part, Place,
};
use crate::prose::lowers_to_text;
use contract_checking::{Structure, Visit};
use contract_syntax::Span;

/// Whether `BadgeFace` draws a face of `node`, a filled box: it reads the box
/// for a shown text with characters, a symbol or a picture. `Taken`: however
/// the box's `if`s go; `Maybe`: on some arms. With it, what each arm that
/// has no face shows, which a title's avatar does not draw.
pub(super) fn badge_face(node: Visit<'_>, allow_class: bool) -> (Place, Vec<(Span, String)>) {
    let mut unplaced = Vec::new();
    let Some((_, _, attrs)) = node.element() else {
        return (Place::Free, unplaced);
    };
    if !filled(node) && !(allow_class && has(attrs, "class")) {
        return (Place::Free, unplaced);
    }
    let visible = !matches!(literal(attrs, "visibility"), Some("hidden" | "collapse"));
    let place = content(node.regions()[0], visible, &mut unplaced);
    (place, unplaced)
}

fn content(region: Structure<'_>, visible: bool, unplaced: &mut Vec<(Span, String)>) -> Place {
    region.roots().fold(Place::Free, |place, child| {
        let face = if child.is_choice() {
            Place::join(child.regions().map(|arm| {
                let start = unplaced.len();
                let face = content(arm, visible, unplaced);
                if face == Place::Free {
                    // Name the arm's shown parts once, including those
                    // inside any nested choices.
                    unplaced.truncate(start);
                    for (node, ()) in
                        arm.walk_regions_with((), |node, _| [node.is_choice().then_some(()); 2])
                    {
                        let Some((tag, _, attrs)) = node.element() else {
                            continue;
                        };
                        let part = part(node);
                        let boxed = matches!(part, Part::Box);
                        if matches!(part, Part::Hidden)
                            || opted_out(node)
                            || !shown(literal(attrs, "visibility"), visible)
                            || boxed && !filled(node) && empty_box(node)
                        {
                            continue;
                        }
                        // An unlabelled inline image can show without giving the badge text.
                        if lowers_to_text(tag)
                            && (has_spoken_text(node)
                                || !node.children().any(|run| {
                                    let Some(("image", positional, attrs)) = run.element() else {
                                        return false;
                                    };
                                    literal(attrs, "display") != Some("none")
                                        && shown(literal(attrs, "visibility"), true)
                                        && has_face_source(positional)
                                }))
                        {
                            continue;
                        }
                        let what = if boxed {
                            "this box".into()
                        } else {
                            format!("this `{tag}`")
                        };
                        unplaced.push((node.span(), what));
                    }
                }
                face
            }))
        } else if let Some((tag, positional, attrs)) = child.element() {
            let visible = shown(
                literal(attrs, "visibility"),
                visible || computed(attrs, "visibility"),
            );
            match tag {
                _ if matches!(part(child), Part::Hidden) => Place::Free,
                // A paragraph's inline runs contribute through its spoken
                // text, and a hidden paragraph draws a run that is visible.
                _ if lowers_to_text(tag) => {
                    let draws = visible
                        || child.regions()[0].walk().any(|run| {
                            run.element().is_some_and(|(_, _, attrs)| {
                                shown(literal(attrs, "visibility"), computed(attrs, "visibility"))
                            })
                        });
                    if draws && has_spoken_text(child) {
                        Place::Taken
                    } else {
                        Place::Free
                    }
                }
                "image" if visible && has_face_source(positional) => Place::Taken,
                _ => content(child.regions()[0], visible, unplaced),
            }
        } else {
            Place::Maybe
        };
        match (place, face) {
            (Place::Taken, _) | (_, Place::Taken) => Place::Taken,
            (Place::Maybe, _) | (_, Place::Maybe) => Place::Maybe,
            _ => Place::Free,
        }
    })
}

fn shown(visibility: Option<&str>, inherited: bool) -> bool {
    match visibility {
        Some("visible") => true,
        Some("hidden" | "collapse") => false,
        _ => inherited,
    }
}
