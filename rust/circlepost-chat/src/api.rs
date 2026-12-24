//! What an interface sends and gets, the same for every interface and also
//! as JSON. No key, MLS state or credential is ever in it.
//!
//! Names and texts come from other people: show them as text, never as
//! markup, and isolate their writing direction.

use serde::{Deserialize, Serialize};

use crate::history::Message;
use crate::Error;

/// `formation` is a FormationID, which also names the Circle that it became.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "camelCase", deny_unknown_fields)]
pub enum Command {
    /// Starts a Circle with these people. Replies [`Reply::Formation`].
    Create { name: String, others: Vec<String>, server: String },
    /// A new code for one person; an earlier one ends.
    OfferCode { formation: String, slot: String },
    /// Both screens show the same digits.
    ConfirmCode { slot: String },
    /// The digits differ.
    RejectCode { slot: String },
    /// Goes on after three failed attempts, with a new code.
    ContinueCodePairing { formation: String, slot: String },
    /// Pairing by hand: the text for one person. Replies [`Reply::Text`].
    Invitation { formation: String, slot: String },
    /// Pairing by hand: the text with which the person answered.
    AcceptAnswer { formation: String, answer: String },
    /// Pairing by hand: joins. Replies [`Reply::Answer`].
    AcceptInvitation { invitation: String },
    /// Joins with a code. An earlier one ends.
    EnterCode { code: String },
    CancelCode,
    /// The person wants to join, after comparing the digits.
    Consent { formation: String },
    /// The person does not want to join.
    Decline { formation: String },
    /// Ends a formation for everybody.
    Stop { formation: String },
    /// Goes on after a [`Formation::problem`].
    Retry { formation: String },
    /// Replies [`Reply::Messages`], the oldest first.
    Messages { formation: String },
    Send { formation: String, text: String },
    /// Sends an own message that is `notSent` or `failed`.
    SendAgain { formation: String, message: String },
    /// Leaves the Circle, which closes it for everybody.
    Leave { formation: String },
    /// Takes an ended formation, or a closed Circle with its messages, from
    /// this device.
    Remove { formation: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reply {
    Done,
    Text(String),
    Formation(String),
    Answer { formation: String, answer: String },
    Messages(Vec<Message>),
}

/// Why a command failed, for an interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Failure {
    /// See [`Error::code`].
    pub code: &'static str,
    /// For developers, in English.
    pub message: String,
}

impl From<&Error> for Failure {
    fn from(e: &Error) -> Self {
        Failure { code: e.code(), message: e.to_string() }
    }
}

/// Everything there is to show, but the messages.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    /// The oldest first.
    pub formations: Vec<Formation>,
    pub circles: Vec<Circle>,
    pub code_entry: Option<CodeEntry>,
    pub network: LocalNetwork,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalNetwork {
    /// Devices that are connected now.
    pub peers: usize,
    /// Nobody was found for a while although somebody is looked for: a guest
    /// network or a firewall may be in the way.
    pub nobody_found: bool,
    /// The network cannot be used at the moment.
    pub failed: bool,
}

/// A Circle that is being formed, or whose formation has ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Formation {
    pub id: String,
    /// This device started it.
    pub creator: bool,
    pub stage: Stage,
    pub server: Option<String>,
    pub people: Vec<Person>,
    /// Invitee: the digits to compare before the consent. `None` after a
    /// restart: then ask whether the person has compared them.
    pub digits: Option<String>,
    /// Invitee: joined with an invitation text, so there are no digits.
    pub by_text: bool,
    /// Why it has ended.
    pub stopped: Option<String>,
    /// Why it does not go on by itself; see [`Command::Retry`].
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    /// Creator: somebody has not joined yet.
    Pairing,
    /// Invitee: the devices check each other.
    Checking,
    /// Invitee: waits for [`Command::Consent`] or [`Command::Decline`].
    Consent,
    WaitingForOthers,
    /// The devices set up the encryption.
    SettingUp,
    /// The server gets to know the Circle.
    Registering,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub slot: String,
    pub name: String,
    pub own: bool,
    /// Whether the person has joined, as far as this device can know.
    pub joined: bool,
    pub pairing: Option<SlotPairing>,
}

/// Creator: the code for one person. It lives only until the program ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SlotPairing {
    /// Show the code only on this screen. `expires_at` in UTC Unix seconds.
    Code { code: String, expires_at: u64 },
    /// The person typed the code: compare the digits.
    Compare { digits: String },
    /// The attempt failed, for example because the digits differed: offer a
    /// new code.
    Failed { failures: u32 },
    /// Three attempts failed: only the person may go on.
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CodeEntry {
    /// No device offers this code yet.
    Waiting,
    /// The other device was found.
    Running,
    /// The code was wrong and is used up. The other device does not notice:
    /// the person there has to offer a new one.
    Wrong,
    /// The code cannot be used on this device, for example because it has
    /// already answered in this formation. A new Circle is needed.
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Circle {
    /// The FormationID.
    pub id: String,
    pub server: Option<String>,
    pub members: Vec<Member>,
    pub closed: bool,
    /// Leaving is not confirmed yet; it is tried again.
    pub leaving: bool,
    /// Nothing more can be read or sent.
    pub blocked: Option<String>,
    /// Messages are missing. Show it also when the Circle is closed.
    pub history_incomplete: bool,
    /// The server cannot be reached at the moment.
    pub offline: bool,
    /// Another failure; it is tried again.
    pub problem: Option<String>,
    /// Changes with the messages: then ask for them again.
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub id: String,
    pub name: String,
    pub own: bool,
}
