use std::sync::Arc;

use circlepost_core::encoding::base64url;
use circlepost_core::model::{CircleStatus, FormationOutcome, FormationState};
use circlepost_core::CirclePostError;
use circlepost_mls::{CircleMlsError, DeliveryCircleStatus, DeliveryOperation, DeliveryOutcome, DeliveryRequest, DeliveryStep, FormationStatus};

use crate::admission::{AdmissionBinding, AdmissionWallet};
use crate::client::CirclePostClient;
use crate::engine::CircleEngine;
use crate::error::Error;
use crate::keys::MemberCredential;
use crate::FormationId;

/// How a run of the [`FormationDeliveryDriver`] ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormationDeliveryRun {
    /// The core has nothing to send: activated, ended, paused, or waiting for
    /// the other members. `reason` is the core's explanation.
    Idle { reason: String, status: Box<FormationStatus> },
    /// The next attempt is due at `not_before` (UTC Unix seconds), later than
    /// the run may wait. Run again then; the driver never sends early.
    Deferred { not_before: u64, status: Box<FormationStatus> },
}

impl FormationDeliveryRun {
    pub fn status(&self) -> &FormationStatus {
        match self {
            Self::Idle { status, .. } | Self::Deferred { status, .. } => status,
        }
    }
}

/// Provisions and activates a Circle (CP-FP-001 §6), or aborts it.
///
/// Which request is due, when, and what its answer means is decided by the
/// core. It records each request before the driver sends it, so a crash or a
/// dropped future never hides that a request may have been sent.
#[derive(Clone)]
pub struct FormationDeliveryDriver {
    engine: CircleEngine,
    client: CirclePostClient,
    credential: MemberCredential,
    max_wait: u64,
    admission: Option<Arc<AdmissionWallet>>,
}

impl FormationDeliveryDriver {
    /// `credential` holds the key this member bound in the formation.
    pub fn new(engine: CircleEngine, client: CirclePostClient, credential: MemberCredential) -> Self {
        FormationDeliveryDriver { engine, client, credential, max_wait: 60, admission: None }
    }

    /// Longest single wait in seconds before a run ends as
    /// [`FormationDeliveryRun::Deferred`]; 60 by default.
    pub fn max_wait(mut self, seconds: u64) -> Self {
        self.max_wait = seconds;
        self
    }

    /// Takes client admission tokens (CP-CA-001) from this wallet.
    pub fn admission(mut self, wallet: Arc<AdmissionWallet>) -> Self {
        self.admission = Some(wallet);
        self
    }

    /// Sends what is due until the core is idle or the next attempt is too
    /// far away.
    pub async fn run(&self, formation_id: &str) -> Result<FormationDeliveryRun, Error> {
        loop {
            // One request at a time, its answer included; waits are outside.
            let turn = self.engine.turn(format!("formation/{formation_id}")).await?;
            let (id, now, held) = (formation_id.to_string(), self.client.clock.now(), turn.clone());
            let step = self
                .engine
                .call(move |mls| {
                    let _turn = held;
                    mls.formation_delivery_step(id, now)
                })
                .await?;
            match step {
                DeliveryStep::Idle { reason } => {
                    let status = Box::new(self.engine.formation_status(formation_id).await?);
                    return Ok(FormationDeliveryRun::Idle { reason, status });
                }
                DeliveryStep::Wait { not_before } => {
                    drop(turn);
                    let wait = not_before.saturating_sub(self.client.clock.now());
                    if wait > self.max_wait {
                        let status = Box::new(self.engine.formation_status(formation_id).await?);
                        return Ok(FormationDeliveryRun::Deferred { not_before, status });
                    }
                    if wait > 0 {
                        self.client.clock.sleep(wait).await;
                    }
                }
                DeliveryStep::Send { request } => {
                    let dispatch = request.dispatch;
                    let outcome = self.send(request).await?;
                    let (id, now) = (formation_id.to_string(), self.client.clock.now());
                    self.engine
                        .call(move |mls| {
                            let _turn = turn;
                            mls.formation_delivery_outcome(id, dispatch, outcome, now)
                        })
                        .await?;
                }
            }
        }
    }

    /// Sends one request of the core. An error means that nothing was sent;
    /// the core still counts the request as possibly sent.
    async fn send(&self, request: DeliveryRequest) -> Result<DeliveryOutcome, Error> {
        let formation_id = FormationId::parse(&request.formation_id).map_err(|e| CircleMlsError::InvalidInput(e.to_string()))?;
        if request.member_id != self.credential.member_id.text() || request.key_id != self.credential.key.key_id().text() {
            return Err(Error::CredentialMismatch);
        }
        let binding = match request.operation {
            DeliveryOperation::Provision => Some(AdmissionBinding::Provision { formation_id }),
            DeliveryOperation::Activate => {
                Some(AdmissionBinding::Activation { formation_id, member_id: self.credential.member_id })
            }
            DeliveryOperation::Abort => None,
        };
        let bound = self.admission.as_deref().zip(binding).filter(|(wallet, binding)| {
            matches!(binding, AdmissionBinding::Provision { .. }) || wallet.required_for_activation()
        });
        let Some((wallet, binding)) = bound else {
            return Ok(self.exchange(&request, formation_id, None).await);
        };
        // The token stays bound to this request across retries (CP-CA-001).
        let mut token = wallet.token(&binding).await?;
        let mut retried = false;
        loop {
            let outcome = self.exchange(&request, formation_id, token.as_deref()).await;
            match &outcome {
                DeliveryOutcome::Status { .. } if token.is_some() => wallet.release(&binding).await?,
                // A definite refusal: nothing was created. Try once with a
                // fresh token; a second refusal goes to the core, which pauses.
                DeliveryOutcome::Problem { http_status: 403, code, .. } if code == "circlepost.admission_required" && token.is_some() => {
                    wallet.discard(&binding).await?;
                    if !retried {
                        retried = true;
                        token = wallet.token(&binding).await?;
                        continue;
                    }
                }
                _ => {}
            }
            return Ok(outcome);
        }
    }

    async fn exchange(&self, request: &DeliveryRequest, formation_id: FormationId, token: Option<&str>) -> DeliveryOutcome {
        let body = request.body.clone();
        let result = match request.operation {
            DeliveryOperation::Provision => self.client.provision_circle(formation_id, body, &self.credential, token).await,
            DeliveryOperation::Activate => self.client.confirm_activation(formation_id, body, &self.credential, token).await,
            DeliveryOperation::Abort => self.client.abort_formation(formation_id, body, &self.credential).await,
        };
        match result {
            Ok((http_status, status)) => DeliveryOutcome::Status { http_status, status: observed(status) },
            Err(CirclePostError::Problem { problem, retry_after_seconds }) => {
                DeliveryOutcome::Problem { http_status: problem.status, code: problem.code, retry_after: retry_after_seconds }
            }
            Err(e) => DeliveryOutcome::Unknown { reason: e.to_string() },
        }
    }
}

/// The status in the form the engine takes.
fn observed(s: CircleStatus) -> DeliveryCircleStatus {
    DeliveryCircleStatus {
        circle_id: s.circle_id.text(),
        formation_id: s.formation_id.text(),
        roster_commitment: base64url::encode(&s.roster_commitment),
        roster_size: s.roster_size.into(),
        confirmations_received: s.confirmations_received.into(),
        expires_at: s.expires_at,
        state: match s.state {
            FormationState::Pending => "pending",
            FormationState::Active => "active",
            FormationState::Closed => "closed",
        }
        .into(),
        formation_outcome: match s.formation_outcome {
            FormationOutcome::Pending => "pending",
            FormationOutcome::Activated => "activated",
            FormationOutcome::Aborted => "aborted",
            FormationOutcome::Expired => "expired",
        }
        .into(),
    }
}
