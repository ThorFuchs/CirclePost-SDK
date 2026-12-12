#![allow(dead_code)]

use circlepost_core::http::HttpResponse;
use circlepost_core::json::JsonValue;

pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

pub fn fixture_json(name: &str) -> serde_json::Value {
    serde_json::from_slice(&fixture(name)).unwrap()
}

/// Serializes a (test-built) serde value and parses it strictly.
pub fn strict(v: &serde_json::Value) -> JsonValue {
    JsonValue::parse(serde_json::to_vec(v).unwrap().as_slice()).unwrap()
}

pub fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

pub fn response(status: u16, headers: &[(&str, &str)], body: impl Into<Vec<u8>>) -> HttpResponse {
    HttpResponse::new(status, headers.iter().map(|(n, v)| (n.to_string(), v.to_string())), body.into())
}

/// A JSON response with `Cache-Control: no-store`.
pub fn json(status: u16, body: impl Into<Vec<u8>>) -> HttpResponse {
    json_with(status, body, "application/json", &[])
}

pub fn json_with(status: u16, body: impl Into<Vec<u8>>, media: &str, extra: &[(&str, &str)]) -> HttpResponse {
    let mut h = vec![("Cache-Control", "no-store"), ("Content-Type", media)];
    h.extend_from_slice(extra);
    response(status, &h, body)
}

pub fn problem(status: u16, code: &str, fields: &str, extra: &[(&str, &str)]) -> HttpResponse {
    let body = format!(r#"{{"type":"about:blank","title":"t","status":{status},"code":"{code}"{fields}}}"#);
    json_with(status, body, "application/problem+json", extra)
}
