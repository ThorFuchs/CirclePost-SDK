//! Restricted RFC 8785 JCS of CDA-FP-001 §2.1: nonnegative integers up to
//! 2^53−1, strings, arrays, objects, null and booleans. Parsing admits only
//! input whose bytes already are the canonical form.

use serde_json::Value;

use crate::error::{CircleMlsError, Result};

pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
/// Local JSON record ceiling (§2.1).
pub const MAX_RECORD_BYTES: usize = 262_144;
pub const MAX_DEPTH: usize = 16;
pub const MAX_CONTAINER_ITEMS: usize = 128;

fn invalid(reason: &str) -> CircleMlsError {
    CircleMlsError::InvalidInput(format!("JCS: {reason}"))
}

/// The canonical UTF-8 bytes of `value`.
pub fn canonical(value: &Value) -> Result<Vec<u8>> {
    let mut out = String::new();
    write_value(value, &mut out)?;
    Ok(out.into_bytes())
}

fn write_value(value: &Value, out: &mut String) -> Result<()> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match n.as_u64() {
            Some(v) if v <= MAX_SAFE_INTEGER => out.push_str(&v.to_string()),
            _ => return Err(invalid("number outside the restricted integer profile")),
        },
        Value::String(s) => write_string(s, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            // Property order: unsigned UTF-16 code units (RFC 8785 §3.2.3).
            let mut keys: Vec<(&String, Vec<u16>)> = map.keys().map(|k| (k, k.encode_utf16().collect())).collect();
            keys.sort_by(|a, b| a.1.cmp(&b.1));
            out.push('{');
            for (i, (key, _)) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_value(&map[*key], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Parses `bytes` as one restricted-JCS value. Rejects anything over the
/// byte, depth or container bounds and any input that is not byte-identical
/// to its canonical form (duplicate names, whitespace, escapes, ordering,
/// fractions, exponents, negative numbers, BOM, trailing data).
pub fn parse_exact(bytes: &[u8], max_bytes: usize) -> Result<Value> {
    if bytes.len() > max_bytes {
        return Err(invalid("byte ceiling"));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| invalid("not strict JSON"))?;
    check_bounds(&value, 1)?;
    if canonical(&value)? != bytes {
        return Err(invalid("not exact canonical bytes"));
    }
    Ok(value)
}

fn check_bounds(value: &Value, depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(invalid("depth"));
    }
    match value {
        Value::Array(items) => {
            if items.len() > MAX_CONTAINER_ITEMS {
                return Err(invalid("container size"));
            }
            items.iter().try_for_each(|v| check_bounds(v, depth + 1))
        }
        Value::Object(map) => {
            if map.len() > MAX_CONTAINER_ITEMS {
                return Err(invalid("container size"));
            }
            map.values().try_for_each(|v| check_bounds(v, depth + 1))
        }
        _ => Ok(()),
    }
}
