//! Every spelling of a JSON document that repeats one member of one object, at any depth: a
//! trust document with a repeated member name has no one reading, so every entry point refuses
//! each (LLP 1026 D11). The bake's tests include this file by path.

use serde_json::Value;

/// For each member of each object in `document`, the document written compactly with that
/// member repeated as `null`: once before it, which a reader keeping the last value would not
/// see, and once after it, which a reader keeping the first would not.
pub fn repeated_member_spellings(document: &Value) -> Vec<String> {
    let mut members = 0;
    write(document, None, &mut members, &mut String::new());
    assert!(members > 0, "{document} has no member to repeat");
    (0..members)
        .flat_map(|at| [true, false].map(|before| (at, before)))
        .map(|target| {
            let mut out = String::new();
            write(document, Some(target), &mut 0, &mut out);
            out
        })
        .collect()
}

fn write(value: &Value, target: Option<(usize, bool)>, member: &mut usize, out: &mut String) {
    match value {
        Value::Object(object) => {
            out.push('{');
            for (index, (name, value)) in object.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let name = serde_json::to_string(name).unwrap();
                let repeat = target
                    .filter(|&(at, _)| at == *member)
                    .map(|(_, before)| before);
                *member += 1;
                if repeat == Some(true) {
                    out.push_str(&format!("{name}:null,"));
                }
                out.push_str(&format!("{name}:"));
                write(value, target, member, out);
                if repeat == Some(false) {
                    out.push_str(&format!(",{name}:null"));
                }
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, target, member, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}
