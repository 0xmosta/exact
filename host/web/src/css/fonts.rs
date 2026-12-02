//! CSS names for the plan's font families and stacks.
use super::css_string;

/// The generic families every browser draws (CSS Fonts 4, "Generic font
/// families"). One in a list always matches, so a list that names one needs
/// no fallback.
const GENERICS: [&str; 9] = [
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "math",
    "emoji",
    "fangsong",
];

/// The words a family is named by only as a string: unquoted, each is a
/// generic or a CSS-wide keyword.
const KEYWORDS: [&str; 10] = [
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "inherit",
    "initial",
    "unset",
    "revert",
    "revert-layer",
    "default",
];

/// The CSS generic a `ui-*` generic means. Only Safari knows the `ui-*`
/// families: elsewhere a bare one names no font and the text falls to the
/// browser's default, Times (every Markdown code block in Chrome). Sans-serif
/// and rounded go through `system-ui`, the face Apple's `ui-*` families are.
fn ui_fallback(generic: &str) -> Option<&'static str> {
    Some(match generic {
        "ui-monospace" => "monospace",
        "ui-serif" => "serif",
        "ui-sans-serif" | "ui-rounded" => "system-ui, sans-serif",
        _ => return None,
    })
}

/// A family list as the page reads it (font_family_cases.tsv, which
/// host/web-js/font-family.js writes too): each member where the author wrote
/// it, so the browser resolves the list. A list that names a `ui-*` generic
/// and no CSS generic ends with what its first `ui-*` generic means
/// ([`ui_fallback`]): where a browser knows the `ui-*` families the first
/// always draws, and where it knows none every family the author listed is
/// tried before the fallback.
#[derive(Default)]
struct FamilyList {
    members: Vec<String>,
    fallback: Option<&'static str>,
    generic: bool,
}

impl FamilyList {
    /// Add `name`, lower-case and unquoted, when it is a generic family.
    fn generic(&mut self, name: &str) -> bool {
        if let Some(fallback) = ui_fallback(name) {
            self.fallback.get_or_insert(fallback);
        } else if GENERICS.contains(&name) {
            self.generic = true;
        } else {
            return false;
        }
        self.members.push(name.into());
        true
    }

    /// Add the family `name`: bare when it is one CSS identifier (ASCII or
    /// not, no escape, not beginning `--`) and no keyword, as authors write
    /// `-apple-system` and `Arial`; else a string.
    fn family(&mut self, name: &str) {
        let rest = name.strip_prefix('-').unwrap_or(name);
        let start = |c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii();
        let identifier = rest.starts_with(start)
            && rest
                .chars()
                .all(|c| start(c) || c.is_ascii_digit() || c == '-');
        let lower = name.to_ascii_lowercase();
        let keyword = GENERICS.contains(&lower.as_str()) || KEYWORDS.contains(&lower.as_str());
        self.members.push(if identifier && !keyword {
            name.into()
        } else {
            css_string(name)
        });
    }

    fn css(mut self) -> String {
        if !self.generic {
            self.members.extend(self.fallback.map(String::from));
        }
        self.members.join(", ")
    }
}

/// A runtime list as safe CSS family members in authored fallback order.
pub fn runtime_font_family(list: &str) -> String {
    let mut out = FamilyList::default();
    for member in exact_runner::bridge::runtime_family_members(list) {
        if member.quoted || !out.generic(&member.name.to_ascii_lowercase()) {
            out.family(&member.name);
        }
    }
    out.css()
}

/// CSS family aliases for declared fonts; local families keep their CSS names.
pub fn font_alias(plan: &exact_plan::Plan, family: exact_plan::FamiliesId) -> String {
    let row = plan.familie(family);
    if row.faces.len == 0 {
        return plan.str(row.name).into();
    }
    let i = plan
        .stacks
        .iter()
        .position(|s| {
            s.members.len == 1
                && plan.stack_member(s.members.iter().next().unwrap()).family == Some(family)
        })
        .unwrap_or(8 + family.0 as usize);
    format!("ExactPlanStack{i}")
}

/// Every stack's complete CSS fallback list in authored order. A declared
/// family is its `ExactPlanStack<n>` alias, a string.
pub fn font_family_names(plan: &exact_plan::Plan) -> Vec<String> {
    plan.stacks
        .iter()
        .map(|stack| {
            let mut out = FamilyList::default();
            for id in stack.members.iter() {
                let member = plan.stack_member(id);
                match member.family {
                    Some(family) if plan.familie(family).faces.len == 0 => {
                        out.family(plan.str(plan.familie(family).name))
                    }
                    Some(family) => out.members.push(css_string(&font_alias(plan, family))),
                    // `-apple-system` is no generic to a browser: a family,
                    // which one that does not know it passes over.
                    None => {
                        let name = member.kind.name();
                        if !out.generic(name) {
                            out.family(name);
                        }
                    }
                }
            }
            out.css()
        })
        .collect()
}

#[cfg(test)]
mod runtime_font_tests {
    /// Every case of font_family_cases.tsv, which font-family.js reads too.
    #[test]
    fn a_runtime_list_is_written_as_the_shared_cases_say() {
        let cases = include_str!("../font_family_cases.tsv").lines();
        for case in cases.filter(|line| !line.starts_with('#')) {
            let mut columns = case.split('\t');
            let (written, served) = (columns.next().unwrap(), columns.next().unwrap());
            assert_eq!(super::runtime_font_family(written), served, "{written}");
        }
    }

    #[test]
    fn a_name_that_is_no_identifier_is_an_escaped_string() {
        assert_eq!(
            super::runtime_font_family("'A\"B\n', '1Arial', Büro"),
            "\"A\\\"B\\a \", \"1Arial\", Büro"
        );
    }
}
