use std::{
    borrow::Cow,
    collections::BTreeMap,
    fmt,
    io::{self, Read, Write},
};

use exact_update::{Baked, Envelope, FileCard, MAX_ENVELOPE_BYTES};
use serde::{de, Deserialize, Deserializer};
use serde_json::{json, value::RawValue, Value};

const MAX_BATCH: usize = 64;

#[derive(Default)]
struct RawFields<'a> {
    app: Option<&'a RawValue>,
    id: Option<&'a RawValue>,
    cohort: Option<&'a RawValue>,
    cohort_receipt: Option<&'a RawValue>,
}

impl<'de> Deserialize<'de> for RawFields<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldsVisitor;

        impl<'de> de::Visitor<'de> for FieldsVisitor {
            type Value = RawFields<'de>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut fields = RawFields::default();
                for _ in 0..MAX_ENVELOPE_BYTES {
                    let Some((key, value)) = map.next_entry::<&RawValue, &RawValue>()? else {
                        return Ok(fields);
                    };
                    let key = key.get();
                    debug_assert!(key.len() >= 2 && key.starts_with('"') && key.ends_with('"'));
                    let decoded;
                    let name = if key.contains('\\') {
                        // A name with a lone surrogate cannot name any of these fields.
                        let Ok(name) = serde_json::from_str::<String>(key) else {
                            continue;
                        };
                        decoded = name;
                        &decoded
                    } else {
                        &key[1..key.len() - 1]
                    };
                    match name {
                        "app" => fields.app = Some(value),
                        "id" => fields.id = Some(value),
                        "cohort" => fields.cohort = Some(value),
                        "cohortReceipt" => fields.cohort_receipt = Some(value),
                        _ => {}
                    }
                }
                Err(de::Error::custom("too many members in the envelope object"))
            }
        }

        deserializer.deserialize_map(FieldsVisitor)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrappedJson {
    #[serde(rename = "$serde_json::private::RawValue")]
    raw: String,
}

fn unwrapped_json(text: &str) -> Cow<'_, str> {
    let mut document = Cow::Borrowed(text);
    // Serde's Value reader decodes this wrapper. Unwrap it to locate the original fields.
    for _ in 0..text.len() {
        if !document.trim_start().starts_with('{') {
            break;
        }
        let Ok(WrappedJson { raw }) = serde_json::from_str(&document) else {
            break;
        };
        debug_assert!(raw.len() < document.len());
        document = Cow::Owned(raw);
    }
    document
}

fn app_id(fields: &RawFields<'_>) -> Option<String> {
    let app = unwrapped_json(fields.app?.get());
    let fields: RawFields = serde_json::from_str(&app).ok()?;
    serde_json::from_str(&unwrapped_json(fields.id?.get())).ok()
}

fn carried_json(raw: &RawValue, inline: bool) -> Result<Value, String> {
    let value: Value = serde_json::from_str(raw.get()).map_err(|error| error.to_string())?;
    let mut canonical_value = Cow::Borrowed(&value);
    // The former inline-to-blob encoder used the envelope's top-level signature omission.
    if inline && value.get("signature").is_some() {
        let mut unsigned = value.clone();
        unsigned.as_object_mut().unwrap().remove("signature");
        canonical_value = Cow::Owned(unsigned);
    }
    let canonical = exact_update::envelope::canonical_value(&canonical_value)?;
    Ok(json!({ "raw": raw.get(), "canonical": canonical, "value": value }))
}

fn file_card(card: &FileCard) -> Value {
    json!({ "url": card.url, "sha256": card.sha256, "bytes": card.bytes })
}

fn publisher_head(envelope: &Envelope) -> Value {
    let mut plan = file_card(&envelope.plan);
    if let Some(version) = envelope.format_version {
        plan["formatVersion"] = json!(version);
    }
    if let Some(schema) = &envelope.kernel_schema {
        plan["kernelSchema"] = json!(schema);
    }
    let assets = envelope.index.as_ref().map(|index| {
        let mut card = file_card(&index.card);
        card["count"] = json!(index.count);
        card
    });
    json!({
        "app": { "id": envelope.app_id, "name": envelope.app_name },
        "plan": plan,
        "stream": {
            "app": envelope.stream.app, "channel": envelope.stream.channel,
            "compatibilityId": envelope.stream.compatibility_id, "seq": envelope.stream.seq,
        },
        "assets": assets,
        "sunset": envelope.sunset.as_ref().map(|card| json!({ "message": card.message, "store": card.store })),
        "release": envelope.release,
        "signature": envelope.signature.as_ref().map(|signature| json!({ "keyId": signature.key_id })),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HeadRequest {
    app: String,
    channel: String,
    compatibility_id: String,
    keys: BTreeMap<String, String>,
    trust: String,
}

impl HeadRequest {
    fn baked(&self) -> Result<Baked, String> {
        let compat = json!({
            "id": self.compatibility_id,
            "inputs": { "app": self.app, "trust": self.trust, "keys": self.keys },
            "delivery": { "channel": self.channel },
            "embedded": {
                "seq": 0, "genesis": true, "assets": [],
                "plan": { "sha256": exact_update::sha256_hex(&[]), "bytes": 0 }
            },
        });
        Baked::from_compat(&compat.to_string(), &[])
    }

    fn inspect(&self, baked: &Baked, bytes: &[u8]) -> Result<Value, String> {
        debug_assert!(bytes.len() <= MAX_ENVELOPE_BYTES);
        let text = std::str::from_utf8(bytes)
            .map_err(|error| format!("the envelope is not UTF-8: {error}"))?;
        let document = unwrapped_json(text);
        // A foreign version can use values this reader cannot decode. Discover its app ID
        // from raw fields before the installed reader interprets the document.
        let fields = serde_json::from_str::<RawFields>(&document);
        if let Some(id) = fields
            .as_ref()
            .ok()
            .and_then(app_id)
            .filter(|id| !id.is_empty() && *id != self.app)
        {
            return Ok(json!({ "foreignApp": true, "problem": format!(
                "the head is for {id}; this binary is {}", self.app
            ) }));
        }
        let envelope = match Envelope::parse(bytes) {
            Ok(envelope) => envelope,
            Err(problem)
                if problem.starts_with("the envelope is not JSON:")
                    && serde_json::from_str::<&RawValue>(text).is_err() =>
            {
                return Ok(json!({ "problem": problem, "malformedJson": true }));
            }
            Err(problem) => return Err(problem),
        };
        envelope.validate_stream(&self.app, &self.channel, &self.compatibility_id)?;
        baked.embedded.verify(&envelope)?;
        let authenticated = envelope.signature.is_some();

        let fields = fields.map_err(|error| error.to_string())?;
        let inline_cohort = fields
            .cohort
            .map(|raw| carried_json(raw, true))
            .transpose()?;
        let cohort_card = fields
            .cohort_receipt
            .map(|raw| carried_json(raw, false))
            .transpose()?;
        Ok(json!({
            "authenticated": authenticated,
            "entryDigest": envelope.digest,
            "head": publisher_head(&envelope),
            "inlineCohort": inline_cohort,
            "cohortCard": cohort_card,
        }))
    }
}

pub(super) fn run(config: &str) -> Result<(), String> {
    let request: HeadRequest =
        serde_json::from_str(config).map_err(|error| format!("invalid request: {error}"))?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let baked = request.baked();
    for _ in 0..MAX_BATCH {
        let mut length = [0; 4];
        if input
            .read(&mut length[..1])
            .map_err(|error| error.to_string())?
            == 0
        {
            return Ok(());
        }
        input
            .read_exact(&mut length[1..])
            .map_err(|error| format!("reading frame length: {error}"))?;
        let length = u32::from_be_bytes(length) as usize;
        let answer = if length > MAX_ENVELOPE_BYTES {
            let discarded = io::copy(&mut input.by_ref().take(length as u64), &mut io::sink())
                .map_err(|error| format!("discarding oversized envelope frame: {error}"))?;
            if discarded != length as u64 {
                return Err(format!(
                    "oversized envelope frame ended after {discarded} of {length} bytes"
                ));
            }
            Err(format!(
                "the envelope is {length} bytes; the most is {MAX_ENVELOPE_BYTES}"
            ))
        } else {
            let mut bytes = vec![0; length];
            input
                .read_exact(&mut bytes)
                .map_err(|error| format!("reading envelope frame: {error}"))?;
            baked
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|baked| request.inspect(baked, &bytes))
        };
        let answer = answer.unwrap_or_else(|problem| json!({ "problem": problem }));
        reply(&mut output, answer)?;
    }
    if input.read(&mut [0]).map_err(|error| error.to_string())? != 0 {
        return Err(format!("a batch may contain at most {MAX_BATCH} envelopes"));
    }
    Ok(())
}

fn reply(output: &mut impl Write, answer: Value) -> Result<(), String> {
    serde_json::to_writer(&mut *output, &answer)
        .map_err(|error| format!("writing verifier reply: {error}"))?;
    writeln!(output).map_err(|error| format!("writing verifier reply: {error}"))
}
