//! The one reading of a trust document: a head, a publisher receipt and the envelope it signs,
//! and the key table in `compat.json` (LLP 1026 D11). Every verifier checks what this reading gives:
//!
//! - A member name that repeats in an object, at any depth, is refused: RFC 8259 §4 leaves its
//!   meaning to the reader, and I-JSON (RFC 7493 §2.3) forbids it.
//! - Every member name is literal. Once a build enables `raw_value`, serde_json's `Value` reads
//!   an object whose first member is `$serde_json::private::RawValue` as a wrapper.

use serde::de::{self, Deserialize, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{value::RawValue, Map, Number, Value};
use std::collections::BTreeMap;
use std::fmt;

/// The most arrays and objects that nest: serde_json refuses a 128th, and so does [`members`].
const MAX_CONTAINERS: usize = 127;

fn repeated<E: de::Error>(name: impl fmt::Debug) -> E {
    E::custom(format_args!("the member name {name:?} repeats"))
}

fn overflow<E: de::Error>() -> E {
    E::custom("a container has more members than its document has bytes")
}

/// Read `bytes` as `serde_json::from_slice::<Value>` does, in its words, but refuse a repeated
/// member name at any depth and take every member name literally.
pub fn read(bytes: &[u8]) -> Result<Value, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = Literal(bytes.len()).deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

/// Reads one value of a document `.0` bytes long.
#[derive(Clone, Copy)]
struct Literal(usize);

impl<'de> DeserializeSeed<'de> for Literal {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Literal {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(Number::from_f64(value).map_or(Value::Null, Value::Number))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        for _ in 0..=self.0 {
            let Some(item) = seq.next_element_seed(self)? else {
                return Ok(Value::Array(items));
            };
            items.push(item);
        }
        Err(overflow())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        for _ in 0..=self.0 {
            let Some(name) = map.next_key::<String>()? else {
                return Ok(Value::Object(object));
            };
            if object.contains_key(&name) {
                return Err(repeated(name));
            }
            let value = map.next_value_seed(self)?;
            object.insert(name, value);
        }
        Err(overflow())
    }
}

/// A JSON object's members as written: each name literal and each value its original text.
#[derive(Debug, Default)]
pub struct Members<'a>(BTreeMap<Vec<u8>, &'a RawValue>);

impl<'a> Members<'a> {
    /// The original text of the member `name`, if the object has it.
    pub fn get(&self, name: &str) -> Option<&'a RawValue> {
        self.0.get(name.as_bytes()).copied()
    }
}

/// The members of the object `bytes`, with no value decoded: a foreign envelope's numbers and
/// strings can be ones [`read`] refuses. A repeated member name at any depth is refused as
/// [`read`] refuses it; names compare as WTF-8, so a lone surrogate does not hide a repeat.
pub fn members(bytes: &[u8]) -> Result<Members<'_>, serde_json::Error> {
    Undecoded(1, bytes.len()).walk(serde_json::from_slice(bytes)?)
}

/// A member name as written, escapes resolved; serde_json yields a lone surrogate as WTF-8.
struct Name(Vec<u8>);

impl<'de> Deserialize<'de> for Name {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;
        impl Visitor<'_> for Bytes {
            type Value = Name;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a member name")
            }
            fn visit_bytes<E: de::Error>(self, name: &[u8]) -> Result<Name, E> {
                Ok(Name(name.to_vec()))
            }
        }
        deserializer.deserialize_bytes(Bytes)
    }
}

/// Walks a container `.0` deep in a document `.1` bytes long, decoding no scalar. Each container
/// is read from its own text, so the work is the document's length times its nesting.
#[derive(Clone, Copy)]
struct Undecoded(usize, usize);

impl Undecoded {
    /// An array's members are none; a scalar is refused.
    fn walk(self, container: &RawValue) -> Result<Members<'_>, serde_json::Error> {
        let mut deserializer = serde_json::Deserializer::from_str(container.get());
        let members = (&mut deserializer).deserialize_any(self)?;
        deserializer.end()?;
        Ok(members)
    }

    fn descend(self, value: &RawValue) -> Result<(), serde_json::Error> {
        let inner = Self(self.0 + 1, self.1);
        if !matches!(value.get().as_bytes().first(), Some(b'{' | b'[')) {
            Ok(())
        } else if inner.0 > MAX_CONTAINERS {
            Err(de::Error::custom("recursion limit exceeded"))
        } else {
            inner.walk(value).map(drop)
        }
    }
}

impl<'de> Visitor<'de> for Undecoded {
    type Value = Members<'de>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Members<'de>, A::Error> {
        for _ in 0..=self.1 {
            let Some(item) = seq.next_element::<&RawValue>()? else {
                return Ok(Members::default());
            };
            self.descend(item).map_err(de::Error::custom)?;
        }
        Err(overflow())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Members<'de>, A::Error> {
        let mut members = BTreeMap::new();
        for _ in 0..=self.1 {
            let Some(Name(name)) = map.next_key()? else {
                return Ok(Members(members));
            };
            if members.contains_key(&name) {
                return Err(repeated(String::from_utf8_lossy(&name)));
            }
            let value: &RawValue = map.next_value()?;
            self.descend(value).map_err(de::Error::custom)?;
            members.insert(name, value);
        }
        Err(overflow())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_name_is_refused_at_every_depth_by_both_readers() {
        for text in [
            r#"{"a":1,"a":1}"#,
            r#"{"a":{"b":[{"c":1,"\u0063":2}]}}"#,
            r#"{"y":[{"x":{"\ud800":1,"\uD800":2}}]}"#,
        ] {
            let refused = members(text.as_bytes()).unwrap_err().to_string();
            assert!(refused.contains("repeats"), "{text}: {refused}");
            if !text.contains("ud800") {
                let refused = read(text.as_bytes()).unwrap_err().to_string();
                assert!(refused.contains("repeats"), "{text}: {refused}");
            }
        }
    }

    #[test]
    fn names_are_literal_and_values_keep_their_original_text() {
        let text = r#"{"$serde_json::private::RawValue":"{\"a\":1}", "b" : [ 1e400 ]}"#;
        let value = read(text.replace("1e400", "1").as_bytes()).unwrap();
        assert_eq!(value["$serde_json::private::RawValue"], r#"{"a":1}"#);
        let members = members(text.as_bytes()).unwrap();
        assert_eq!(members.get("b").unwrap().get(), "[ 1e400 ]");
        assert!(members.get("a").is_none());
        // Apart from a repeated name, `read` refuses what `Value` refuses, in the same words.
        let unread = r#"{"b" : [ 1e400 ]}"#;
        assert_eq!(
            read(unread.as_bytes()).unwrap_err().to_string(),
            serde_json::from_str::<Value>(unread)
                .unwrap_err()
                .to_string()
        );
    }

    #[test]
    fn both_readers_stop_where_serde_json_does() {
        for nested in 120..135 {
            let text = format!(r#"{{"a":{}{}}}"#, "[".repeat(nested), "]".repeat(nested));
            let accepted = serde_json::from_str::<Value>(&text).is_ok();
            assert_eq!(read(text.as_bytes()).is_ok(), accepted, "{nested}");
            assert_eq!(members(text.as_bytes()).is_ok(), accepted, "{nested}");
        }
    }
}
