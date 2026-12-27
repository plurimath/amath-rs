#![allow(dead_code)]
use serde_json::{Map, Value};
use std::collections::HashMap;
pub fn is_input_ref(map: &Map<String, Value>) -> bool {
    map.get("offset").is_some_and(Value::is_u64)
        && map.get("length").is_some_and(Value::is_u64)
        && map.keys().all(|k| {
            matches!(
                k.as_str(),
                "offset" | "length" | "value" | "line" | "column"
            )
        })
}

fn is_tagged_array(map: &Map<String, Value>) -> bool {
    map.len() == 2
        && map.get("tag").is_some_and(Value::is_string)
        && map.get("items").is_some_and(Value::is_array)
}

fn is_plain_hash(value: &Value) -> bool {
    matches!(value, Value::Object(m) if !is_input_ref(m))
}

/// Flatten parsanol-tree/v2 TaggedArray nodes the way the Parslet-style
/// binders do: `repetition` is an array, `maybe` is its item or nil,
/// `sequence` merges hashes (captures win over bare spans), drops nils,
/// and a lone item is itself.
pub fn flatten_shape(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(flatten_shape).collect()),
        Value::Object(map) if is_input_ref(map) => value.clone(),
        Value::Object(map) if is_tagged_array(map) => {
            let items: Vec<Value> = map["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(flatten_shape)
                .collect();
            let tag = map["tag"].as_str().unwrap().trim_start_matches(':');
            match tag {
                "repetition" => Value::Array(items),
                "maybe" => items.into_iter().next().unwrap_or(Value::Null),
                "sequence" => fold_sequence(items),
                other => panic!("parsanol-tree/v2: unknown TaggedArray tag {other:?}"),
            }
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), flatten_shape(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn fold_sequence(items: Vec<Value>) -> Value {
    let present: Vec<Value> = items.into_iter().filter(|i| !i.is_null()).collect();
    if present.is_empty() {
        return Value::Null;
    }
    if present.len() == 1 {
        return present.into_iter().next().unwrap();
    }
    let hashes = present.iter().filter(|i| is_plain_hash(i)).count();
    let refs_or_hashes = present.iter().all(|i| matches!(i, Value::Object(_)));
    if hashes > 0 && refs_or_hashes {
        let mut merged = Map::new();
        for item in present.iter().filter(|i| is_plain_hash(i)) {
            merged.extend(item.as_object().unwrap().clone());
        }
        return Value::Object(merged);
    }
    Value::Array(present)
}

/// One key with one value, in the order the canonical form writes them.
fn tagged(key: &str, value: Value) -> Value {
    let mut map = Map::new();
    map.insert(key.to_string(), value);
    Value::Object(map)
}

/// Character offsets along one source. A cursor advances from the last
/// position asked, so slices visited in document order (as the tree walks
/// them) cost O(1) each instead of a recount from the start of the source.
struct CharOffsets {
    byte: usize,
    chars: usize,
}

impl CharOffsets {
    fn new() -> Self {
        CharOffsets { byte: 0, chars: 0 }
    }

    /// The character offset of byte `offset`, None where the byte is not a
    /// character boundary (what `source.get(..offset)` answers).
    fn at(&mut self, source: &str, offset: usize) -> Option<usize> {
        if !source.is_char_boundary(offset) {
            return None;
        }
        if offset < self.byte {
            self.byte = 0;
            self.chars = 0;
        }
        for ch in source[self.byte..offset].chars() {
            self.byte += ch.len_utf8();
            self.chars += 1;
        }
        Some(self.chars)
    }
}

/// `value` (a parsanol-tree/v2 node) in canonical tagged form. `source`
/// is the grammar input the slices point into.
///
/// Each node is built once and moved into its parent: a `json!` here would
/// re-serialise the child `Value` (a deep copy of its whole subtree) at
/// every level, which is quadratic on a long chain such as a sum.
pub fn dump_canonical(value: &Value, source: &str, renames: &HashMap<String, String>) -> Value {
    fn dump(
        v: &Value,
        source: &str,
        renames: &HashMap<String, String>,
        offsets: &mut CharOffsets,
    ) -> Value {
        match v {
            Value::Null => tagged("nil", Value::Bool(true)),
            Value::Bool(b) => tagged("bool", Value::Bool(*b)),
            Value::Number(n) => match n.as_i64() {
                Some(i) => tagged("int", Value::String(i.to_string())),
                None => panic!("no canonical form for non-integer {n}"),
            },
            Value::String(s) => tagged("str", Value::String(s.clone())),
            Value::Array(items) => tagged(
                "array",
                Value::Array(
                    items
                        .iter()
                        .map(|i| dump(i, source, renames, offsets))
                        .collect(),
                ),
            ),
            Value::Object(map) if is_input_ref(map) => {
                let offset = map["offset"].as_u64().unwrap() as usize;
                let text = match map.get("value").and_then(Value::as_str) {
                    Some(text) => text.to_string(),
                    None => {
                        let length = map["length"].as_u64().unwrap() as usize;
                        source[offset..].chars().take(length).collect()
                    }
                };
                let char_offset = offsets.at(source, offset);
                let mut slice = Map::new();
                slice.insert("slice".to_string(), Value::String(text));
                slice.insert("byte_offset".to_string(), Value::from(offset as u64));
                slice.insert(
                    "char_offset".to_string(),
                    char_offset.map_or(Value::Null, |c| Value::from(c as u64)),
                );
                Value::Object(slice)
            }
            Value::Object(map) => {
                let pairs: Vec<Value> = map
                    .iter()
                    .map(|(k, item)| {
                        let key = match renames.get(k) {
                            Some(renamed) => tagged("str", Value::String(renamed.clone())),
                            None => tagged("sym", Value::String(k.clone())),
                        };
                        Value::Array(vec![key, dump(item, source, renames, offsets)])
                    })
                    .collect();
                tagged("hash", Value::Array(pairs))
            }
        }
    }
    dump(
        &flatten_shape(value),
        source,
        renames,
        &mut CharOffsets::new(),
    )
}
