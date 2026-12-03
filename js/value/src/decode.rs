//! Decode the answer directly into runner values. Shape errors are values here,
//! not parse errors: parsing must finish before reporting them, and a later
//! duplicate object key can replace an earlier wrong-shaped value.
use crate::json::{self, Json, Object};
use crate::parse::{Error, Items, Members, Parser, Tree, Visit};
use crate::{describe, from_lean, project_lean, Shape};
use exact_plan::{Items as PlanItems, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::mem::MaybeUninit;
use std::rc::Rc;

const STACK_FIELDS: usize = 16;

struct StackSlots {
    data: [MaybeUninit<Value>; STACK_FIELDS],
    present: u16,
}

impl StackSlots {
    #[inline(always)]
    fn new() -> Self {
        Self {
            data: [const { MaybeUninit::uninit() }; STACK_FIELDS],
            present: 0,
        }
    }

    #[inline(always)]
    fn set(&mut self, i: usize, value: Value) {
        let bit = 1u16 << i;
        if self.present & bit != 0 {
            self.present &= !bit;
            // SAFETY: `bit` was set, so `data[i]` holds an initialized `Value`;
            // clearing `bit` first prevents a double drop if dropping ever panics.
            unsafe { self.data[i].assume_init_drop() };
        }
        self.data[i].write(value);
        self.present |= bit;
    }

    #[inline(always)]
    fn clear(&mut self, i: usize) {
        let bit = 1u16 << i;
        if self.present & bit != 0 {
            self.present &= !bit;
            // SAFETY: `bit` was set, so `data[i]` holds an initialized `Value`.
            unsafe { self.data[i].assume_init_drop() };
        }
    }

    #[inline(always)]
    fn has(&self, i: usize) -> bool {
        (self.present & (1u16 << i)) != 0
    }

    #[inline(always)]
    fn take(&mut self, i: usize) -> Value {
        let bit = 1u16 << i;
        debug_assert!(self.present & bit != 0);
        self.present &= !bit;
        // SAFETY: caller checked `bit` is set; clearing `bit` prevents double drop.
        unsafe { self.data[i].assume_init_read() }
    }
}

impl Drop for StackSlots {
    #[inline]
    fn drop(&mut self) {
        let mut mask = self.present;
        if mask == 0 {
            return;
        }
        self.present = 0;
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            // SAFETY: every set bit corresponds to an initialized, untaken slot.
            unsafe { self.data[i].assume_init_drop() };
        }
    }
}

type Answer = Result<Value, String>;

/// Decode JSON text without constructing an intermediate JSON value tree.
/// JSON syntax and recursion limits are serde_json's (`crate::parse`).
pub fn from_json_text(text: &str, shape: &Shape) -> Result<Value, String> {
    let mut parser = Parser::from_str(text);
    let value = Node(Some(shape), unique_records(shape, text.len()), None, false)
        .decode(&mut parser)
        .map_err(|e| e.to_string())?;
    parser.end().map_err(|e| e.to_string())?;
    value
}

/// Project JSON text directly into `shape` without building an intermediate
/// DOM: unknown object fields are validated and discarded, and absent
/// `option<T>` fields decode as `none` (LLP 1162.001 D2). Syntax errors stay
/// outside the shape `Result`.
pub fn project_json_text(text: &str, shape: &Shape) -> Result<Result<Value, String>, Error> {
    let mut parser = Parser::from_str(text);
    let value =
        Node(Some(shape), unique_records(shape, text.len()), None, true).decode(&mut parser)?;
    parser.end()?;
    Ok(value)
}

/// An executor's envelope, with its `value` decoded separately. Metadata keeps
/// its JSON representation; shape errors do not hide errors or effects
/// carried by the envelope. The metadata object omits `value`.
pub struct Reply {
    /// The envelope's fields other than the answer value.
    pub fields: serde_json::Value,
    /// The shape-checked answer, or its shape error (used only for tag 0).
    pub value: Answer,
}

/// Decode a native executor reply; syntax errors are serde_json's.
pub fn reply_from_json_text(text: &str, shape: &Shape) -> Result<Reply, Error> {
    let json::Reply { fields, value } = json::Reply::decode_str(text, shape)?;
    Ok(Reply {
        fields: fields.into(),
        value: value.unwrap_or_else(|| from_lean(&Json::Null, shape)),
    })
}

/// Decode an executor reply from UTF-8 bytes.
pub fn reply_from_json_slice(bytes: &[u8], shape: &Shape) -> Result<Reply, Error> {
    let json::Reply { fields, value } = json::reply(bytes, shape)?;
    Ok(Reply {
        fields: fields.into(),
        value: value.unwrap_or_else(|| from_lean(&Json::Null, shape)),
    })
}

/// [`reply_from_json_text`], reusing the values of list elements whose
/// bytes are the ones `rows` kept from this source's last reply: those are
/// the records a module answers again unchanged (a transcript's window
/// holds its last page's rows). The same bytes under the same shape decode
/// to the same value, so the answer is exactly a full decode's.
pub fn reply_reusing(text: &str, shape: &Shape, rows: &RefCell<Rows>) -> Result<Reply, Error> {
    let bytes = text.as_bytes();
    let mut parser = Parser::from_str(text);
    let decoded = parser
        .value(Envelope(
            shape,
            unique_records(shape, bytes.len()),
            Some(rows),
        ))
        .and_then(|reply| parser.end().map(|()| reply));
    // Only an envelope with a value replaces what was kept: an answer's other envelopes
    // (a call begun, a fetch asked for) pass between its replies and keep nothing.
    match &decoded {
        Ok(json::Reply { value: None, .. }) => rows.borrow_mut().next.clear(),
        _ => rows.borrow_mut().settle(decoded.is_ok()),
    }
    let json::Reply { fields, value } = decoded?;
    Ok(Reply {
        fields: fields.into(),
        value: value.unwrap_or_else(|| from_lean(&Json::Null, shape)),
    })
}

/// A source's list elements of a record shape from its last reply: each
/// one's bytes and decoded value, by a hash of its first bytes and its shape.
/// What one reply's value decodes replaces what the last one kept, so it
/// never holds more than the elements decoded from one reply (and while a
/// reply decodes, the last one's too). An element under 64 bytes isn't kept.
#[derive(Default)]
pub struct Rows {
    held: Kept,
    next: Kept,
}

#[derive(Default)]
struct RowHasher(u64);

impl Hasher for RowHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h = (h ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        self.0 = h;
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.0 = (self.0 ^ (i as u64)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0 ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Elements by their shape's address and their first bytes' hash: each one's bytes and value.
type Kept = HashMap<(usize, u64), Vec<(Box<[u8]>, Value)>, BuildHasherDefault<RowHasher>>;

/// Elements kept under one key at most: elements alike in their first bytes
/// are looked through in turn, so a shape whose elements all begin alike
/// keeps a few rather than paying a long search per element.
const BUCKET: usize = 8;

impl Rows {
    /// The elements kept, for tests and memory reports.
    pub fn len(&self) -> usize {
        self.held.values().map(Vec::len).sum()
    }

    /// No element kept.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    fn key(shape: &Shape, bytes: &[u8]) -> (usize, u64) {
        // 8-byte word hash over the first 64 bytes: a record's leading field (an id) tells most apart.
        let prefix = &bytes[..bytes.len().min(64)];
        let (chunks, tail) = prefix.as_chunks::<8>();
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for &chunk in chunks {
            hash = (hash ^ u64::from_le_bytes(chunk)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        for &b in tail {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        #[cfg(test)]
        if COLLIDE.with(|c| c.get()) {
            hash = 0; // every element under one key: only the byte compare tells them apart
        }
        (shape as *const Shape as usize, hash)
    }

    /// The value of a kept element the input `rest` begins with, and its
    /// length. A kept element is a whole JSON value, so input that begins with
    /// its bytes holds exactly that value there.
    fn get(&mut self, shape: &Shape, rest: &[u8]) -> Option<(Value, usize)> {
        let key = Self::key(shape, rest);
        let bucket = self.held.get_mut(&key)?;
        let i = bucket.iter().position(|(kept, _)| rest.starts_with(kept))?;
        // Moved to this reply's, not copied: an element answered twice in one reply decodes again.
        let (kept, value) = bucket.swap_remove(i);
        let len = kept.len();
        self.put(key, kept, value.clone());
        Some((value, len))
    }

    fn keep(&mut self, shape: &Shape, bytes: &[u8], value: &Value) {
        // A lookup hashes the input's next 64 bytes, so an element shorter than that is never found:
        // it isn't kept (decoding one costs about what looking it up would).
        if bytes.len() >= 64 {
            self.put(Self::key(shape, bytes), bytes.into(), value.clone());
        }
    }

    fn put(&mut self, key: (usize, u64), bytes: Box<[u8]>, value: Value) {
        let bucket = self.next.entry(key).or_default();
        if bucket.len() < BUCKET {
            bucket.push((bytes, value));
        }
    }

    /// The reply decoded: what it kept replaces the last reply's (a failed
    /// decode keeps nothing of its own and drops the last reply's too).
    fn settle(&mut self, ok: bool) {
        self.held = std::mem::take(&mut self.next);
        if !ok {
            self.held.clear();
        }
    }
}

#[cfg(test)]
thread_local!(static COLLIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

impl json::Reply {
    pub(crate) fn decode(bytes: &[u8], shape: &Shape) -> Result<json::Reply, Error> {
        let mut parser = Parser::new(bytes);
        let reply = parser.value(Envelope(shape, unique_records(shape, bytes.len()), None))?;
        parser.end()?;
        Ok(reply)
    }

    pub(crate) fn decode_str(text: &str, shape: &Shape) -> Result<json::Reply, Error> {
        let mut parser = Parser::from_str(text);
        let reply = parser.value(Envelope(shape, unique_records(shape, text.len()), None))?;
        parser.end()?;
        Ok(reply)
    }
}

// A shape is shared by every row in an answer. This optional preflight uses
// at most one node/name comparison per input byte, capped at 4,096. Tiny answers
// must not scan huge unused shapes. Exhaustion retains the tree decoder.
fn unique_records(shape: &Shape, bytes: usize) -> bool {
    fn visit(shape: &Shape, depth: usize, work: &mut usize) -> bool {
        if depth > crate::MAX_DEPTH || *work == 0 {
            return false;
        }
        *work -= 1;
        match shape {
            Shape::Record(fields) => fields.iter().enumerate().all(|(i, (name, inner))| {
                let Some(remaining) = work.checked_sub(i) else {
                    return false;
                };
                *work = remaining;
                !fields[..i].iter().any(|(other, _)| name == other) && visit(inner, depth + 1, work)
            }),
            Shape::Option(inner) | Shape::List(inner) => visit(inner, depth + 1, work),
            _ => true,
        }
    }
    visit(shape, 0, &mut bytes.min(4096))
}

// None validates and discards a subtree, including numeric overflow and depth.
// The third field is the source's kept rows, when its reply reuses them; the
// fourth projects (ignoring undeclared keys and defaulting absent options).
#[derive(Clone, Copy)]
struct Node<'a>(Option<&'a Shape>, bool, Option<&'a RefCell<Rows>>, bool);

impl Node<'_> {
    /// Hand-built shapes may repeat a field name: those decode through the
    /// value tree, as they always have; plan record fields are distinct.
    fn needs_tree(&self) -> bool {
        match self.inner() {
            Some(Shape::Record(fields)) => {
                !self.1
                    && fields
                        .iter()
                        .enumerate()
                        .any(|(i, (name, _))| fields[..i].iter().any(|(other, _)| name == other))
            }
            _ => false,
        }
    }

    fn decode_lean(&self, tree: &Json) -> Answer {
        let shape = self.0.unwrap_or(&Shape::Unit);
        if self.3 {
            project_lean(tree, shape)
        } else {
            from_lean(tree, shape)
        }
    }

    fn decode(self, parser: &mut Parser<'_>) -> Result<Answer, Error> {
        if self.needs_tree() {
            let tree = parser.value(Tree)?;
            return Ok(self.decode_lean(&tree));
        }
        parser.value(self)
    }

    fn nonnull(self, f: impl FnOnce(Node<'_>) -> Answer) -> Answer {
        let mut shape = self.0;
        let mut options = 0;
        while let Some(Shape::Option(inner)) = shape {
            shape = Some(inner);
            options += 1;
        }
        let mut value = f(Node(shape, self.1, self.2, self.3))?;
        for _ in 0..options {
            value = Value::Option(Some(Rc::new(value)));
        }
        Ok(value)
    }

    fn mismatch(&self, actual: &str) -> Answer {
        match self.0 {
            Some(shape) => Err(format!("expected {}, got {actual}", describe(shape))),
            None => Ok(Value::Unit),
        }
    }

    fn inner(&self) -> Option<&Shape> {
        let mut shape = self.0;
        while let Some(Shape::Option(inner)) = shape {
            shape = Some(inner);
        }
        shape
    }
}

impl Visit for Node<'_> {
    type Out = Answer;

    fn null(self) -> Answer {
        match self.0 {
            Some(Shape::Unit) | None => Ok(Value::Unit),
            Some(Shape::Option(_)) => Ok(Value::Option(None)),
            _ => self.mismatch("null"),
        }
    }
    fn bool(self, value: bool) -> Answer {
        self.nonnull(|node| match node.0 {
            Some(Shape::Bool) => Ok(Value::Bool(value)),
            _ => node.mismatch("a bool"),
        })
    }
    fn number(self, value: json::Number) -> Answer {
        let n = match value {
            json::Number::PosInt(n) => n as f64,
            json::Number::NegInt(n) => n as f64,
            json::Number::Float(n) => n,
        };
        self.nonnull(|node| match node.0 {
            Some(Shape::Number) => Ok(Value::Number(n)),
            _ => node.mismatch("a number"),
        })
    }
    fn string(self, value: &str) -> Answer {
        self.nonnull(|node| match node.0 {
            Some(Shape::String) => Ok(Value::str(value)),
            _ => node.mismatch("a string"),
        })
    }
    fn array(self, items: &mut Items<'_, '_>) -> Result<Answer, Error> {
        // Keep syntax errors outside the shape-result layer.
        let inner = match self.inner() {
            Some(Shape::List(inner)) => Some(&**inner),
            _ => None,
        };
        let mut values = Vec::new();
        let mut error = None;
        // An element of a record shape is looked up by its bytes; one decoded
        // is kept for the next reply, and decoded without the rows, so what it
        // holds isn't kept twice.
        let node = Node(inner, self.1, None, self.3);
        let rows = match (self.2, inner) {
            (Some(rows), Some(shape @ Shape::Record(_))) if !node.needs_tree() => {
                Some((rows, shape))
            }
            _ => None,
        };
        loop {
            let item = if let Some((rows, shape)) = rows {
                let Some(start) = items.next_start()? else {
                    break;
                };
                let hit = rows.borrow_mut().get(shape, items.rest(start));
                match hit {
                    Some((value, len)) => {
                        items.skip_to(start + len);
                        Ok(value)
                    }
                    None => {
                        let item = items.visit_at(start, node)?;
                        if let Ok(value) = &item {
                            let end = items.at();
                            rows.borrow_mut()
                                .keep(shape, &items.rest(start)[..end - start], value);
                        }
                        item
                    }
                }
            } else if node.needs_tree() {
                match items.next(Tree)? {
                    Some(tree) => node.decode_lean(&tree),
                    None => break,
                }
            } else {
                match items.next(node)? {
                    Some(item) => item,
                    None => break,
                }
            };
            if inner.is_some() && error.is_none() {
                match item {
                    Ok(value) => values.push(value),
                    Err(e) => {
                        values.clear();
                        error = Some(e);
                    }
                }
            }
        }
        Ok(self.nonnull(|node| match node.0 {
            Some(Shape::List(_)) => error.map_or_else(|| Ok(Value::list(values)), Err),
            _ => node.mismatch("an array"),
        }))
    }
    fn object(self, members: &mut Members<'_, '_>) -> Result<Answer, Error> {
        let fields = match self.inner() {
            Some(Shape::Record(fields)) => &fields[..],
            _ => &[],
        };
        if fields.len() <= STACK_FIELDS {
            let n = fields.len();
            let mut slots = StackSlots::new();
            let mut errors: Option<Vec<Option<String>>> = None;
            let mut extra: Option<String> = None;
            let mut cursor = 0usize;
            while let Some(key) = members.key()? {
                let found = if cursor < n && fields[cursor].0 == key {
                    let i = cursor;
                    cursor += 1;
                    Some(i)
                } else {
                    fields
                        .iter()
                        .position(|(name, _)| name == key)
                        .inspect(|&i| {
                            cursor = i + 1;
                        })
                };
                match found {
                    Some(i) => {
                        let node = Node(Some(&fields[i].1), self.1, self.2, self.3);
                        match node_value(members, node)? {
                            Ok(value) => {
                                slots.set(i, value);
                                if let Some(errs) = &mut errors {
                                    errs[i] = None;
                                }
                            }
                            Err(err) => {
                                slots.clear(i);
                                let errs = errors.get_or_insert_with(|| vec![None; n]);
                                errs[i] = Some(err);
                            }
                        }
                    }
                    None => {
                        if !self.3 && extra.as_ref().is_none_or(|old| key < old.as_str()) {
                            extra = Some(key.to_owned());
                        }
                        let _ = node_value(members, Node(None, self.1, None, self.3))?;
                    }
                }
            }
            return Ok(self.nonnull(|node| {
                if !matches!(node.0, Some(Shape::Record(_))) {
                    return node.mismatch("an object");
                }
                let full_mask = if n == STACK_FIELDS {
                    u16::MAX
                } else {
                    (1u16 << n) - 1
                };
                if errors.is_none() && slots.present == full_mask && extra.is_none() {
                    return Ok(Value::Record(PlanItems::from_exact_iter(
                        (0..n).map(|i| slots.take(i)),
                    )));
                }
                for i in 0..n {
                    if let Some(err) = errors.as_mut().and_then(|e| e[i].take()) {
                        return Err(format!("field `{}`: {err}", fields[i].0));
                    }
                    if !slots.has(i) {
                        if node.3 && matches!(fields[i].1, Shape::Option(_)) {
                            slots.set(i, Value::Option(None));
                        } else {
                            return Err(format!("field `{}` is missing", fields[i].0));
                        }
                    }
                }
                if let Some(name) = extra {
                    return Err(format!("field `{name}` is not in the shape"));
                }
                Ok(Value::Record(PlanItems::from_exact_iter(
                    (0..n).map(|i| slots.take(i)),
                )))
            }));
        }
        let mut slots: Vec<Option<Value>> = vec![None; fields.len()];
        let mut errors: Option<Vec<Option<String>>> = None;
        let mut extra: Option<String> = None;
        let mut cursor = 0usize;
        while let Some(key) = members.key()? {
            let found = if cursor < fields.len() && fields[cursor].0 == key {
                let i = cursor;
                cursor += 1;
                Some(i)
            } else {
                fields
                    .iter()
                    .position(|(name, _)| name == key)
                    .inspect(|&i| {
                        cursor = i + 1;
                    })
            };
            match found {
                Some(i) => {
                    let node = Node(Some(&fields[i].1), self.1, self.2, self.3);
                    match node_value(members, node)? {
                        Ok(value) => {
                            slots[i] = Some(value);
                            if let Some(errs) = &mut errors {
                                errs[i] = None;
                            }
                        }
                        Err(err) => {
                            slots[i] = None;
                            let errs = errors.get_or_insert_with(|| vec![None; fields.len()]);
                            errs[i] = Some(err);
                        }
                    }
                }
                None => {
                    if !self.3 && extra.as_ref().is_none_or(|old| key < old.as_str()) {
                        extra = Some(key.to_owned());
                    }
                    let _ = node_value(members, Node(None, self.1, None, self.3))?;
                }
            }
        }
        Ok(self.nonnull(|node| {
            if !matches!(node.0, Some(Shape::Record(_))) {
                return node.mismatch("an object");
            }
            for i in 0..fields.len() {
                if let Some(err) = errors.as_mut().and_then(|e| e[i].take()) {
                    return Err(format!("field `{}`: {err}", fields[i].0));
                }
                if slots[i].is_none() {
                    if node.3 && matches!(fields[i].1, Shape::Option(_)) {
                        slots[i] = Some(Value::Option(None));
                    } else {
                        return Err(format!("field `{}` is missing", fields[i].0));
                    }
                }
            }
            if let Some(name) = extra {
                return Err(format!("field `{name}` is not in the shape"));
            }
            Ok(Value::Record(PlanItems::from_exact_iter(
                slots.iter_mut().map(|slot| slot.take().unwrap()),
            )))
        }))
    }
}

/// A member's value through `Node::decode`'s rules (the tree fallback for
/// repeated field names applies to members as it does at the top).
fn node_value(members: &mut Members<'_, '_>, node: Node<'_>) -> Result<Answer, Error> {
    if node.needs_tree() {
        let tree = members.value(Tree)?;
        return Ok(node.decode_lean(&tree));
    }
    members.value(node)
}

struct Envelope<'a>(&'a Shape, bool, Option<&'a RefCell<Rows>>);

impl Envelope<'_> {
    fn other(self, fields: Json) -> json::Reply {
        json::Reply {
            fields,
            value: None,
        }
    }
}

impl Visit for Envelope<'_> {
    type Out = json::Reply;
    fn null(self) -> json::Reply {
        self.other(Json::Null)
    }
    fn bool(self, value: bool) -> json::Reply {
        self.other(Json::Bool(value))
    }
    fn number(self, value: json::Number) -> json::Reply {
        self.other(Json::Number(value))
    }
    fn string(self, value: &str) -> json::Reply {
        self.other(Json::String(value.to_owned()))
    }
    fn array(self, items: &mut Items<'_, '_>) -> Result<json::Reply, Error> {
        let mut values = Vec::new();
        while let Some(value) = items.next(Tree)? {
            values.push(value);
        }
        Ok(self.other(Json::Array(values)))
    }
    fn object(self, members: &mut Members<'_, '_>) -> Result<json::Reply, Error> {
        let mut fields = Vec::new();
        let mut value = None;
        while let Some(key) = members.key()? {
            if key == "value" {
                value = Some(node_value(
                    members,
                    Node(Some(self.0), self.1, self.2, false),
                )?);
            } else {
                let key = key.to_owned();
                fields.push((key, members.value(Tree)?));
            }
        }
        Ok(json::Reply {
            fields: Json::Object(Object::of(fields)),
            value,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_collision_is_caught_by_comparing_the_bytes() {
        let row = Shape::Record(vec![
            ("id".into(), Shape::String),
            ("n".into(), Shape::Number),
        ]);
        let shape = Shape::List(Box::new(row));
        let rows = RefCell::new(Rows::default());
        let text = |n: u32| {
            format!(
                r#"{{"tag":0,"value":[{}]}}"#,
                (0..20)
                    .map(|i| format!(
                        r#"{{"id":"r{i} a row long enough to be kept, well past the 64 bytes","n":{}}}"#,
                        i + n
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };
        COLLIDE.with(|c| c.set(true));
        reply_reusing(&text(0), &shape, &rows).unwrap();
        assert_eq!(rows.borrow().len(), 8, "one bucket, its first 8");
        // Every row under one key, so the bucket keeps the first 8: each row of the next reply finds
        // the bucket by key, and the byte compare tells its own entry from the others.
        for n in [0, 100, 0] {
            let cached = reply_reusing(&text(n), &shape, &rows).unwrap();
            let full = reply_from_json_text(&text(n), &shape).unwrap();
            assert_eq!(
                cached.value.map(|v| v.to_bytes()),
                full.value.map(|v| v.to_bytes())
            );
        }
        COLLIDE.with(|c| c.set(false));
    }

    #[test]
    fn project_json_text_matches_project_json_without_dom() {
        let item = Shape::Record(vec![
            ("id".into(), Shape::String),
            ("count".into(), Shape::Number),
            ("note".into(), Shape::Option(Box::new(Shape::String))),
        ]);
        let shape = Shape::List(Box::new(item));
        for input in [
            r#"[{"id":"a","count":1,"extra":{"nested":[1,2,3]}},{"id":"b","count":2,"note":"ok"},{"id":"c","count":"bad","count":3}]"#,
            r#"[{"id":"missing_count"}]"#,
            r#"[{"id":1,"count":2}]"#,
        ] {
            let via_dom = crate::project_json(&serde_json::from_str(input).unwrap(), &shape)
                .map(|v| v.to_bytes());
            let streamed = project_json_text(input, &shape)
                .unwrap()
                .map(|v| v.to_bytes());
            assert_eq!(streamed, via_dom, "{input}");
        }
        // Syntax error inside an ignored field or after a shape mismatch still fails as syntax.
        assert!(project_json_text(r#"[{"id":"a","count":1,"extra":[1,}]"#, &shape).is_err());
        assert!(project_json_text(r#"[{"id":1,"count":2,}]"#, &shape).is_err());
    }
}
