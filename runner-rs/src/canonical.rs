use serde_json::Value;
use sha2::{Digest, Sha256};

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn sha256_text(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

pub fn canonical_stringify(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(v) => {
            if *v {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()),
        Value::Array(items) => {
            let inner = items
                .iter()
                .map(canonical_stringify)
                .collect::<Vec<_>>()
                .join(",");
            format!("[{inner}]")
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let inner = keys
                .into_iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string()),
                        canonical_stringify(&map[k])
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{inner}}}")
        }
    }
}

pub fn hash_result(output: &Value) -> String {
    let mut clone = output.clone();
    if let Some(obj) = clone.as_object_mut() {
        obj.remove("sha256");
    }
    sha256_text(&canonical_stringify(&clone))
}

pub fn finalize(mut output: Value) -> Value {
    if let Some(obj) = output.as_object_mut() {
        obj.remove("sha256");
    }
    let digest = hash_result(&output);
    if let Some(obj) = output.as_object_mut() {
        obj.insert("sha256".to_string(), Value::String(digest));
    }
    output
}

pub fn i32_bytes_sha256(values: &[i32]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    sha256_hex(&bytes)
}
