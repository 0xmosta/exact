//! The generic families among a font stack's member kinds (LLP 1019 D3),
//! and an unquoted family's name.

use crate::StackMemberKind;

/// The family an unquoted member of a `font-family` list names: its
/// identifiers joined by single spaces (CSS Fonts 4 §2.1), so `Times  New
/// Roman` is the family `"Times New Roman"` is.
pub fn css_family_name(member: &str) -> String {
    member
        .split([' ', '\t', '\n', '\r', '\x0c'])
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl StackMemberKind {
    /// The generic family an unquoted member of a `font-family` list names,
    /// in any case: every kind's name but a family's.
    pub fn generic(name: &str) -> Option<StackMemberKind> {
        StackMemberKind::from_name(&name.to_ascii_lowercase())
            .filter(|kind| *kind != StackMemberKind::Family)
    }

    /// The kind a native host draws: `-apple-system`, WebKit's name for the
    /// system face, is `system-ui` there. Only the web reads the kind itself,
    /// and writes it as the author did, so a browser that does not know it
    /// tries the next family (expo/exact#2626).
    pub fn native(self) -> StackMemberKind {
        match self {
            StackMemberKind::AppleSystem => StackMemberKind::SystemUi,
            kind => kind,
        }
    }
}
