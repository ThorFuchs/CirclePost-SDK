//! The message format of the CirclePost demo apps, so that a terminal and an
//! app in one Circle can read each other.
//!
//! Format "circle-chat/1": exactly the bytes `{"v":1,"type":"text","text":…}`
//! in this order, without spaces, at most 4096 bytes of text. Anything else
//! is not a text message.

use serde::{Deserialize, Serialize};

pub const MAX_TEXT_BYTES: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    v: u8,
    #[serde(rename = "type")]
    kind: String,
    text: String,
}

/// `None` if the text is empty or too long.
pub fn encode(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || text.len() > MAX_TEXT_BYTES {
        return None;
    }
    serde_json::to_vec(&Payload { v: 1, kind: "text".into(), text: text.into() }).ok()
}

pub fn decode(plaintext: &[u8]) -> Option<String> {
    let payload: Payload = serde_json::from_slice(plaintext).ok()?;
    (encode(&payload.text)? == plaintext).then_some(payload.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bytes_are_those_of_the_apps() {
        let text = "Grüße \"\\\n\t\u{8}\u{c}\u{1}/\u{7f}\u{2028}👋";
        let expected = "{\"v\":1,\"type\":\"text\",\"text\":\"Grüße \\\"\\\\\\n\\t\\b\\f\\u0001/\u{7f}\u{2028}👋\"}";
        assert_eq!(encode(text).unwrap(), expected.as_bytes());
        assert_eq!(decode(expected.as_bytes()).as_deref(), Some(text));
    }

    #[test]
    fn only_the_exact_form_is_a_message() {
        assert_eq!(encode(""), None);
        assert!(encode(&"x".repeat(MAX_TEXT_BYTES)).is_some());
        assert_eq!(encode(&"x".repeat(MAX_TEXT_BYTES + 1)), None);
        for other in [
            "plain",
            r#"{"type":"text","v":1,"text":"a"}"#,
            r#"{"v":1,"type":"text","text": "a"}"#,
            r#"{"v":2,"type":"text","text":"a"}"#,
            r#"{"v":1,"type":"image","text":"a"}"#,
            r#"{"v":1,"type":"text","text":""}"#,
            r#"{"v":1,"type":"text","text":"a","x":1}"#,
        ] {
            assert_eq!(decode(other.as_bytes()), None, "{other}");
        }
    }
}
