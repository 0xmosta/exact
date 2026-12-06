//! Literal, duplicate-refusing JSON value reader shared by `exact-update` and
//! `contract` (`Manifest::read`; LLP 1026 D11).

use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::fmt;

const OVERFLOW: &str = "a container has more members than its document has bytes";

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
        Err(de::Error::custom(OVERFLOW))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        for _ in 0..=self.0 {
            let Some(name) = map.next_key::<String>()? else {
                return Ok(Value::Object(object));
            };
            if object.contains_key(&name) {
                return Err(de::Error::custom(format_args!(
                    "the member name {name:?} repeats"
                )));
            }
            object.insert(name, map.next_value_seed(self)?);
        }
        Err(de::Error::custom(OVERFLOW))
    }
}
