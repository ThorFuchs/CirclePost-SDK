//! The CirclePost wire contract: request and response inventory of every
//! operation (CP-0001 G.4), read from a byte-exact copy of CirclePost-Spec
//! `conformance/wire-contract.json` embedded at build time.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Byte-exact copy of CirclePost-Spec `conformance/wire-contract.json`.
pub const WIRE_CONTRACT_JSON: &str = include_str!("../contract/wire-contract.json");
/// SHA-256 of [`WIRE_CONTRACT_JSON`], checked by the tests.
pub const WIRE_CONTRACT_SHA256: &str = "ed5fa647e95739d7aab523a49805f464be9bea68eeb63a182ed026440e6f6a45";

/// Allowed origin-generated response for one status of one operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseContract {
    pub media: Option<String>,
    pub schema: Option<String>,
    pub codes: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationContract {
    pub id: String,
    pub method: String,
    pub path: String,
    pub request_media: Option<String>,
    pub responses: BTreeMap<u16, ResponseContract>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireContract {
    pub edition: String,
    pub max_page_response_bytes: usize,
    pub max_other_response_bytes: usize,
    pub max_response_header_bytes: usize,
    pub required_core_features: Vec<String>,
    pub operations: BTreeMap<String, OperationContract>,
}

impl WireContract {
    /// The embedded contract, parsed once.
    pub fn get() -> &'static WireContract {
        static CONTRACT: OnceLock<WireContract> = OnceLock::new();
        CONTRACT.get_or_init(|| WireContract::parse(WIRE_CONTRACT_JSON).expect("embedded wire contract is valid"))
    }

    pub fn operation(&self, id: &str) -> &OperationContract {
        &self.operations[id]
    }

    fn parse(text: &str) -> Result<WireContract, String> {
        let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let s = |v: &serde_json::Value, k: &str| v[k].as_str().map(str::to_string).ok_or(k.to_string());
        let n = |k: &str| v[k].as_u64().map(|x| x as usize).ok_or(k.to_string());
        let opt = |v: &serde_json::Value| v.as_str().map(str::to_string);
        if v["schemaVersion"].as_u64() != Some(1) {
            return Err("schemaVersion".into());
        }
        let mut operations = BTreeMap::new();
        for op in v["operations"].as_array().ok_or("operations")? {
            let mut responses = BTreeMap::new();
            for (status, r) in op["responses"].as_object().ok_or("responses")? {
                let codes = r["codes"]
                    .as_array()
                    .ok_or("codes")?
                    .iter()
                    .map(|c| c.as_str().map(str::to_string).ok_or("code"))
                    .collect::<Result<_, _>>()?;
                responses.insert(
                    status.parse::<u16>().map_err(|e| e.to_string())?,
                    ResponseContract { media: opt(&r["media"]), schema: opt(&r["schema"]), codes },
                );
            }
            let id = s(op, "id")?;
            operations.insert(
                id.clone(),
                OperationContract {
                    id,
                    method: s(op, "method")?,
                    path: s(op, "path")?,
                    request_media: opt(&op["request"]["media"]),
                    responses,
                },
            );
        }
        Ok(WireContract {
            edition: s(&v, "edition")?,
            max_page_response_bytes: n("maxPageResponseBytes")?,
            max_other_response_bytes: n("maxOtherResponseBytes")?,
            max_response_header_bytes: n("maxResponseHeaderBytes")?,
            required_core_features: v["requiredCoreFeatures"]
                .as_array()
                .ok_or("requiredCoreFeatures")?
                .iter()
                .map(|f| f.as_str().map(str::to_string).ok_or("feature"))
                .collect::<Result<_, _>>()?,
            operations,
        })
    }
}
