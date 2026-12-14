//! circlepost-ffi: the one UniFFI library of the CirclePost SDK (SDK-D16
//! item 2, SDK-D21). Swift and Kotlin link this crate's static or shared
//! library and nothing else.
//!
//! It carries two UniFFI namespaces:
//! - `circlepost_mls`: the engine facade of `circlepost-mls` (MLS, formation,
//!   code pairing, admission), re-exported here unchanged in shape;
//! - `circlepost_ffi`: this crate's own surface over the sans-I/O
//!   `circlepost-core`, without engine or store. It starts with the
//!   CP-PC-001 carrier helpers and grows in S16b-2 with the client and the
//!   session machine.
//!
//! The generated Swift sources of both namespaces compile into one Swift
//! module over one C module (`circlepost_ffiFFI`); Kotlin gets one package
//! per namespace.

pub use circlepost_mls::*;

use circlepost_core::formation::code::{Code, Message};

uniffi::setup_scaffolding!();

mod client;
mod session;
pub use client::*;
pub use session::*;

/// The four CP-PC-001 carrier messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CodeMessageKind {
    /// A: initiator → broadcast (`pair-code-announce`).
    Announce,
    /// C1: invitee → initiator (`pair-code-1`).
    One,
    /// C2: initiator → invitee (`pair-code-2`).
    Two,
    /// C3: invitee → initiator (`pair-code-3`).
    Three,
}

/// Routing facts of one checked carrier message.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CodeMessageInfo {
    pub kind: CodeMessageKind,
    /// The 3-character nameplate (A and C1 only).
    pub nameplate: Option<String>,
    /// The codeSessionID of the run.
    pub code_session_id: String,
}

/// What a carrier message is, or an error if it is not a well-formed
/// CP-PC-001 message (for example a circlepost-oob-v1 envelope).
#[uniffi::export]
pub fn code_message_info(message: Vec<u8>) -> std::result::Result<CodeMessageInfo, CircleMlsError> {
    Ok(match Message::decode(&message)? {
        Message::Announce { nameplate, code_session_id } => {
            CodeMessageInfo { kind: CodeMessageKind::Announce, nameplate: Some(nameplate), code_session_id }
        }
        Message::One { nameplate, code_session_id, .. } => {
            CodeMessageInfo { kind: CodeMessageKind::One, nameplate: Some(nameplate), code_session_id }
        }
        Message::Two { code_session_id, .. } => CodeMessageInfo { kind: CodeMessageKind::Two, nameplate: None, code_session_id },
        Message::Three { code_session_id, .. } => CodeMessageInfo { kind: CodeMessageKind::Three, nameplate: None, code_session_id },
    })
}

/// The nameplate of a typed code (case-insensitive input), to find the
/// matching announce. Fails if the text is not a well-formed code.
#[uniffi::export]
pub fn code_nameplate(code: String) -> std::result::Result<String, CircleMlsError> {
    Ok(Code::parse(&code)?.nameplate_text())
}
