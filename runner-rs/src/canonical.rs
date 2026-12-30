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
        Value::Object(map) => canonical_object(map, canonical_stringify),
    }
}

/// Canonical JSON matching Node's `canonicalStringify` / `JSON.stringify` numbers.
/// Ledger hashes written by the Node runner use this form (`0.000009`, not `9e-6`).
pub fn canonical_stringify_js(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(v) => {
            if *v {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        Value::Number(n) => js_number_to_string(n),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()),
        Value::Array(items) => {
            let inner = items
                .iter()
                .map(canonical_stringify_js)
                .collect::<Vec<_>>()
                .join(",");
            format!("[{inner}]")
        }
        Value::Object(map) => canonical_object(map, canonical_stringify_js),
    }
}

fn canonical_object(
    map: &serde_json::Map<String, Value>,
    stringify: fn(&Value) -> String,
) -> String {
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    let inner = keys
        .into_iter()
        .map(|k| {
            format!(
                "{}:{}",
                serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string()),
                stringify(&map[k])
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{{{inner}}}")
}

fn js_number_to_string(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    match n.as_f64() {
        Some(f) => format_js_f64(f),
        None => n.to_string(),
    }
}

/// ECMAScript `Number::toString` / `JSON.stringify` for a finite f64.
fn format_js_f64(value: f64) -> String {
    if !value.is_finite() {
        return "null".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let negative = value.is_sign_negative();
    let mut buf = ryu::Buffer::new();
    let rendered = buf.format_finite(value.abs());
    let (digits, n) = shortest_digits_and_point(rendered);
    let k = digits.len() as i32;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        let split = n as usize;
        format!("{}.{}", &digits[..split], &digits[split..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let exp = n - 1;
        let mantissa = if k == 1 {
            digits
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        if exp >= 0 {
            format!("{mantissa}e+{exp}")
        } else {
            format!("{mantissa}e{exp}")
        }
    };
    if negative {
        format!("-{body}")
    } else {
        body
    }
}

/// Parse a ryu finite rendering into (significand digits, decimal-point position n)
/// where value = int(digits) × 10^(n-k) and k = digits.len().
fn shortest_digits_and_point(rendered: &str) -> (String, i32) {
    let (mantissa, sci_exp) = match rendered.split_once(['e', 'E']) {
        Some((mant, exp)) => (mant, exp.parse::<i32>().unwrap_or(0)),
        None => (rendered, 0),
    };
    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((int_part, frac_part)) => (int_part, frac_part),
        None => (mantissa, ""),
    };
    let mut digits = format!("{int_part}{frac_part}");
    let leading = digits.chars().take_while(|c| *c == '0').count();
    digits = digits[leading..].to_string();
    if digits.is_empty() {
        return ("0".to_string(), 1);
    }
    let mut decimal_exp = sci_exp - frac_part.len() as i32;
    while digits.ends_with('0') && digits.len() > 1 {
        digits.pop();
        decimal_exp += 1;
    }
    let n = decimal_exp + digits.len() as i32;
    (digits, n)
}

pub fn hash_result(output: &Value) -> String {
    let mut clone = output.clone();
    if let Some(obj) = clone.as_object_mut() {
        obj.remove("sha256");
    }
    sha256_text(&canonical_stringify(&clone))
}

pub fn hash_result_js(output: &Value) -> String {
    let mut clone = output.clone();
    if let Some(obj) = clone.as_object_mut() {
        obj.remove("sha256");
    }
    sha256_text(&canonical_stringify_js(&clone))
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn js_canonical_numbers_match_json_stringify() {
        let cases = [
            (json!(0.000009), "0.000009"),
            (json!(0.000002), "0.000002"),
            (json!(0.000001), "0.000001"),
            (json!(0.00001), "0.00001"),
            (json!(0.008878), "0.008878"),
            (json!(1e-7), "1e-7"),
            (json!(1e20), "100000000000000000000"),
            (json!(1e21), "1e+21"),
            (json!(0), "0"),
            (json!(1), "1"),
            (json!(188), "188"),
        ];
        for (value, expected) in cases {
            assert_eq!(canonical_stringify_js(&value), expected, "value {value}");
        }
        assert_eq!(canonical_stringify(&json!(0.000009)), "9e-6");
    }
}
