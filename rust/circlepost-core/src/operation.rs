//! The CirclePost V1 operations (CP-0001 Appendix A, OpenAPI
//! `circlepost-v1.json`): method, canonical target, content and contract.
//! Formation operations are addressed by the client-chosen FormationID,
//! every other protected operation by the provider-assigned CircleID.

use crate::contract::{OperationContract, WireContract};
use crate::encoding::{decimal, CanonicalTarget, CircleId, EncodingError, FormationId, Id16, KeyId, MemberId, MessageId};

/// HTTP request content kinds used by CirclePost V1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestContent {
    None,
    Json(Vec<u8>),
    OctetStream(Vec<u8>),
}

impl RequestContent {
    pub fn media_type(&self) -> Option<&'static str> {
        match self {
            RequestContent::None => None,
            RequestContent::Json(_) => Some("application/json"),
            RequestContent::OctetStream(_) => Some("application/octet-stream"),
        }
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            RequestContent::None => None,
            RequestContent::Json(b) | RequestContent::OctetStream(b) => Some(b),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    GetCapabilities,
    ProvisionCircle { formation_id: FormationId, body: Vec<u8> },
    ConfirmCircleActivation { formation_id: FormationId, body: Vec<u8> },
    GetCircleHead { circle_id: CircleId },
    AppendMessage { circle_id: CircleId, at_head: u64, message_id: MessageId, payload: Vec<u8> },
    FetchMessages { circle_id: CircleId, after: u64, limit: Option<u64> },
    LeaveCircle { circle_id: CircleId },
    RegisterPushSubscription { circle_id: CircleId, subscription_id: Id16, body: Vec<u8> },
    UnregisterPushSubscription { circle_id: CircleId, subscription_id: Id16 },
    RegisterAuthorizationKeyRotation { circle_id: CircleId, member_id: MemberId, new_key_id: KeyId, body: Vec<u8> },
    ConfirmAuthorizationKeyRotation { circle_id: CircleId, member_id: MemberId, new_key_id: KeyId },
    AbortCircleFormation { formation_id: FormationId, body: Vec<u8> },
    /// Optional CP-CA-001 token issuance: public, JSON body.
    IssueAdmissionTokens { body: Vec<u8> },
}

impl Operation {
    pub fn method(&self) -> &'static str {
        use Operation::*;
        match self {
            GetCapabilities | GetCircleHead { .. } | FetchMessages { .. } => "GET",
            ProvisionCircle { .. } | RegisterPushSubscription { .. } | RegisterAuthorizationKeyRotation { .. } => "PUT",
            UnregisterPushSubscription { .. } => "DELETE",
            ConfirmCircleActivation { .. }
            | AppendMessage { .. }
            | LeaveCircle { .. }
            | ConfirmAuthorizationKeyRotation { .. }
            | AbortCircleFormation { .. }
            | IssueAdmissionTokens { .. } => "POST",
        }
    }

    /// OpenAPI operationId, the key into the wire contract.
    pub fn operation_id(&self) -> &'static str {
        use Operation::*;
        match self {
            GetCapabilities => "getCapabilities",
            ProvisionCircle { .. } => "provisionCircle",
            ConfirmCircleActivation { .. } => "confirmCircleActivation",
            GetCircleHead { .. } => "getCircleHead",
            AppendMessage { .. } => "appendMessage",
            FetchMessages { .. } => "fetchMessages",
            LeaveCircle { .. } => "leaveCircle",
            RegisterPushSubscription { .. } => "registerPushSubscription",
            UnregisterPushSubscription { .. } => "unregisterPushSubscription",
            RegisterAuthorizationKeyRotation { .. } => "registerAuthorizationKeyRotation",
            ConfirmAuthorizationKeyRotation { .. } => "confirmAuthorizationKeyRotation",
            AbortCircleFormation { .. } => "abortCircleFormation",
            IssueAdmissionTokens { .. } => "issueAdmissionTokens",
        }
    }

    pub fn contract(&self) -> &'static OperationContract {
        WireContract::get().operation(self.operation_id())
    }

    /// Whether a lost response leaves the delivery-side effect unknown.
    pub fn is_mutating(&self) -> bool {
        !matches!(self, Operation::GetCapabilities | Operation::GetCircleHead { .. } | Operation::FetchMessages { .. })
    }

    /// Discovery and CP-CA-001 issuance carry no CirclePost proof.
    pub fn is_protected(&self) -> bool {
        !matches!(self, Operation::GetCapabilities | Operation::IssueAdmissionTokens { .. })
    }

    /// Whether a CP-CA-001 admission token may accompany the request.
    pub fn accepts_admission_token(&self) -> bool {
        matches!(self, Operation::ProvisionCircle { .. } | Operation::ConfirmCircleActivation { .. })
    }

    pub fn target(&self) -> Result<CanonicalTarget, EncodingError> {
        use Operation::*;
        let circle = |id: &CircleId, rest: &str| format!("/v1/circles/{}{}", id.text(), rest);
        let formation = |id: &FormationId, rest: &str| format!("/v1/formations/{}{}", id.text(), rest);
        match self {
            GetCapabilities => CanonicalTarget::new("/v1/capabilities", None),
            ProvisionCircle { formation_id, .. } => CanonicalTarget::new(&formation(formation_id, ""), None),
            ConfirmCircleActivation { formation_id, .. } => {
                CanonicalTarget::new(&formation(formation_id, "/activation"), None)
            }
            GetCircleHead { circle_id } => CanonicalTarget::new(&circle(circle_id, "/head"), None),
            AppendMessage { circle_id, at_head, .. } => CanonicalTarget::new(
                &circle(circle_id, "/messages"),
                Some(&format!("atHead={}", decimal::format(*at_head))),
            ),
            FetchMessages { circle_id, after, limit } => {
                let mut query = format!("after={}", decimal::format(*after));
                if let Some(limit) = limit {
                    if *limit == 0 {
                        return Err(EncodingError::InvalidDecimal("limit 0".into()));
                    }
                    query += &format!("&limit={}", decimal::format(*limit));
                }
                CanonicalTarget::new(&circle(circle_id, "/messages"), Some(&query))
            }
            LeaveCircle { circle_id } => CanonicalTarget::new(&circle(circle_id, "/leave"), None),
            RegisterPushSubscription { circle_id, subscription_id, .. }
            | UnregisterPushSubscription { circle_id, subscription_id } => CanonicalTarget::new(
                &circle(circle_id, &format!("/push-subscriptions/{}", subscription_id.text())),
                None,
            ),
            RegisterAuthorizationKeyRotation { circle_id, member_id, new_key_id, .. } => CanonicalTarget::new(
                &circle(
                    circle_id,
                    &format!("/members/{}/authorization-key-rotations/{}", member_id.text(), new_key_id.text()),
                ),
                None,
            ),
            ConfirmAuthorizationKeyRotation { circle_id, member_id, new_key_id } => CanonicalTarget::new(
                &circle(
                    circle_id,
                    &format!("/members/{}/authorization-key-rotations/{}/confirm", member_id.text(), new_key_id.text()),
                ),
                None,
            ),
            AbortCircleFormation { formation_id, .. } => {
                CanonicalTarget::new(&formation(formation_id, "/formation-abort"), None)
            }
            IssueAdmissionTokens { .. } => CanonicalTarget::new("/v1/admission/tokens", None),
        }
    }

    pub fn content(&self) -> RequestContent {
        use Operation::*;
        match self {
            ProvisionCircle { body, .. }
            | ConfirmCircleActivation { body, .. }
            | RegisterPushSubscription { body, .. }
            | RegisterAuthorizationKeyRotation { body, .. }
            | AbortCircleFormation { body, .. }
            | IssueAdmissionTokens { body } => RequestContent::Json(body.clone()),
            AppendMessage { payload, .. } => RequestContent::OctetStream(payload.clone()),
            _ => RequestContent::None,
        }
    }

    pub fn message_id(&self) -> Option<&MessageId> {
        match self {
            Operation::AppendMessage { message_id, .. } => Some(message_id),
            _ => None,
        }
    }

    /// The byte bound for this operation's response bodies.
    pub fn response_limit(&self) -> usize {
        let c = WireContract::get();
        if matches!(self, Operation::FetchMessages { .. }) {
            c.max_page_response_bytes
        } else {
            c.max_other_response_bytes
        }
    }
}
