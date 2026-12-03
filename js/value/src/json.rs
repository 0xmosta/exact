//! JSON as the seam carries it, without serde (LLP 1047 §6).
//!
//! The value, its accessors and its compact text are serde_json 1.0's
//! (`serde_json::Value` with its default `Map`): an object's keys are sorted
//! and a repeated key keeps its last value; a number is a non-negative
//! integer, a negative integer or a float, as its text was. Floats are
//! written as their shortest round-trip decimal, which JavaScript reads back
//! as the same value.

use crate::Shape;
use exact_num::Piece;
use exact_plan::Value;
use std::fmt;
use std::ops::{Index, IndexMut};

pub use crate::parse::{parse, Error};

/// An executor's envelope: its fields other than `value`, and `value`
/// decoded directly by the declared shape (a shape error is a value).
pub struct Reply {
    /// The envelope's fields other than the answer value.
    pub fields: Json,
    /// The shape-checked answer, or its shape error; `None` when the
    /// envelope has no `value`, which reads as `null` would ([`decode`] of
    /// [`Json::Null`]) — made only if asked for: most such envelopes are
    /// a continuation or a request, never read as an answer.
    pub value: Option<Result<Value, String>>,
}

/// An executor reply from its UTF-8 bytes.
pub fn reply(bytes: &[u8], shape: &Shape) -> Result<Reply, Error> {
    Reply::decode(bytes, shape)
}

enum RecordOrder {
    Sorted,
    Stack {
        order: [usize; 16],
        len: usize,
        has_dups: bool,
    },
    Heap {
        order: Vec<usize>,
        has_dups: bool,
    },
}

impl RecordOrder {
    fn of(fields: &[(String, Shape)]) -> Self {
        let n = fields.len();
        if fields.windows(2).all(|w| w[0].0 < w[1].0) {
            return Self::Sorted;
        }
        if n <= 16 {
            let mut order = [0usize; 16];
            let mut len = 0usize;
            let mut has_dups = false;
            for i in 0..n {
                let key = fields[i].0.as_str();
                let mut pos = len;
                let mut replaced = false;
                while pos > 0 {
                    match fields[order[pos - 1]].0.as_str().cmp(key) {
                        std::cmp::Ordering::Greater => pos -= 1,
                        std::cmp::Ordering::Equal => {
                            order[pos - 1] = i;
                            has_dups = true;
                            replaced = true;
                            break;
                        }
                        std::cmp::Ordering::Less => break,
                    }
                }
                if !replaced {
                    order.copy_within(pos..len, pos + 1);
                    order[pos] = i;
                    len += 1;
                }
            }
            Self::Stack {
                order,
                len,
                has_dups,
            }
        } else {
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by(|&a, &b| fields[a].0.cmp(&fields[b].0));
            let mut write = 0usize;
            let mut has_dups = false;
            for read in 0..order.len() {
                let idx = order[read];
                if write > 0 && fields[order[write - 1]].0 == fields[idx].0 {
                    order[write - 1] = idx;
                    has_dups = true;
                } else {
                    order[write] = idx;
                    write += 1;
                }
            }
            order.truncate(write);
            Self::Heap { order, has_dups }
        }
    }

    #[inline]
    fn indices(&self) -> Option<(&[usize], bool)> {
        match self {
            Self::Sorted => None,
            Self::Stack {
                order,
                len,
                has_dups,
            } => Some((&order[..*len], *has_dups)),
            Self::Heap { order, has_dups } => Some((order.as_slice(), *has_dups)),
        }
    }
}

fn encode_record(
    fields: &[(String, Shape)],
    values: &[Value],
    order: &RecordOrder,
) -> Result<Json, String> {
    if fields.len() != values.len() {
        return Err(format!(
            "a record with {} fields where the shape has {}",
            values.len(),
            fields.len()
        ));
    }
    match order.indices() {
        None => {
            let mut members = Vec::with_capacity(fields.len());
            for ((name, shape), value) in fields.iter().zip(values.iter()) {
                members.push((name.clone(), encode(value, shape)?));
            }
            Ok(Json::Object(Object(members)))
        }
        Some((indices, false)) => {
            let mut members = Vec::with_capacity(indices.len());
            for &idx in indices {
                match encode(&values[idx], &fields[idx].1) {
                    Ok(v) => members.push((fields[idx].0.clone(), v)),
                    Err(err) => {
                        for ((_, shape), value) in fields.iter().zip(values.iter()) {
                            validate_value(value, shape)?;
                        }
                        return Err(err);
                    }
                }
            }
            Ok(Json::Object(Object(members)))
        }
        Some((_, true)) => {
            let mut members = Vec::with_capacity(fields.len());
            for ((name, shape), value) in fields.iter().zip(values.iter()) {
                members.push((name.clone(), encode(value, shape)?));
            }
            Ok(Json::Object(Object::of(members)))
        }
    }
}

/// A runner value as the module sees it, by its declared shape (LLP 1027
/// D2): records are objects keyed by field name, lists arrays, `option`
/// `null` or the value, numbers finite.
pub fn encode(v: &Value, shape: &Shape) -> Result<Json, String> {
    Ok(match (shape, v) {
        (Shape::Number, Value::Number(n)) => {
            if !n.is_finite() {
                return Err("a non-finite number".into());
            }
            Json::Number(Number::Float(*n))
        }
        (Shape::Bool, Value::Bool(b)) => Json::Bool(*b),
        (Shape::String, s @ exact_plan::str_value!()) => Json::String(String::from(s.text())),
        (Shape::Unit, Value::Unit) => Json::Null,
        (Shape::Option(_), Value::Option(None)) => Json::Null,
        (Shape::Option(inner), Value::Option(Some(v))) => encode(v, inner)?,
        (Shape::List(inner), Value::List(items)) => {
            let mut out = Vec::with_capacity(items.len());
            if let Shape::Record(fields) = inner.as_ref() {
                let order = RecordOrder::of(fields);
                for item in items.iter() {
                    match item {
                        Value::Record(values) => out.push(encode_record(fields, values, &order)?),
                        _ => return Err("a value outside its declared shape".into()),
                    }
                }
            } else {
                for item in items.iter() {
                    out.push(encode(item, inner)?);
                }
            }
            Json::Array(out)
        }
        (Shape::Record(fields), Value::Record(values)) => {
            let order = RecordOrder::of(fields);
            encode_record(fields, values, &order)?
        }
        _ => return Err("a value outside its declared shape".into()),
    })
}

/// Encode `v` directly to compact JSON text matching `encode(v, shape)?.text()`,
/// without building an intermediate JSON tree.
pub fn encode_text(v: &Value, shape: &Shape) -> Result<String, String> {
    let mut out = String::new();
    write_value(v, shape, &mut out)?;
    Ok(out)
}

/// Append `v` as compact JSON text to `out`, matching `encode(v, shape)?.write(out)`
/// byte for byte without building an intermediate JSON tree. On error, `out` is
/// restored to its previous length.
pub fn write_value(v: &Value, shape: &Shape, out: &mut String) -> Result<(), String> {
    let start = out.len();
    let res = write_value_inner(v, shape, out);
    if res.is_err() {
        out.truncate(start);
    }
    res
}

fn validate_value(v: &Value, shape: &Shape) -> Result<(), String> {
    match (shape, v) {
        (Shape::Number, Value::Number(n)) => {
            if !n.is_finite() {
                return Err("a non-finite number".into());
            }
            Ok(())
        }
        (Shape::Bool, Value::Bool(_))
        | (Shape::String, exact_plan::str_value!())
        | (Shape::Unit, Value::Unit)
        | (Shape::Option(_), Value::Option(None)) => Ok(()),
        (Shape::Option(inner), Value::Option(Some(v))) => validate_value(v, inner),
        (Shape::List(inner), Value::List(items)) => {
            for item in items.iter() {
                validate_value(item, inner)?;
            }
            Ok(())
        }
        (Shape::Record(fields), Value::Record(values)) => {
            if fields.len() != values.len() {
                return Err(format!(
                    "a record with {} fields where the shape has {}",
                    values.len(),
                    fields.len()
                ));
            }
            for ((_, s), val) in fields.iter().zip(values.iter()) {
                validate_value(val, s)?;
            }
            Ok(())
        }
        _ => Err("a value outside its declared shape".into()),
    }
}

enum KeyEnds {
    Stack([usize; 16]),
    Heap(Vec<usize>),
}

/// Pre-formatted `,"key":` prefixes for every field of a record shape, packed
/// into one contiguous buffer so emitting a list of records takes one key
/// allocation instead of one per field.
struct QuotedKeys {
    buf: String,
    ends: KeyEnds,
}

impl QuotedKeys {
    fn build(fields: &[(String, Shape)], order: &RecordOrder) -> Self {
        let (count, est): (usize, usize) = match order.indices() {
            None => (fields.len(), fields.iter().map(|(k, _)| k.len() + 4).sum()),
            Some((indices, _)) => (
                indices.len(),
                indices.iter().map(|&idx| fields[idx].0.len() + 4).sum(),
            ),
        };
        let mut buf = String::with_capacity(est);
        let mut ends = if count <= 16 {
            KeyEnds::Stack([0; 16])
        } else {
            KeyEnds::Heap(vec![0; count])
        };
        let end_slice = match &mut ends {
            KeyEnds::Stack(a) => &mut a[..count],
            KeyEnds::Heap(v) => v.as_mut_slice(),
        };
        let mut push_key = |pos: usize, name: &str| {
            if pos > 0 {
                buf.push(',');
            }
            write_str(name, &mut buf);
            buf.push(':');
            end_slice[pos] = buf.len();
        };
        match order.indices() {
            None => {
                for (pos, (name, _)) in fields.iter().enumerate() {
                    push_key(pos, name);
                }
            }
            Some((indices, _)) => {
                for (pos, &idx) in indices.iter().enumerate() {
                    push_key(pos, &fields[idx].0);
                }
            }
        }
        Self { buf, ends }
    }

    #[inline]
    fn get(&self, pos: usize) -> &str {
        let ends = match &self.ends {
            KeyEnds::Stack(a) => a.as_slice(),
            KeyEnds::Heap(v) => v.as_slice(),
        };
        let start = if pos == 0 { 0 } else { ends[pos - 1] };
        &self.buf[start..ends[pos]]
    }
}

fn write_record_ordered(
    fields: &[(String, Shape)],
    values: &[Value],
    order: &RecordOrder,
    quoted_keys: Option<&QuotedKeys>,
    out: &mut String,
) -> Result<(), String> {
    let n = fields.len();
    if n != values.len() {
        return Err(format!(
            "a record with {} fields where the shape has {}",
            values.len(),
            n
        ));
    }
    out.push('{');
    match order.indices() {
        None => {
            for (i, ((name, field_shape), value)) in fields.iter().zip(values.iter()).enumerate() {
                if let Some(keys) = quoted_keys {
                    out.push_str(keys.get(i));
                } else {
                    if i > 0 {
                        out.push(',');
                    }
                    write_str(name, out);
                    out.push(':');
                }
                write_value_inner(value, field_shape, out)?;
            }
        }
        Some((indices, false)) => {
            for (pos, &idx) in indices.iter().enumerate() {
                if let Some(keys) = quoted_keys {
                    out.push_str(keys.get(pos));
                } else {
                    if pos > 0 {
                        out.push(',');
                    }
                    write_str(&fields[idx].0, out);
                    out.push(':');
                }
                if let Err(err) = write_value_inner(&values[idx], &fields[idx].1, out) {
                    for ((_, field_shape), value) in fields.iter().zip(values.iter()) {
                        validate_value(value, field_shape)?;
                    }
                    return Err(err);
                }
            }
        }
        Some((indices, true)) => {
            // Validate every field in declared order so overwritten duplicates
            // still report the same errors as `encode`.
            for ((_, field_shape), value) in fields.iter().zip(values.iter()) {
                validate_value(value, field_shape)?;
            }
            for (pos, &idx) in indices.iter().enumerate() {
                if let Some(keys) = quoted_keys {
                    out.push_str(keys.get(pos));
                } else {
                    if pos > 0 {
                        out.push(',');
                    }
                    write_str(&fields[idx].0, out);
                    out.push(':');
                }
                write_value_inner(&values[idx], &fields[idx].1, out)?;
            }
        }
    }
    out.push('}');
    Ok(())
}

fn write_value_inner(v: &Value, shape: &Shape, out: &mut String) -> Result<(), String> {
    match (shape, v) {
        (Shape::Number, Value::Number(n)) => {
            if !n.is_finite() {
                return Err("a non-finite number".into());
            }
            Number::Float(*n).write(out);
            Ok(())
        }
        (Shape::Bool, Value::Bool(true)) => {
            out.push_str("true");
            Ok(())
        }
        (Shape::Bool, Value::Bool(false)) => {
            out.push_str("false");
            Ok(())
        }
        (Shape::String, s @ exact_plan::str_value!()) => {
            write_str(s.text(), out);
            Ok(())
        }
        (Shape::Unit, Value::Unit) | (Shape::Option(_), Value::Option(None)) => {
            out.push_str("null");
            Ok(())
        }
        (Shape::Option(inner), Value::Option(Some(v))) => write_value_inner(v, inner, out),
        (Shape::List(inner), Value::List(items)) => {
            out.push('[');
            if let Shape::Record(fields) = inner.as_ref() {
                let order = RecordOrder::of(fields);
                // Pre-format `,"key":` once for lists with multiple records so
                // key quoting and sorting are amortized over the entire list.
                let quoted = (items.len() >= 4).then(|| QuotedKeys::build(fields, &order));
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let row_start = out.len();
                    match item {
                        Value::Record(values) => {
                            write_record_ordered(fields, values, &order, quoted.as_ref(), out)?
                        }
                        _ => return Err("a value outside its declared shape".into()),
                    }
                    if i == 0 && items.len() > 1 {
                        let first_len = out.len() - row_start;
                        let padded = first_len.saturating_add(first_len >> 3).saturating_add(2);
                        let est = (items.len() - 1)
                            .saturating_mul(padded)
                            .saturating_add(1)
                            .min(4 * 1024 * 1024);
                        out.reserve(est);
                    }
                }
            } else {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let elem_start = out.len();
                    write_value_inner(item, inner, out)?;
                    if i == 0 && items.len() > 1 {
                        let first_len = out.len() - elem_start;
                        let est = (items.len() - 1)
                            .saturating_mul(first_len.saturating_add(1))
                            .saturating_add(1)
                            .min(4 * 1024 * 1024);
                        out.reserve(est);
                    }
                }
            }
            out.push(']');
            Ok(())
        }
        (Shape::Record(fields), Value::Record(values)) => {
            let order = RecordOrder::of(fields);
            write_record_ordered(fields, values, &order, None, out)
        }
        _ => Err("a value outside its declared shape".into()),
    }
}

/// A module's JSON as the runner needs it, or why it is not that shape.
pub fn decode(j: &Json, shape: &Shape) -> Result<Value, String> {
    crate::from_lean(j, shape)
}

/// A JSON value.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Json {
    /// `null`.
    #[default]
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number.
    Number(Number),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Json>),
    /// An object.
    Object(Object),
}

/// A number, as serde_json keeps one: its text was an integer that fits a
/// `u64` or an `i64`, or it is a float.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    /// A non-negative integer.
    PosInt(u64),
    /// A negative integer.
    NegInt(i64),
    /// Anything else: a fraction, an exponent, or an integer past 64 bits.
    Float(f64),
}

/// An object: members sorted by key, each key once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Object(Vec<(String, Json)>);

static NULL: Json = Json::Null;

impl Object {
    /// No members.
    pub const fn new() -> Self {
        Object(Vec::new())
    }

    fn find(&self, key: &str) -> Result<usize, usize> {
        self.0.binary_search_by(|(k, _)| k.as_str().cmp(key))
    }

    /// The value at `key`.
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.find(key).ok().map(|i| &self.0[i].1)
    }

    /// Set `key` to `value`; the value it replaced, if any.
    pub fn insert(&mut self, key: String, value: Json) -> Option<Json> {
        match self.find(&key) {
            Ok(i) => Some(std::mem::replace(&mut self.0[i].1, value)),
            Err(i) => {
                self.0.insert(i, (key, value));
                None
            }
        }
    }

    /// An object of `members` in any order; of equal keys, the last value
    /// stays. One sort, where an insert per member would move every later
    /// member and make keys arriving in descending order quadratic.
    pub(crate) fn of(mut members: Vec<(String, Json)>) -> Self {
        // Stable, so equal keys keep their arrival order and the last of a
        // run is the value that stays.
        members.sort_by(|(a, _), (b, _)| a.cmp(b));
        members.dedup_by(|later, kept| {
            let equal = later.0 == kept.0;
            if equal {
                std::mem::swap(&mut later.1, &mut kept.1);
            }
            equal
        });
        Object(members)
    }

    /// Remove `key`; its value, if it had one.
    pub fn remove(&mut self, key: &str) -> Option<Json> {
        self.find(key).ok().map(|i| self.0.remove(i).1)
    }

    /// How many members.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Members in key order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Json)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    /// Keys in order.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|(k, _)| k)
    }
}

impl FromIterator<(String, Json)> for Object {
    /// Of equal keys, the last value stays.
    fn from_iter<I: IntoIterator<Item = (String, Json)>>(iter: I) -> Self {
        Object::of(iter.into_iter().collect())
    }
}

/// An object from `(key, value)` pairs, in any order.
pub fn object<const N: usize>(mut members: [(&str, Json); N]) -> Json {
    object_of(&mut members)
}

/// [`object`]'s one body: its callers pass arrays of many lengths, and a
/// body per length would be a copy each.
fn object_of(members: &mut [(&str, Json)]) -> Json {
    Json::Object(Object::of(
        members
            .iter_mut()
            .map(|(key, value)| ((*key).to_owned(), std::mem::take(value)))
            .collect(),
    ))
}

impl Json {
    /// The value at `key` of an object.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(object) => object.get(key),
            _ => None,
        }
    }

    /// A non-negative integer that fits a `u64`.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Number(Number::PosInt(n)) => Some(*n),
            _ => None,
        }
    }

    /// An integer that fits an `i64`.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Number(Number::PosInt(n)) => i64::try_from(*n).ok(),
            Json::Number(Number::NegInt(n)) => Some(*n),
            _ => None,
        }
    }

    /// Any number, as an `f64`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Number(Number::PosInt(n)) => Some(*n as f64),
            Json::Number(Number::NegInt(n)) => Some(*n as f64),
            Json::Number(Number::Float(n)) => Some(*n),
            _ => None,
        }
    }

    /// A string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    /// A bool.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// An array.
    pub fn as_array(&self) -> Option<&Vec<Json>> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    /// An object.
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Json::Object(object) => Some(object),
            _ => None,
        }
    }

    /// Whether this is `null`.
    pub fn is_null(&self) -> bool {
        matches!(self, Json::Null)
    }

    /// The compact text, as `JSON.stringify` would read it.
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// Append the compact text to `out`.
    pub fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(true) => out.push_str("true"),
            Json::Bool(false) => out.push_str("false"),
            Json::Number(n) => n.write(out),
            Json::String(s) => write_str(s, out),
            Json::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Json::Object(object) => {
                out.push('{');
                for (i, (key, value)) in object.0.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_str(key, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

const DIGITS200: &[u8; 200] = b"\
0001020304050607080910111213141516171819\
2021222324252627282930313233343536373839\
4041424344454647484950515253545556575859\
6061626364656667686970717273747576777879\
8081828384858687888990919293949596979899";

#[inline]
fn write_u64_fast(mut n: u64, dot_zero: bool, out: &mut String) {
    let mut buf = [0u8; 24];
    let mut i = buf.len();
    if dot_zero {
        i -= 2;
        buf[i] = b'.';
        buf[i + 1] = b'0';
    }
    while n >= 100 {
        let rem = ((n % 100) as usize) * 2;
        n /= 100;
        i -= 2;
        buf[i] = DIGITS200[rem];
        buf[i + 1] = DIGITS200[rem + 1];
    }
    if n >= 10 {
        let rem = (n as usize) * 2;
        i -= 2;
        buf[i] = DIGITS200[rem];
        buf[i + 1] = DIGITS200[rem + 1];
    } else {
        i -= 1;
        buf[i] = b'0' + (n as u8);
    }
    // SAFETY: `buf[i..]` contains only ASCII digits and optional ASCII `".0"`.
    out.push_str(unsafe { std::str::from_utf8_unchecked(&buf[i..]) });
}

impl Number {
    fn write(&self, out: &mut String) {
        match *self {
            Number::PosInt(n) => write_u64_fast(n, false, out),
            Number::NegInt(n) => {
                if n < 0 {
                    out.push('-');
                }
                write_u64_fast(n.unsigned_abs(), false, out);
            }
            // serde_json writes a non-finite float as `null`, as
            // JSON.stringify does; none is ever made here.
            Number::Float(n) if !n.is_finite() => out.push_str("null"),
            Number::Float(n) => {
                if n == 0.0 {
                    out.push_str(if n.is_sign_negative() { "-0.0" } else { "0.0" });
                    return;
                }
                if n.fract() == 0.0
                    && (-9_007_199_254_740_991.0..=9_007_199_254_740_991.0).contains(&n)
                {
                    let i = n as i64;
                    if i < 0 {
                        out.push('-');
                    }
                    write_u64_fast(i.unsigned_abs(), true, out);
                    return;
                }
                let start = out.len();
                exact_num::Shortest(n).push_to(out);
                // A float stays a float read back, as serde_json writes one.
                if !out[start..].contains(['.', 'e']) {
                    out.push_str(".0");
                }
            }
        }
    }
}

/// A string in quotes, escaped as serde_json and JSON.stringify escape it:
/// `"` and `\`, the five short control escapes, `\u00xx` for the rest below
/// 0x20, and everything else as itself.
pub fn write_str(s: &str, out: &mut String) {
    let bytes = s.as_bytes();
    let len = bytes.len();
    out.reserve(len + 2);
    let mut i = crate::parse::scan_string_plain(bytes, 0);
    if i == len {
        out.push('"');
        out.push_str(s);
        out.push('"');
        return;
    }
    out.push('"');
    let mut start = 0;
    while i < len {
        out.push_str(&s[start..i]);
        let b = bytes[i];
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            _ => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.push_str("\\u00");
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0xf) as usize] as char);
            }
        }
        start = i + 1;
        i = crate::parse::scan_string_plain(bytes, start);
    }
    out.push_str(&s[start..]);
    out.push('"');
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

impl Index<&str> for Json {
    type Output = Json;
    /// A member of an object; `null` for a missing key or a non-object.
    fn index(&self, key: &str) -> &Json {
        self.get(key).unwrap_or(&NULL)
    }
}

impl Index<usize> for Json {
    type Output = Json;
    /// An element of an array; `null` past its end or for a non-array.
    fn index(&self, i: usize) -> &Json {
        match self {
            Json::Array(items) => items.get(i).unwrap_or(&NULL),
            _ => &NULL,
        }
    }
}

impl IndexMut<&str> for Json {
    /// A member of an object, inserted as `null` when missing; `null`
    /// becomes an empty object first. Anything else has no members.
    fn index_mut(&mut self, key: &str) -> &mut Json {
        if self.is_null() {
            *self = Json::Object(Object::new());
        }
        let Json::Object(object) = self else {
            panic!("cannot set a member of a JSON value that is not an object");
        };
        let i = match object.find(key) {
            Ok(i) => i,
            Err(i) => {
                object.0.insert(i, (key.to_owned(), Json::Null));
                i
            }
        };
        &mut object.0[i].1
    }
}

impl PartialEq<bool> for Json {
    fn eq(&self, other: &bool) -> bool {
        self.as_bool() == Some(*other)
    }
}

impl PartialEq<i32> for Json {
    fn eq(&self, other: &i32) -> bool {
        self.as_i64() == Some(i64::from(*other))
    }
}

impl PartialEq<u64> for Json {
    fn eq(&self, other: &u64) -> bool {
        self.as_u64() == Some(*other)
    }
}

impl PartialEq<str> for Json {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == Some(other)
    }
}

impl PartialEq<&str> for Json {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == Some(*other)
    }
}

impl PartialEq<String> for Json {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == Some(other.as_str())
    }
}

impl From<bool> for Json {
    fn from(b: bool) -> Self {
        Json::Bool(b)
    }
}

impl From<&str> for Json {
    fn from(s: &str) -> Self {
        Json::String(s.to_owned())
    }
}

impl From<String> for Json {
    fn from(s: String) -> Self {
        Json::String(s)
    }
}

impl From<u64> for Json {
    fn from(n: u64) -> Self {
        Json::Number(Number::PosInt(n))
    }
}

impl From<u32> for Json {
    fn from(n: u32) -> Self {
        Json::Number(Number::PosInt(u64::from(n)))
    }
}

impl From<u16> for Json {
    fn from(n: u16) -> Self {
        Json::Number(Number::PosInt(u64::from(n)))
    }
}

impl From<i64> for Json {
    fn from(n: i64) -> Self {
        Json::Number(match u64::try_from(n) {
            Ok(n) => Number::PosInt(n),
            Err(_) => Number::NegInt(n),
        })
    }
}

impl From<f64> for Json {
    /// A float, as serde_json's `Number::from_f64` makes one.
    fn from(n: f64) -> Self {
        Json::Number(Number::Float(n))
    }
}

impl From<Vec<Json>> for Json {
    fn from(items: Vec<Json>) -> Self {
        Json::Array(items)
    }
}

impl From<Object> for Json {
    fn from(object: Object) -> Self {
        Json::Object(object)
    }
}

/// The serde_json form, for native callers that hold one.
impl From<Json> for serde_json::Value {
    fn from(json: Json) -> Self {
        match json {
            Json::Null => serde_json::Value::Null,
            Json::Bool(b) => serde_json::Value::Bool(b),
            Json::Number(Number::PosInt(n)) => serde_json::Value::Number(n.into()),
            Json::Number(Number::NegInt(n)) => serde_json::Value::Number(n.into()),
            Json::Number(Number::Float(n)) => serde_json::Number::from_f64(n)
                .map_or(serde_json::Value::Null, serde_json::Value::Number),
            Json::String(s) => serde_json::Value::String(s),
            Json::Array(items) => {
                serde_json::Value::Array(items.into_iter().map(serde_json::Value::from).collect())
            }
            Json::Object(object) => serde_json::Value::Object(
                object
                    .0
                    .into_iter()
                    .map(|(k, v)| (k, serde_json::Value::from(v)))
                    .collect(),
            ),
        }
    }
}

/// From serde_json's form, for native callers that hold one.
impl From<&serde_json::Value> for Json {
    fn from(json: &serde_json::Value) -> Self {
        match json {
            serde_json::Value::Null => Json::Null,
            serde_json::Value::Bool(b) => Json::Bool(*b),
            serde_json::Value::Number(n) => Json::Number(if let Some(n) = n.as_u64() {
                Number::PosInt(n)
            } else if let Some(n) = n.as_i64() {
                Number::NegInt(n)
            } else {
                Number::Float(n.as_f64().unwrap_or(f64::NAN))
            }),
            serde_json::Value::String(s) => Json::String(s.clone()),
            serde_json::Value::Array(items) => Json::Array(items.iter().map(Json::from).collect()),
            serde_json::Value::Object(map) => Json::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), Json::from(v)))
                    .collect(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_number_write_matches_exact_num_for_integers_and_edges() {
        for n in [
            0.0,
            -0.0,
            1.0,
            -1.0,
            9.0,
            10.0,
            99.0,
            100.0,
            -99.0,
            -100.0,
            1234567890.0,
            -1234567890.0,
            9_007_199_254_740_991.0,
            -9_007_199_254_740_991.0,
            9_007_199_254_740_992.0,
            -9_007_199_254_740_992.0,
            1e20,
            -1e20,
            0.5,
            -122.4194,
        ] {
            let mut actual = String::new();
            Number::Float(n).write(&mut actual);
            let mut expected = String::new();
            exact_num::Shortest(n).push_to(&mut expected);
            if !expected.contains(['.', 'e']) {
                expected.push_str(".0");
            }
            assert_eq!(actual, expected, "n={n:?}");
        }
    }
}
