//! The valid requests of CP-E10 and CP-E12 (`http-request-cases.json`),
//! rebuilt by the client calls an app uses and compared field by field. The
//! refused variants of the fixture test a Delivery Service's verifier and
//! have no counterpart in a client.

mod common;

use circlepost_core::client::{CirclePostClient, Credential};
use circlepost_core::encoding::{base64url, CircleId, DeliveryOrigin, KeyId, MemberId, MessageId};
use circlepost_core::rng::Rng;
use circlepost_core::signing::Ed25519AuthorizationKey;
use common::*;
use serde_json::Value;

/// Hands out the nonce of the fixture.
struct FixedNonce(Vec<u8>);

impl Rng for FixedNonce {
    fn fill(&mut self, out: &mut [u8]) {
        out.copy_from_slice(&self.0);
    }
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap()
}

/// The field lines, sorted: their order is free. `Host` is the transport's.
fn fields<'a>(lines: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<(String, String)> {
    let mut all: Vec<_> =
        lines.filter(|(n, _)| *n != "Host").map(|(n, v)| (n.to_ascii_lowercase(), v.to_string())).collect();
    all.sort();
    all
}

#[test]
fn the_client_builds_the_valid_requests() {
    let all = fixture_json("http-request-cases.json");
    let verifier = &all["verifier"];
    let seed: [u8; 32] = hex(text(&all, "testPrivateSeedHex")).try_into().unwrap();
    let key = Ed25519AuthorizationKey::from_seed(KeyId::parse(text(verifier, "keyID")).unwrap(), &seed);
    assert_eq!(key.public_key_base64url(), text(verifier, "publicKey"));
    let credential = Credential { member_id: MemberId::parse(text(verifier, "memberID")).unwrap(), signer: &key };
    let circle = CircleId::parse(text(verifier, "circleID")).unwrap();
    let now = verifier["now"].as_u64().unwrap();
    let client = CirclePostClient::new(DeliveryOrigin::parse(text(verifier, "origin")).unwrap());

    let requests = all["requests"].as_object().unwrap();
    assert_eq!(requests.keys().collect::<Vec<_>>(), ["admission", "append", "head", "rotation"]);
    for (name, wanted) in requests {
        let lines = || wanted["headers"].as_array().unwrap().iter().map(|l| (l[0].as_str().unwrap(), l[1].as_str().unwrap()));
        let field = |name: &str| lines().find(|(n, _)| *n == name).unwrap().1;
        // Token issuance carries no proof, so it draws no nonce.
        let mut rng = FixedNonce(if name == "admission" {
            Vec::new()
        } else {
            let nonce = field("Signature-Input").split("nonce=\"").nth(1).unwrap().split('"').next().unwrap();
            base64url::decode(nonce).unwrap()
        });
        let content = hex(text(wanted, "contentHex"));
        let target = text(wanted, "target");
        let call = match name.as_str() {
            "admission" => client.issue_admission_tokens(content.clone(), now, &mut rng),
            "append" => {
                let at_head = target.split("atHead=").nth(1).unwrap().parse().unwrap();
                let id = MessageId::parse(field("CirclePost-Message-ID")).unwrap();
                client.append(circle, at_head, id, content.clone(), credential, now, &mut rng)
            }
            "head" => client.head(circle, credential, None, now, &mut rng),
            _ => {
                let new_key = KeyId::parse(target.rsplit('/').next().unwrap()).unwrap();
                client.register_key_rotation(circle, new_key, content.clone(), credential, now, &mut rng)
            }
        };
        let request = call.unwrap().request;
        assert_eq!(request.method, text(wanted, "method"), "{name}");
        assert_eq!(request.target_uri, format!("{}{target}", text(verifier, "origin")), "{name}");
        assert_eq!(request.body.unwrap_or_default(), content, "{name}");
        let sent = request.headers.iter().map(|(n, v)| (n.as_str(), v.as_str()));
        assert_eq!(fields(sent), fields(lines()), "{name}");
    }
}
