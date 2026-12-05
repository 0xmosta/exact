#[derive(Deserialize)]
struct Schema {
    #[serde(rename = "formatVersion")]
    format_version: u32,
    /// Extra header fields after the four fixed integers, in declaration
    /// order (LLP 1023 D5: `app_id`; LLP 1038 D2: `router`).
    #[serde(default)]
    header: Vec<Field>,
    tables: Vec<Table>,
    enums: BTreeMap<String, Vec<String>>,
    opcodes: Vec<Opcode>,
    stdlib: Vec<StdlibEntry>,
}

#[derive(Deserialize)]
struct Table {
    name: String,
    fields: Vec<Field>,
}

#[derive(Deserialize)]
struct Field {
    name: String,
    codec: String,
}

#[derive(Deserialize)]
struct Opcode {
    name: String,
    operands: Vec<String>,
}

#[derive(Deserialize)]
struct StdlibEntry {
    name: String,
    params: Vec<String>,
    /// The trailing parameters a call may omit, as the constant each
    /// defaults to (LLP 1088 D2), in JavaScript's spelling: for a `number`
    /// only `Number.MAX_VALUE`, an index past any end, since a plan's
    /// number constants are finite; for a literal choice only `""`, which
    /// no call can write (LLP 1116 D8: `formatNumber`'s currency code).
    #[serde(default)]
    optional: Vec<String>,
    /// Whether a call carries the format locale after its parameters, a
    /// string the compiler fills and no call writes (LLP 1054.000.003 D6).
    #[serde(default)]
    locale: bool,
    returns: String,
}

#[derive(Clone)]
enum Codec {
    U8,
    U16,
    U32,
    I32,
    F64,
    Bool,
    Str,
    Enum(String),
    Idx(String),
    Opt(String),
    Range(String),
    Code,
    Bytes,
}

fn parse_codec(s: &str) -> Codec {
    match s {
        "u8" => Codec::U8,
        "u16" => Codec::U16,
        "u32" => Codec::U32,
        "i32" => Codec::I32,
        "f64" => Codec::F64,
        "bool" => Codec::Bool,
        "str" => Codec::Str,
        "code" => Codec::Code,
        "bytes" => Codec::Bytes,
        other => {
            if let Some(n) = other.strip_prefix("enum:") {
                Codec::Enum(n.into())
            } else if let Some(t) = other.strip_prefix("idx:") {
                Codec::Idx(t.into())
            } else if let Some(t) = other.strip_prefix("opt:") {
                Codec::Opt(t.into())
            } else if let Some(t) = other.strip_prefix("range:") {
                Codec::Range(t.into())
            } else {
                panic!("format: unknown codec `{other}`")
            }
        }
    }
}

fn pascal(s: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for ch in s.chars() {
        if ch == '_' || ch == '-' {
            up = true;
        } else if up {
            out.extend(ch.to_uppercase());
            up = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn rust_type(c: &Codec) -> String {
    match c {
        Codec::U8 => "u8".into(),
        Codec::U16 => "u16".into(),
        Codec::U32 => "u32".into(),
        Codec::I32 => "i32".into(),
        Codec::F64 => "f64".into(),
        Codec::Bool => "bool".into(),
        Codec::Str => "StrId".into(),
        Codec::Enum(n) => n.clone(),
        Codec::Idx(t) => format!("{}Id", pascal(t)),
        Codec::Opt(t) => format!("Option<{}Id>", pascal(t)),
        Codec::Range(t) => format!("{}Range", pascal(t)),
        Codec::Code => "Code".into(),
        Codec::Bytes => "Bytes".into(),
    }
}

/// The one field whose Rust type is not its codec's (LLP 1121 stage 14 C2,
/// round 2): the `icons` row's `path`, a `str` on the wire like any other
/// (format.json, its bytes and FORMAT_DIGEST unchanged), typed
/// `IconPathId` in Rust so that nothing reads it as a string. An even-odd
/// icon's path carries its rule's `evenodd:` marker, which only
/// `exact_kernel::Icon` strips; `IconPathId`'s one method is the way out,
/// which `exact_runner::icon_of` alone calls (a guard test holds that).
fn icon_path(table: &str, field: &str) -> bool {
    table == "icons" && field == "path"
}

/// A row field's Rust type: its codec's, but [`icon_path`]'s.
fn field_type(table: &str, field: &Field) -> String {
    if icon_path(table, &field.name) {
        return "IconPathId".into();
    }
    rust_type(&parse_codec(&field.codec))
}

fn codec_width(codec: &Codec) -> usize {
    match codec {
        Codec::U8 | Codec::Bool | Codec::Enum(_) => 1,
        Codec::U16 => 2,
        Codec::U32 | Codec::I32 | Codec::Str | Codec::Idx(_) | Codec::Opt(_) => 4,
        Codec::F64 | Codec::Range(_) | Codec::Code | Codec::Bytes => 8,
    }
}

fn row_width(table: &Table) -> usize {
    table
        .fields
        .iter()
        .map(|f| codec_width(&parse_codec(&f.codec)))
        .sum()
}

fn read_at(codec: &Codec, offset: usize) -> String {
    let number = |ty: &str, width: usize, at: usize| {
        let bytes = (at..at + width)
            .map(|i| format!("bytes[{i}]"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{ty}::from_le_bytes([{bytes}])")
    };
    let u32_at = |at| number("u32", 4, at);
    match codec {
        Codec::U8 => format!("bytes[{offset}]"),
        Codec::U16 => number("u16", 2, offset),
        Codec::U32 => u32_at(offset),
        Codec::I32 => number("i32", 4, offset),
        Codec::F64 => number("f64", 8, offset),
        Codec::Bool => format!("bytes[{offset}] == 1"),
        Codec::Str => format!("StrId({})", u32_at(offset)),
        Codec::Enum(e) => format!("{e}::from_wire(bytes[{offset}]).unwrap_or({e}::ALL[0])"),
        Codec::Idx(t) => format!("{}Id({})", pascal(t), u32_at(offset)),
        Codec::Opt(t) => format!(
            "{{ let v = {}; (v != u32::MAX).then_some({}Id(v)) }}",
            u32_at(offset),
            pascal(t)
        ),
        Codec::Range(t) => format!(
            "{}Range {{ start: {}, len: {} }}",
            pascal(t),
            u32_at(offset),
            u32_at(offset + 4)
        ),
        Codec::Code | Codec::Bytes => format!(
            "{} {{ offset: {}, len: {} }}",
            rust_type(codec),
            u32_at(offset),
            u32_at(offset + 4)
        ),
    }
}
