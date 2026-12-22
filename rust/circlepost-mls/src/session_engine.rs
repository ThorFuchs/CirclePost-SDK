//! `circlepost-core`'s session machine over this engine (SDK-D18 §1–2).
//!
//! [`SessionEngine`] binds one [`CircleMls`] and one pinned CircleID to the
//! core's [`circlepost_core::engine::SessionEngine`]. Each call is one
//! engine operation in its own SQLite transaction, as the Swift and Kotlin
//! sessions call it today.

use circlepost_core::engine::{self as core, EngineStatus, LogEntry as CoreLogEntry, PreparedRecord as CorePreparedRecord};

use crate::types::{LogEntry, Phase, PreparedRecord, ReceiveOutcome};
use crate::CircleMls;

/// The engine of one Circle for [`circlepost_core::session::Session`].
pub struct SessionEngine<'a> {
    mls: &'a CircleMls,
    circle_id: String,
}

impl<'a> SessionEngine<'a> {
    pub fn new(mls: &'a CircleMls, circle_id: impl Into<String>) -> Self {
        Self { mls, circle_id: circle_id.into() }
    }
}

fn record(r: PreparedRecord) -> CorePreparedRecord {
    CorePreparedRecord { message_id: r.message_id, at_head: r.at_head, bytes: r.bytes, cancelled: r.cancelled }
}

impl core::SessionEngine for SessionEngine<'_> {
    fn status(&mut self) -> core::Result<EngineStatus> {
        let s = self.mls.status(&self.circle_id)?;
        Ok(EngineStatus {
            closed: s.phase == Phase::Closed,
            cursor: s.cursor,
            final_head: s.final_head,
            blocked: s.blocked,
            pending: s.pending.map(record),
            leaving: s.leaving,
        })
    }

    fn receive(&mut self, entry: CoreLogEntry) -> core::Result<Option<String>> {
        let entry = LogEntry {
            sequence: entry.sequence,
            sender_member_id: entry.sender_member_id,
            message_id: entry.message_id,
            payload: entry.payload,
        };
        Ok(match self.mls.receive(&self.circle_id, entry)? {
            ReceiveOutcome::Blocked { reason, detail } => Some(format!("{}: {detail}", reason.as_str())),
            _ => None,
        })
    }

    fn mark_gap(&mut self, retention_floor: u64) -> core::Result<()> {
        Ok(self.mls.mark_gap(&self.circle_id, retention_floor)?)
    }

    fn mark_closed(&mut self, final_head: u64) -> core::Result<()> {
        Ok(self.mls.mark_closed(&self.circle_id, final_head)?)
    }

    fn prepare_application(&mut self, at_head: u64, message_id: &str, plaintext: &[u8], intent_ref: Option<&str>) -> core::Result<CorePreparedRecord> {
        let r = self.mls.prepare_application(&self.circle_id, at_head, message_id, plaintext.to_vec(), intent_ref.map(str::to_string))?;
        Ok(record(r))
    }

    fn prepare_self_update(&mut self, at_head: u64, message_id: &str) -> core::Result<CorePreparedRecord> {
        Ok(record(self.mls.prepare_self_update(&self.circle_id, at_head, message_id)?))
    }

    fn pending_record(&mut self) -> core::Result<Option<CorePreparedRecord>> {
        Ok(self.mls.pending_record(&self.circle_id)?.map(record))
    }

    fn settled(&mut self, message_id: &str) -> core::Result<Option<core::Settled>> {
        Ok(self.mls.settled(&self.circle_id, message_id)?)
    }

    fn record_receipt(&mut self, message_id: &str, sequence: u64, payload_sha256: &[u8; 32]) -> core::Result<()> {
        Ok(self.mls.record_receipt(&self.circle_id, message_id, sequence, payload_sha256.to_vec())?)
    }

    fn release_expired(&mut self, message_id: &str) -> core::Result<bool> {
        Ok(self.mls.release_expired(&self.circle_id, message_id)?)
    }

    fn begin_leave(&mut self) -> core::Result<()> {
        Ok(self.mls.begin_leave(&self.circle_id)?)
    }
}
