//! Core/Pull session of one Member in one active Circle (CP-0001 §6,
//! CP-AP-001 §9, CP-MLS-001, CP-CL-001, CP-KL-001), as a sans-I/O machine
//! (SDK-D18 §2).
//!
//! This is the port of the Swift `CircleSession` and the Kotlin session of
//! `circle-core`. The rules are the same:
//!
//! - Pull is authoritative: the own record counts as sent only once its
//!   exact echo is integrated from the log.
//! - A prepared record is never retargeted and never resent with different
//!   bytes, MessageID or atHead.
//! - `circlepost.message_id_expired` alone proves nothing. Together with an
//!   active head, read afterwards, that still equals the record's atHead it
//!   proves that the record was never accepted and releases it (CP-MLS-001 §9).
//! - A cancelled record is sent again only when that retry can no longer
//!   admit it, to learn its outcome.
//! - A durable leave intent suspends sends and key rotation.
//! - `circlepost.cursor_expired` with a floor beyond the next sequence is a
//!   retention gap and blocks the engine at its durable cursor (no skip).
//!
//! The driver starts a [`Command`] and gets a [`Step`]: a request to send, or
//! the finished [`Completion`]. It sends the request once and passes the
//! answer to [`Session::on_response`], which returns the next step. One
//! command runs at a time. Keys are passed with every call, so a signing key
//! can stay in a platform keystore.

use crate::client::{CirclePostClient, Credential, PreparedCall, Reply};
use crate::effect::RequestId;
use crate::encoding::{base64url, CircleId, Id16, KeyId, MessageId};
use crate::engine::{EngineError, PreparedRecord, SessionEngine};
use crate::http::{HttpRequest, HttpResponse, TransportFailure};
use crate::model::{LeaveReceipt, RotationState};
use crate::response::CirclePostError;
use crate::rng::Rng;

/// A cancelled record may be retried only with `created` at least this long
/// after its issuedAt (CP-MLS-001 §9): the first-admission window of 86400 s
/// plus the 60 s by which `created` may lie ahead of Delivery Service time.
const CANCELLED_RETRY_SECONDS: u64 = 86_460;

/// What the application asks the session to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Fetch every entry after the cursor up to the head observed by the
    /// Delivery Service and integrate them in order.
    Pull,
    /// Pull to the head, prepare one application record at that head and
    /// send it once.
    Send { plaintext: Vec<u8>, intent_ref: Option<String> },
    /// Pull to the head, prepare an empty-proposal self-update Commit and
    /// send it once.
    SelfUpdate,
    /// Send the unresolved prepared record again, exactly as prepared. A
    /// cancelled record is skipped until its first-admission window is over.
    ResumePending,
    /// Leave the Circle, closing it for every Member.
    Leave,
    /// Rotate this Member's authorization key in two phases. The caller must
    /// durably retain the new key before starting, and passes it as
    /// [`Keys::next`]. After a crash or unknown outcome, start again with
    /// the same retained key. `new_public_key` is its raw Ed25519 public key.
    RotateKey { new_public_key: [u8; 32] },
}

/// The authorization keys of this Member for one call.
#[derive(Clone, Copy)]
pub struct Keys<'a> {
    pub current: Credential<'a>,
    /// The retained new key of a rotation.
    pub next: Option<Credential<'a>>,
}

/// Outcome of one send attempt of a prepared record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    /// Stored at `sequence`, and the own echo has been integrated.
    Accepted { message_id: String, sequence: u64 },
    /// Another record took the slot, or the record's admission window ended
    /// without it being accepted. The record is void; prepare a new one for
    /// the same intent if wanted (never for a cancelled one).
    NotAccepted { message_id: String },
    /// The outcome is unknown (transport, 503, 429) or the echo is not yet
    /// integrated. The record stays pending; [`Command::ResumePending`]
    /// sends exactly the same record again.
    Pending { message_id: String, reason: String, retry_after: Option<u64> },
}

/// Result of one Pull to the head observed by the Delivery Service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullResult {
    pub integrated: u64,
    pub cursor: u64,
    pub head_at_read: u64,
    /// Set when processing stopped at a sticky block, a retention gap included.
    pub blocked: Option<String>,
    /// Set once the log reported closure.
    pub closed_at: Option<u64>,
}

/// Outcome of a Leave attempt (CP-CL-001).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeaveOutcome {
    /// The Circle is closed; the engine is closed at `receipt.final_head`.
    Left(LeaveReceipt),
    /// The outcome is unknown. The leave intent stays durable; start
    /// [`Command::Leave`] again with bounded backoff. Without a receipt its
    /// expiry is unknown, and no denial proves the departure (CP-CL-001 §5).
    Pending { reason: String, retry_after: Option<u64> },
}

/// What a finished command produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Completion {
    Pulled(PullResult),
    Sent(SendOutcome),
    /// [`Command::ResumePending`] found no record to send.
    NothingPending,
    Leave(LeaveOutcome),
    /// The rotation is confirmed: use the new key from now on.
    Rotated { new_key_id: KeyId },
}

/// Why a command failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    /// A pending record exists; resolve it first (resume or Pull).
    #[error("a prepared record is pending: {message_id}")]
    PendingRecord { message_id: String },
    /// The Delivery Service refused the record with a problem that is not a
    /// retryable or head-change outcome.
    #[error("refused: {http_status} {code}")]
    Refused { http_status: u16, code: String },
    /// The engine is blocked; no further records are processed or sent.
    #[error("blocked: {0}")]
    Blocked(String),
    /// The Circle is closed: no record can be stored any more.
    #[error("closed at {final_head:?}")]
    Closed { final_head: Option<u64> },
    /// A leave intent is durable: sends and key rotation stay suspended.
    #[error("leaving")]
    Leaving,
    /// The pending rotation to this key expired before confirmation. The old
    /// key stays active; the retained key is spent: rotate to a fresh key.
    #[error("rotation to {new_key_id} expired")]
    RotationExpired { new_key_id: KeyId },
    /// Another command is still waiting for its answer.
    #[error("another command is in progress")]
    Busy,
    /// [`Command::RotateKey`] without [`Keys::next`].
    #[error("no new key for the rotation")]
    MissingNewKey,
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error(transparent)]
    CirclePost(#[from] CirclePostError),
}

/// What the driver does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Send this request exactly once and pass the answer with the same id
    /// to [`Session::on_response`].
    Send { id: RequestId, request: HttpRequest },
    Done(Completion),
    /// An answer to a request that is not in flight (duplicate or stale).
    Ignored,
}

#[derive(Clone, Debug)]
enum Prepare {
    Application { plaintext: Vec<u8>, intent_ref: Option<String> },
    SelfUpdate,
}

/// What a finished Pull continues with.
#[derive(Clone, Debug)]
enum Then {
    Report,
    Prepare(Prepare),
    HeadChanged(PreparedRecord),
    /// Pull after `message_id_expired`: its snapshot was requested later.
    Expired(PreparedRecord),
    CircleClosed,
    Stored { record: PreparedRecord, sequence: u64 },
    /// Pull before Leave: its failure is ignored.
    Leave,
}

#[derive(Clone, Debug, Default)]
struct Pulling {
    integrated: u64,
    head_at_read: u64,
    closed_at: Option<u64>,
    /// The own record of [`Then::Expired`] was in the log after all.
    own_echo: Option<u64>,
}

#[derive(Clone, Debug)]
enum Waiting {
    Fetch { after: u64, pull: Pulling, then: Then },
    Append(PreparedRecord),
    Leave,
    Register,
    Confirm,
}

/// One Member's session for one Circle.
pub struct Session {
    client: CirclePostClient,
    circle_id: CircleId,
    next_id: u64,
    waiting: Option<(RequestId, PreparedCall, Waiting)>,
}

type Outcome = Result<Step, SessionError>;

impl Session {
    pub fn new(client: CirclePostClient, circle_id: CircleId) -> Self {
        Self { client, circle_id, next_id: 0, waiting: None }
    }

    pub fn circle_id(&self) -> CircleId {
        self.circle_id
    }

    /// Whether a command is waiting for an answer.
    pub fn in_progress(&self) -> bool {
        self.waiting.is_some()
    }

    /// Starts a command.
    pub fn start(&mut self, command: Command, engine: &mut dyn SessionEngine, keys: Keys<'_>, now: u64, rng: &mut dyn Rng) -> Outcome {
        if self.waiting.is_some() {
            return Err(SessionError::Busy);
        }
        match command {
            Command::Pull => self.pull(Pulling::default(), Then::Report, engine, keys, now, rng),
            Command::Send { plaintext, intent_ref } => {
                self.prepare_and_send(Prepare::Application { plaintext, intent_ref }, engine, keys, now, rng)
            }
            Command::SelfUpdate => self.prepare_and_send(Prepare::SelfUpdate, engine, keys, now, rng),
            Command::ResumePending => match engine.pending_record()? {
                Some(record) if !record.cancelled || past_cancelled_retry(&record, now)? => self.transmit(record, keys, now, rng),
                _ => Ok(Step::Done(Completion::NothingPending)),
            },
            Command::Leave => {
                engine.begin_leave()?;
                if engine.status()?.blocked.is_none() {
                    self.pull(Pulling::default(), Then::Leave, engine, keys, now, rng)
                } else {
                    self.send_leave(keys, now, rng)
                }
            }
            Command::RotateKey { new_public_key } => {
                let next = keys.next.ok_or(SessionError::MissingNewKey)?;
                let status = engine.status()?;
                if status.leaving {
                    return Err(SessionError::Leaving);
                }
                if status.closed {
                    return Err(SessionError::Closed { final_head: status.final_head });
                }
                let body = format!(r#"{{"algorithm":"ed25519","publicKey":"{}"}}"#, base64url::encode(&new_public_key));
                let call =
                    self.client.register_key_rotation(self.circle_id, next.signer.key_id(), body.into_bytes(), keys.current, now, rng)?;
                Ok(self.send(call, Waiting::Register))
            }
        }
    }

    /// Passes the answer to the request `id`.
    pub fn on_response(
        &mut self,
        id: RequestId,
        result: Result<HttpResponse, TransportFailure>,
        engine: &mut dyn SessionEngine,
        keys: Keys<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Outcome {
        match &self.waiting {
            Some((current, _, _)) if *current == id => {}
            _ => return Ok(Step::Ignored),
        }
        let (_, call, waiting) = self.waiting.take().expect("checked");
        let reply = call.complete(result);
        match waiting {
            Waiting::Fetch { after, pull, then } => self.on_page(after, pull, then, reply, engine, keys, now, rng),
            Waiting::Append(record) => self.on_append(record, reply, engine, keys, now, rng),
            Waiting::Leave => on_leave(reply, engine),
            Waiting::Register => self.on_register(reply, keys, now, rng),
            Waiting::Confirm => on_confirm(reply, keys),
        }
    }

    fn send(&mut self, call: PreparedCall, waiting: Waiting) -> Step {
        self.next_id += 1;
        let id = RequestId(self.next_id);
        let request = call.request.clone();
        self.waiting = Some((id, call, waiting));
        Step::Send { id, request }
    }

    // MARK: Pull

    fn pull(&mut self, pull: Pulling, then: Then, engine: &mut dyn SessionEngine, keys: Keys<'_>, now: u64, rng: &mut dyn Rng) -> Outcome {
        let status = engine.status()?;
        if let Some(blocked) = status.blocked {
            let result = PullResult { integrated: pull.integrated, cursor: status.cursor, head_at_read: pull.head_at_read, blocked: Some(blocked), closed_at: pull.closed_at };
            return self.pulled(result, pull.own_echo, then, engine, keys, now, rng);
        }
        // A drained closed Circle has nothing left to read; after the own
        // Leave the Delivery Service no longer serves this Member at all.
        if status.closed && status.final_head == Some(status.cursor) {
            let result = PullResult {
                integrated: pull.integrated,
                cursor: status.cursor,
                head_at_read: pull.head_at_read.max(status.cursor),
                blocked: None,
                closed_at: pull.closed_at,
            };
            return self.pulled(result, pull.own_echo, then, engine, keys, now, rng);
        }
        match self.client.fetch(self.circle_id, status.cursor, None, keys.current, now, rng) {
            Ok(call) => Ok(self.send(call, Waiting::Fetch { after: status.cursor, pull, then })),
            Err(e) => self.pull_failed(e, then, keys, now, rng),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_page(
        &mut self,
        after: u64,
        mut pull: Pulling,
        then: Then,
        reply: Result<Reply, CirclePostError>,
        engine: &mut dyn SessionEngine,
        keys: Keys<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Outcome {
        let page = match reply {
            Ok(Reply::Page(page)) => page,
            Ok(other) => return self.pull_failed(unexpected(&other), then, keys, now, rng),
            Err(CirclePostError::Problem { problem, retry_after_seconds }) if problem.is_cursor_expired() => {
                match problem.retention_floor {
                    Some(floor) if floor > after + 1 => {
                        engine.mark_gap(floor)?;
                        return self.pull(pull, then, engine, keys, now, rng);
                    }
                    _ => return self.pull_failed(CirclePostError::Problem { problem, retry_after_seconds }, then, keys, now, rng),
                }
            }
            Err(e) => return self.pull_failed(e, then, keys, now, rng),
        };
        pull.head_at_read = page.head_at_read;
        if page.state_at_read == crate::model::CircleState::Closed {
            pull.closed_at = page.closed_at;
            // Idempotent for the same final head; a different one is a
            // Delivery Service contradiction and surfaces as an engine error.
            engine.mark_closed(page.head_at_read)?;
        }
        for message in &page.messages {
            let entry = crate::engine::LogEntry {
                sequence: message.sequence,
                sender_member_id: message.sender_member_id.text(),
                message_id: message.message_id.text(),
                payload: message.payload.clone(),
            };
            if let Some(blocked) = engine.receive(entry)? {
                let result = PullResult {
                    integrated: pull.integrated,
                    cursor: engine.status()?.cursor,
                    head_at_read: pull.head_at_read,
                    blocked: Some(blocked),
                    closed_at: pull.closed_at,
                };
                return self.pulled(result, pull.own_echo, then, engine, keys, now, rng);
            }
            pull.integrated += 1;
            if matches!(&then, Then::Expired(record) if record.message_id == message.message_id.text()) {
                pull.own_echo = Some(message.sequence);
            }
        }
        if !page.has_more || page.messages.is_empty() {
            let result = PullResult {
                integrated: pull.integrated,
                cursor: engine.status()?.cursor,
                head_at_read: pull.head_at_read,
                blocked: None,
                closed_at: pull.closed_at,
            };
            return self.pulled(result, pull.own_echo, then, engine, keys, now, rng);
        }
        self.pull(pull, then, engine, keys, now, rng)
    }

    fn pull_failed(&mut self, error: CirclePostError, then: Then, keys: Keys<'_>, now: u64, rng: &mut dyn Rng) -> Outcome {
        match then {
            Then::Leave => self.send_leave(keys, now, rng),
            _ => Err(error.into()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pulled(&mut self, result: PullResult, own_echo: Option<u64>, then: Then, engine: &mut dyn SessionEngine, keys: Keys<'_>, now: u64, rng: &mut dyn Rng) -> Outcome {
        if let Then::Report = then {
            return Ok(Step::Done(Completion::Pulled(result)));
        }
        if let Then::Leave = then {
            return self.send_leave(keys, now, rng);
        }
        if let Some(blocked) = result.blocked {
            return Err(SessionError::Blocked(blocked));
        }
        match then {
            Then::Report | Then::Leave => unreachable!("handled above"),
            Then::Prepare(prepare) => {
                let status = engine.status()?;
                if status.closed {
                    return Err(SessionError::Closed { final_head: status.final_head });
                }
                let message_id = MessageId::new(now, Id16::random(rng)).map_err(|e| SessionError::Engine(EngineError::InvalidInput(e.to_string())))?;
                let message_id = message_id.text();
                let record = match prepare {
                    Prepare::Application { plaintext, intent_ref } => {
                        engine.prepare_application(result.cursor, &message_id, &plaintext, intent_ref.as_deref())?
                    }
                    Prepare::SelfUpdate => engine.prepare_self_update(result.cursor, &message_id)?,
                };
                self.transmit(record, keys, now, rng)
            }
            Then::HeadChanged(record) => {
                if engine.pending_record()?.is_some_and(|p| p.message_id == record.message_id) {
                    return Ok(Step::Done(Completion::Sent(SendOutcome::Pending {
                        message_id: record.message_id,
                        reason: "head changed; awaiting the log".into(),
                        retry_after: None,
                    })));
                }
                Ok(Step::Done(Completion::Sent(SendOutcome::NotAccepted { message_id: record.message_id })))
            }
            Then::Expired(record) => {
                let status = engine.status()?;
                if status.closed {
                    return Err(SessionError::Closed { final_head: status.final_head });
                }
                let message_id = record.message_id;
                if let Some(sequence) = own_echo {
                    return Ok(Step::Done(Completion::Sent(SendOutcome::Accepted { message_id, sequence })));
                }
                let pending = status.pending.is_some_and(|p| p.message_id == message_id);
                // Beyond atHead only a verified record in the slot decides,
                // which the Pull has then already integrated.
                let released = !pending
                    || (result.head_at_read == record.at_head && status.cursor == record.at_head && engine.release_expired(&message_id)?);
                Ok(Step::Done(Completion::Sent(if released {
                    SendOutcome::NotAccepted { message_id }
                } else {
                    SendOutcome::Pending { message_id, reason: "circlepost.message_id_expired".into(), retry_after: None }
                })))
            }
            Then::CircleClosed => Err(SessionError::Closed { final_head: engine.status()?.final_head }),
            Then::Stored { record, sequence } => {
                if engine.pending_record()?.is_some() {
                    return Ok(Step::Done(Completion::Sent(SendOutcome::Pending {
                        message_id: record.message_id,
                        reason: "own echo not yet integrated".into(),
                        retry_after: None,
                    })));
                }
                Ok(Step::Done(Completion::Sent(SendOutcome::Accepted { message_id: record.message_id, sequence })))
            }
        }
    }

    // MARK: Send

    fn prepare_and_send(&mut self, prepare: Prepare, engine: &mut dyn SessionEngine, keys: Keys<'_>, now: u64, rng: &mut dyn Rng) -> Outcome {
        let status = engine.status()?;
        if status.leaving {
            return Err(SessionError::Leaving);
        }
        if let Some(pending) = status.pending {
            return Err(SessionError::PendingRecord { message_id: pending.message_id });
        }
        self.pull(Pulling::default(), Then::Prepare(prepare), engine, keys, now, rng)
    }

    fn transmit(&mut self, record: PreparedRecord, keys: Keys<'_>, now: u64, rng: &mut dyn Rng) -> Outcome {
        let message_id = MessageId::parse(&record.message_id).map_err(|e| SessionError::Engine(EngineError::InvalidInput(e.to_string())))?;
        let call = self.client.append(self.circle_id, record.at_head, message_id, record.bytes.clone(), keys.current, now, rng)?;
        Ok(self.send(call, Waiting::Append(record)))
    }

    fn on_append(
        &mut self,
        record: PreparedRecord,
        reply: Result<Reply, CirclePostError>,
        engine: &mut dyn SessionEngine,
        keys: Keys<'_>,
        now: u64,
        rng: &mut dyn Rng,
    ) -> Outcome {
        match reply {
            Ok(Reply::Appended { receipt, .. }) => {
                engine.record_receipt(&record.message_id, receipt.sequence, &receipt.payload_sha256)?;
                // Stored. Only the integrated own echo makes it final.
                let sequence = receipt.sequence;
                self.pull(Pulling::default(), Then::Stored { record, sequence }, engine, keys, now, rng)
            }
            Ok(other) => Err(unexpected(&other).into()),
            Err(CirclePostError::Problem { problem, retry_after_seconds }) => match (problem.status, problem.code.as_str()) {
                // The slot is taken. Pull integrates the winner, which
                // resolves the own record as not accepted.
                (409, "circlepost.head_changed") => self.pull(Pulling::default(), Then::HeadChanged(record), engine, keys, now, rng),
                (503, _) | (429, "circlepost.rate_limited") => Ok(Step::Done(Completion::Sent(SendOutcome::Pending {
                    message_id: record.message_id,
                    reason: problem.code.clone(),
                    retry_after: retry_after_seconds,
                }))),
                // Never admitted from here on; only an unchanged head read
                // after this answer proves that it was not accepted before.
                (410, "circlepost.message_id_expired") => self.pull(Pulling::default(), Then::Expired(record), engine, keys, now, rng),
                // Closed before this record was stored: Pull drains to the
                // final head; the record can never be accepted.
                (410, "circlepost.circle_closed") => self.pull(Pulling::default(), Then::CircleClosed, engine, keys, now, rng),
                _ => Err(SessionError::Refused { http_status: problem.status, code: problem.code.clone() }),
            },
            Err(e) if e.outcome_unknown() => Ok(Step::Done(Completion::Sent(SendOutcome::Pending {
                message_id: record.message_id,
                reason: e.to_string(),
                retry_after: None,
            }))),
            Err(e) => Err(e.into()),
        }
    }

    // MARK: Leave

    fn send_leave(&mut self, keys: Keys<'_>, now: u64, rng: &mut dyn Rng) -> Outcome {
        let call = self.client.leave(self.circle_id, keys.current, now, rng)?;
        Ok(self.send(call, Waiting::Leave))
    }

    // MARK: Rotation

    fn on_register(&mut self, reply: Result<Reply, CirclePostError>, keys: Keys<'_>, now: u64, rng: &mut dyn Rng) -> Outcome {
        let next = keys.next.ok_or(SessionError::MissingNewKey)?;
        match reply {
            Ok(Reply::Rotation(pending)) => {
                if pending.old_key_id != keys.current.signer.key_id() {
                    return Err(CirclePostError::InconsistentResponse("rotation of another key".into()).into());
                }
            }
            Ok(other) => return Err(unexpected(&other).into()),
            // An earlier attempt may already have confirmed: the old key is
            // then retired, and confirming with the new key replays the
            // confirmed status (CP-KL-001 confirmed retry). A conflict for a
            // retained key means it is already known to the Delivery
            // Service: the confirmation tells whether it is confirmed or
            // expired.
            Err(CirclePostError::Problem { problem, .. })
                if problem.code == "circlepost.authorization_key_inactive"
                    || problem.code == "circlepost.authorization_key_rotation_conflict" => {}
            Err(e) => return Err(e.into()),
        }
        let call = self.client.confirm_key_rotation(self.circle_id, next, now, rng)?;
        Ok(self.send(call, Waiting::Confirm))
    }
}

/// Whether a retry signed at `now` can no longer admit a cancelled record.
fn past_cancelled_retry(record: &PreparedRecord, now: u64) -> Result<bool, SessionError> {
    let id = MessageId::parse(&record.message_id).map_err(|e| SessionError::Engine(EngineError::InvalidInput(e.to_string())))?;
    Ok(now >= id.issued_at.saturating_add(CANCELLED_RETRY_SECONDS))
}

fn on_leave(reply: Result<Reply, CirclePostError>, engine: &mut dyn SessionEngine) -> Outcome {
    match reply {
        Ok(Reply::Left(receipt)) => {
            engine.mark_closed(receipt.final_head)?;
            Ok(Step::Done(Completion::Leave(LeaveOutcome::Left(receipt))))
        }
        Ok(other) => Err(unexpected(&other).into()),
        Err(CirclePostError::Problem { problem, retry_after_seconds })
            if problem.status == 503 || problem.code == "circlepost.rate_limited" =>
        {
            Ok(Step::Done(Completion::Leave(LeaveOutcome::Pending { reason: problem.code.clone(), retry_after: retry_after_seconds })))
        }
        Err(e) if e.outcome_unknown() => Ok(Step::Done(Completion::Leave(LeaveOutcome::Pending { reason: e.to_string(), retry_after: None }))),
        Err(e) => Err(e.into()),
    }
}

fn on_confirm(reply: Result<Reply, CirclePostError>, keys: Keys<'_>) -> Outcome {
    let next = keys.next.ok_or(SessionError::MissingNewKey)?;
    match reply {
        Ok(Reply::Rotation(status)) if status.state == RotationState::Confirmed => {
            Ok(Step::Done(Completion::Rotated { new_key_id: status.new_key_id }))
        }
        Ok(Reply::Rotation(status)) => {
            Err(CirclePostError::InconsistentResponse(format!("rotation not confirmed: {:?}", status.state)).into())
        }
        Ok(other) => Err(unexpected(&other).into()),
        Err(CirclePostError::Problem { problem, .. }) if problem.code == "circlepost.authorization_key_rotation_expired" => {
            Err(SessionError::RotationExpired { new_key_id: next.signer.key_id() })
        }
        Err(e) => Err(e.into()),
    }
}

fn unexpected(reply: &Reply) -> CirclePostError {
    CirclePostError::InconsistentResponse(format!("unexpected reply {reply:?}"))
}
