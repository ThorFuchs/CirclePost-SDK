//! Client admission (CP-CA-001, proposed): the wallet and the driver against
//! an issuer in memory with the RFC 9578 test key. Evidence for this crate's
//! own logic only; no conformance claim.

mod common;

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use blind_rsa_signatures::{Deterministic, SecretKey, Sha384, PSS};
use circlepost::core::encoding::base64url;
use circlepost::core::model::{ClientAdmissionCapability, IssuerKey};
use circlepost::core::rng::OsRng;
use circlepost::mls::admission_verify_token;
use circlepost::{
    AdmissionBinding, AdmissionError, AdmissionWallet, BoxFuture, CirclePostClient, Clock, EnrollmentTokenAttester, Error,
    FormationDeliveryDriver, FormationId, HttpRequest, HttpResponse, MemberId, SystemClock, Transport, TransportFailure,
};
use common::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const ENROLLMENT: [u8; 32] = [0x5A; 32];

#[derive(Default)]
struct Issuer {
    /// Answers to the next issuance requests.
    issuance: Vec<HttpResponse>,
    /// Answers 503 to this many provisions with a good token.
    unavailable: usize,
    /// Refuses this many provisions whatever their token.
    refuse: usize,
    requests: usize,
    /// The token of each provision.
    provisions: Vec<Option<String>>,
    spent: HashSet<String>,
}

/// The issuer and the check of its tokens in front of a [`FakeProvider`].
#[derive(Clone, Default)]
struct Front {
    issuer: Arc<Mutex<Issuer>>,
    provider: FakeProvider,
}

fn spki() -> Vec<u8> {
    let hex = include_str!("../../../kotlin/circlepost/src/test/resources/admission/admission-rfc9578-issuer-spki.hex").trim();
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
}

fn capability(attester: &str) -> ClientAdmissionCapability {
    ClientAdmissionCapability {
        required: vec!["provision".into()],
        attesters: BTreeSet::from([attester.to_string()]),
        issuer_keys: vec![IssuerKey { token_key_id: Sha256::digest(spki()).into(), public_key: spki(), not_after: 4_102_444_800 }],
        max_tokens_per_request: 3,
        tokens_per_credential_per_day: 100,
        requests_per_minute: 10,
        new_circles_per_hour: 10,
    }
}

impl Front {
    fn issuer(&self) -> std::sync::MutexGuard<'_, Issuer> {
        self.issuer.lock().unwrap()
    }

    fn issue(&self, request: &HttpRequest) -> HttpResponse {
        let mut issuer = self.issuer();
        issuer.requests += 1;
        assert_eq!(request.header("Signature"), None, "issuance names no member");
        if !issuer.issuance.is_empty() {
            return issuer.issuance.remove(0);
        }
        let body: Value = serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
        if body["evidence"]["token"] != json!(base64url::encode(&ENROLLMENT)) {
            return problem(403, "circlepost.admission_rejected");
        }
        assert_eq!(body["attester"], "enrollment-token");
        let pem = include_str!("../../../kotlin/circlepost/src/test/resources/admission/admission-rfc9578-issuer.pem");
        let key = SecretKey::<Sha384, PSS, Deterministic>::from_pem(pem).unwrap();
        let sign = |m: &Value| base64url::encode(&key.blind_sign(base64url::decode(m.as_str().unwrap()).unwrap()).unwrap().0);
        let signatures: Vec<_> = body["blindedMessages"].as_array().unwrap().iter().map(sign).collect();
        json_response(200, json!({"tokenKeyID": body["tokenKeyID"], "blindSignatures": signatures}))
    }

    fn admits(&self, request: &HttpRequest) -> Result<(), HttpResponse> {
        let mut issuer = self.issuer();
        let token = request.header("CirclePost-Admission-Token").map(str::to_string);
        issuer.provisions.push(token.clone());
        let refused = || Err(problem(403, "circlepost.admission_required"));
        if issuer.refuse > 0 {
            issuer.refuse -= 1;
            return refused();
        }
        let Some(token) = token else { return refused() };
        let valid = admission_verify_token(spki(), "delivery.example".into(), base64url::decode(&token).unwrap()).is_ok();
        if !valid || issuer.spent.contains(&token) {
            return refused();
        }
        if issuer.unavailable > 0 {
            issuer.unavailable -= 1;
            return Err(problem_with(503, "circlepost.delivery_service_unavailable", &[("Retry-After", "3")], json!({})));
        }
        issuer.spent.insert(token);
        Ok(())
    }
}

impl Transport for Front {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<HttpResponse, TransportFailure>> {
        Box::pin(async {
            if request.target_uri.ends_with("/v1/admission/tokens") {
                return Ok(self.issue(request));
            }
            if request.method == "PUT" {
                if let Err(refusal) = self.admits(request) {
                    return Ok(refusal);
                }
            }
            self.provider.send(request).await
        })
    }
}

fn client(front: &Front, clock: &ManualClock) -> CirclePostClient {
    CirclePostClient::with_clock(origin(), front.clone(), clock.clone())
}

fn wallet(front: &Front, clock: &ManualClock, profile: &Path) -> AdmissionWallet {
    let attester = Box::new(EnrollmentTokenAttester::new(ENROLLMENT));
    AdmissionWallet::new(profile, client(front, clock), capability("enrollment-token"), vec![attester]).unwrap()
}

fn provision() -> AdmissionBinding {
    AdmissionBinding::Provision { formation_id: FormationId::random(&mut OsRng) }
}

#[tokio::test]
async fn tokens_are_refilled_bound_and_kept_per_profile() {
    let (front, clock, dir) = (Front::default(), ManualClock::at(1_800_000_000), tempfile::tempdir().unwrap());
    let home = dir.path().join("a");
    let w = wallet(&front, &clock, &home);
    w.prepare().await.unwrap();
    w.prepare().await.unwrap();
    assert_eq!((w.available().await.unwrap(), front.issuer().requests), (3, 1), "no refill while two are left");

    let formation_id = FormationId::random(&mut OsRng);
    let (f1, f2) = (AdmissionBinding::Provision { formation_id }, provision());
    let first = w.token(&f1).await.unwrap().unwrap();
    assert_eq!(w.token(&f1).await.unwrap().as_ref(), Some(&first), "a retry gets the same token");
    admission_verify_token(spki(), "delivery.example".into(), base64url::decode(&first).unwrap()).unwrap();

    // A new wallet on the same directory knows the binding.
    let again = wallet(&front, &clock, &home);
    assert_eq!(again.token(&f1).await.unwrap().as_ref(), Some(&first));
    assert_eq!(again.available().await.unwrap(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = std::fs::metadata(home.join("admission-delivery.example.json")).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
    }

    again.release(&f1).await.unwrap();
    assert_eq!(again.token(&f1).await.unwrap(), None, "an admitted provision needs no token");
    let second = again.token(&f2).await.unwrap().unwrap();
    assert_ne!(first, second);
    again.forget(formation_id).await.unwrap();
    let activation = AdmissionBinding::Activation { formation_id, member_id: MemberId::random(&mut OsRng) };
    assert_ne!(again.token(&activation).await.unwrap().unwrap(), second);

    assert_eq!(wallet(&front, &clock, &dir.path().join("b")).available().await.unwrap(), 0, "profiles share nothing");
}

#[tokio::test]
async fn a_rate_limit_is_kept_and_foreign_attesters_are_unavailable() {
    let (front, clock, dir) = (Front::default(), ManualClock::at(1_800_000_000), tempfile::tempdir().unwrap());
    let w = wallet(&front, &clock, dir.path());
    front.issuer().issuance.push(problem_with(429, "circlepost.rate_limited", &[("Retry-After", "40")], json!({})));
    let limited = Err(Error::Admission(AdmissionError::RateLimited { not_before: 1_800_000_040 }));
    let f1 = provision();
    assert_eq!(w.token(&f1).await, limited);
    assert_eq!(w.prepare().await, limited.map(|_: Option<String>| ()));
    assert_eq!(front.issuer().requests, 1, "no request before Retry-After");
    clock.0.fetch_add(40, Ordering::SeqCst);
    assert!(w.token(&f1).await.unwrap().is_some());

    let attester = Box::new(EnrollmentTokenAttester::new(ENROLLMENT));
    let foreign = AdmissionWallet::new(dir.path(), client(&front, &clock), capability("apple-app-attest"), vec![attester]);
    assert_eq!(foreign.err(), Some(AdmissionError::Unavailable));
    assert_eq!(EnrollmentTokenAttester::from_base64url("short").err(), Some(AdmissionError::InvalidEnrollmentToken));
    let pasted = EnrollmentTokenAttester::from_base64url(&format!(" {}\n", base64url::encode(&ENROLLMENT))).unwrap();
    assert_eq!(format!("{pasted:?}"), "EnrollmentTokenAttester(<redacted>)");
}

#[tokio::test]
async fn a_wrong_issuance_gives_no_tokens() {
    let (front, clock, dir) = (Front::default(), ManualClock::at(1_800_000_000), tempfile::tempdir().unwrap());
    let w = wallet(&front, &clock, dir.path());
    let key_id = base64url::encode(&Sha256::digest(spki()));
    let signature = base64url::encode(&[1; 256]);
    let answer = |n| json_response(200, json!({"tokenKeyID": key_id, "blindSignatures": vec![signature.clone(); n]}));
    front.issuer().issuance.extend([answer(2), answer(3)]);
    for _ in 0..2 {
        assert!(matches!(w.prepare().await, Err(Error::Admission(AdmissionError::InvalidIssuance(_)))));
        assert_eq!(w.available().await.unwrap(), 0);
    }
}

/// Runs the creator's provision and returns the tokens the provider saw.
async fn provisions(prepare: impl FnOnce(&mut Issuer)) -> (Vec<Option<String>>, circlepost::FormationDeliveryRun, usize) {
    let (front, clock, dir) = (Front::default(), ManualClock::at(SystemClock.now()), tempfile::tempdir().unwrap());
    prepare(&mut front.issuer());
    let members = form_offline(FAKE_ORIGIN, &["Anna", "Eva"], dir.path());
    let w = Arc::new(wallet(&front, &clock, &dir.path().join("profile")));
    let driver = FormationDeliveryDriver::new(members[0].engine.clone(), client(&front, &clock), members[0].credential.clone());
    let until = clock.now() + 30;
    let driver = driver.max_wait(20).admission(w.clone());
    let mut run = driver.run(&members[0].formation_id).await.unwrap();
    while clock.now() < until && matches!(run, circlepost::FormationDeliveryRun::Deferred { .. }) {
        clock.0.fetch_add(10, Ordering::SeqCst);
        run = driver.run(&members[0].formation_id).await.unwrap();
    }
    let tokens = front.issuer().provisions.clone();
    (tokens, run, w.available().await.unwrap())
}

#[tokio::test]
async fn a_retry_carries_the_same_token() {
    let (tokens, run, available) = provisions(|issuer| issuer.unavailable = 1).await;
    assert_eq!(tokens.len(), 2);
    assert!(tokens[0].is_some() && tokens[0] == tokens[1]);
    assert!(run.status().circle_id.is_some());
    assert_eq!(available, 2);
}

#[tokio::test]
async fn a_refused_token_is_replaced_once() {
    let (tokens, run, _) = provisions(|issuer| issuer.refuse = 1).await;
    assert_eq!(tokens.len(), 2);
    assert!(tokens[1].is_some() && tokens[0] != tokens[1]);
    assert!(run.status().circle_id.is_some());

    // The second refusal reaches the core, which pauses.
    let (tokens, run, _) = provisions(|issuer| issuer.refuse = 2).await;
    assert_eq!(tokens.len(), 2);
    assert_eq!(run.status().circle_id, None);
    assert!(run.status().delivery.as_ref().unwrap().paused.is_some());
}
