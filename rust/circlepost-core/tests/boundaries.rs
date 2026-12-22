//! The shared boundary values of CP-E09 (`wire-boundaries.json`) against the
//! parsers that read a Delivery Service's answers. The groups `fetchLimits`,
//! `signatureTimes` and `retentionExpiry` are decisions of a Delivery
//! Service only and have no counterpart in a client.

mod common;

use circlepost_core::client::check_page;
use circlepost_core::encoding::{decimal, utc_timestamp_seconds, MessageId};
use circlepost_core::json::JsonValue;
use circlepost_core::model::{AppendReceipt, LeaveReceipt, LogHead, MessagePage, Problem, WireObject};
use common::*;
use serde_json::{json, Value};

const ID: &str = "AAAAAAAAAAAAAAAAAAAAAA";

fn cases(group: &str) -> Vec<Value> {
    let all = fixture_json("wire-boundaries.json")[group].as_array().unwrap().clone();
    assert!(!all.is_empty());
    all
}

fn decode<T: WireObject>(v: Value) -> bool {
    T::decode(&serde_json::to_vec(&v).unwrap()).is_ok()
}

/// Collects every deviation, so that one run shows all of them.
fn check(failures: &mut Vec<String>, name: &str, case: &Value, got: bool, expected: bool) {
    if got != expected {
        failures.push(format!("{name} {}: accepted {got}, expected {expected}", case["id"]));
    }
}

fn head(head: &str, floor: &str) -> Value {
    json!({"state": "active", "head": head, "retentionFloor": floor, "minimumRetentionSeconds": 7_776_000})
}

#[test]
fn decimal_strings() {
    let mut failures = vec![];
    for c in cases("decimalStrings") {
        let text = c["text"].as_str().unwrap();
        let flag = |k: &str| c[k].as_bool().unwrap();
        check(&mut failures, "cursor", &c, decimal::parse(text).is_ok(), flag("cursor"));
        if flag("cursor") {
            assert_eq!(decimal::format(decimal::parse(text).unwrap()), text, "exact value");
        }
        check(&mut failures, "head", &c, decode::<LogHead>(head(text, "1")), flag("head"));
        check(&mut failures, "floor", &c, decode::<LogHead>(head("0", text)), flag("floor"));
        let digest = json!({"algorithm": "sha-256", "value": "47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU"});
        let receipt = json!({"messageID": format!("m1.1.{ID}"), "sequence": text, "payloadDigest": digest, "storedAt": "2026-01-01T00:00:00Z"});
        check(&mut failures, "receipt sequence", &c, decode::<AppendReceipt>(receipt), flag("sequence"));
        check(&mut failures, "row sequence", &c, decode::<MessagePage>(page(&[text], text, text, "1")), flag("sequence"));
        check(&mut failures, "headAtRead", &c, decode::<MessagePage>(page(&[], "0", text, "1")), flag("head"));
        let left = json!({"circleID": ID, "memberID": ID, "state": "closed", "closedAt": 1, "finalHead": text, "departedAt": 1, "receiptExpiresAt": 86_401});
        check(&mut failures, "finalHead", &c, decode::<LeaveReceipt>(left), flag("head"));
        let expired = |cursor: &str, floor: &str, head: &str| {
            decode::<Problem>(json!({"type": "about:blank", "title": "t", "status": 410, "code": "circlepost.cursor_expired",
                "requestedCursor": cursor, "retentionFloor": floor, "head": head}))
        };
        check(&mut failures, "requestedCursor", &c, expired(text, "1", "1"), flag("cursor"));
        check(&mut failures, "problem floor", &c, expired("1", text, "1"), flag("floor"));
        check(&mut failures, "problem head", &c, expired("1", "1", text), flag("head"));
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn json_integers_and_unix_seconds() {
    let mut failures = vec![];
    for c in cases("jsonIntegers") {
        let token = c["token"].as_str().unwrap();
        let integer = JsonValue::parse(format!(r#"{{"v":{token}}}"#).as_bytes()).is_ok();
        check(&mut failures, "integer", &c, integer, c["integer"].as_bool().unwrap());
        let closed = format!(r#"{{"state":"closed","head":"1","retentionFloor":"1","minimumRetentionSeconds":7776000,"closedAt":{token}}}"#);
        check(&mut failures, "closedAt", &c, LogHead::decode(closed.as_bytes()).is_ok(), c["utcSecond"].as_bool().unwrap());
        let id = MessageId::parse(&format!("m1.{token}.{ID}")).is_ok();
        check(&mut failures, "issuedAt", &c, id, c["utcSecond"].as_bool().unwrap());
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn utc_strings() {
    for c in cases("utcStrings") {
        assert_eq!(utc_timestamp_seconds(c["text"].as_str().unwrap()), c["second"].as_u64(), "{}", c["id"]);
    }
}

/// The client checks the form of a MessageID; the clock tolerance is the
/// Delivery Service's.
#[test]
fn message_ids() {
    let mut failures = vec![];
    for c in cases("messageIDs") {
        let accepted = c["status"] != 400 || c["id"] == "too-far-future";
        check(&mut failures, "MessageID", &c, MessageId::parse(c["messageID"].as_str().unwrap()).is_ok(), accepted);
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A page is believed only where a Delivery Service may answer with one.
#[test]
fn fetch_cursors() {
    let mut failures = vec![];
    for c in cases("fetchCursors") {
        let text = |k: &str| c[k].as_str().unwrap();
        let (after, last) = (decimal::parse(text("after")).unwrap(), decimal::parse(text("head")).unwrap());
        // One row if there can be one, as `firstSequence` says for the 200s.
        let row = (after < last).then(|| (after + 1).to_string());
        if c["status"] == 200 {
            assert_eq!(row.as_deref(), c["firstSequence"].as_str(), "{}", c["id"]);
        }
        let rows: Vec<&str> = row.as_deref().into_iter().collect();
        let next = row.clone().unwrap_or(after.to_string());
        let answer = page(&rows, &next, text("head"), text("retentionFloor"));
        let accepted = MessagePage::decode(&serde_json::to_vec(&answer).unwrap()).is_ok_and(|p| check_page(&p, after, None).is_ok());
        check(&mut failures, "page", &c, accepted, c["status"] == 200);
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A Leave receipt whose expiry is not representable is refused.
#[test]
fn leave_receipt_deadlines() {
    let mut seen = 0;
    for c in cases("deadlines").into_iter().filter(|c| c["kind"] == "leave-receipt") {
        let start = c["start"].as_u64().unwrap();
        let left = json!({"circleID": ID, "memberID": ID, "state": "closed", "closedAt": start, "finalHead": "1", "departedAt": start,
            "receiptExpiresAt": start + c["seconds"].as_u64().unwrap()});
        assert_eq!(decode::<LeaveReceipt>(left), !c["deadline"].is_null(), "{}", c["id"]);
        seen += 1;
    }
    assert_eq!(seen, 2);
}

fn page(sequences: &[&str], next: &str, head: &str, floor: &str) -> Value {
    let rows: Vec<Value> = sequences
        .iter()
        .map(|s| json!({"messageID": format!("m1.1.{ID}"), "senderMemberID": ID, "sequence": s, "storedAt": "2026-01-01T00:00:00Z", "payload": "AA"}))
        .collect();
    let more = !rows.is_empty() && next != head;
    json!({"messages": rows, "nextCursor": next, "headAtRead": head, "retentionFloorAtRead": floor, "hasMore": more, "stateAtRead": "active"})
}
