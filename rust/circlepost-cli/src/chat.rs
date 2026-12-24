//! Sending, reading and leaving.

use std::collections::HashMap;
use std::time::Duration;

use circlepost::mls::CircleEvent;
use circlepost_chat::{payload, visible};
use circlepost::{CircleMember, CircleSession, CircleWatch, EventKind, LeaveOutcome, SendOutcome, WatchUpdate};

use crate::console::print;
use crate::Failure;

/// Attempts for one message when other members are writing too.
const ATTEMPTS: usize = 5;

type Names = HashMap<String, String>;

fn show(event: &CircleEvent, names: &Names) -> std::io::Result<()> {
    if event.kind != EventKind::Application {
        return Ok(());
    }
    let sender = event.sender_member_id.as_ref().and_then(|id| names.get(id)).map_or("?".into(), |name| visible(name));
    match event.plaintext.as_deref().and_then(payload::decode) {
        // Indented, so that a line of the text cannot pass as another message.
        Some(text) => print(&format!("{sender}: {}", text.lines().map(visible).collect::<Vec<_>>().join("\n    "))),
        None => print(&format!("{sender}: [not a text message]")),
    }
}

/// Settles a message whose fate an earlier command could not learn.
async fn settle(session: &CircleSession) -> Result<(), Failure> {
    match session.resume_pending().await? {
        Some(SendOutcome::Accepted { .. }) => eprintln!("An earlier message has arrived after all."),
        Some(SendOutcome::NotAccepted { .. }) => eprintln!("An earlier message did not arrive. Send it again if it still matters."),
        Some(SendOutcome::Pending { reason, .. }) => {
            return Err(Failure::new(format!("it is still unknown whether an earlier message arrived: {}", visible(&reason))));
        }
        None => {}
    }
    Ok(())
}

pub async fn send(member: &CircleMember, text: &str) -> Result<(), Failure> {
    let limit = payload::MAX_TEXT_BYTES;
    let plaintext = payload::encode(text).ok_or_else(|| Failure::new(format!("a message has 1 to {limit} bytes")))?;
    let session = member.session().await?;
    settle(&session).await?;
    for _ in 0..ATTEMPTS {
        match session.send(plaintext.clone(), None).await? {
            SendOutcome::Accepted { .. } => {
                eprintln!("Sent.");
                return Ok(());
            }
            // Another member's message took the place; this one is void.
            SendOutcome::NotAccepted { .. } => {}
            SendOutcome::Pending { reason, .. } => {
                let reason = visible(&reason);
                return Err(Failure::new(format!("it is unknown whether the message arrived: {reason}\nDo not send it again; 'pull' settles it.")));
            }
        }
    }
    Err(Failure::new("the message was not sent: other members kept writing at the same moment"))
}

pub async fn pull(member: &CircleMember, names: &Names) -> Result<(), Failure> {
    let session = member.session().await?;
    let settled = settle(&session).await;
    let result = session.pull().await;
    // What arrived before a failure is shown all the same.
    for event in session.events().await? {
        show(&event, names)?;
        session.acknowledge(event.sequence).await?;
    }
    if let Some(reason) = result?.blocked {
        return Err(Failure::new(format!("this Circle cannot be read any further: {}", visible(&reason))));
    }
    settled
}

/// Shows messages until the Circle is closed.
pub async fn watch(member: &CircleMember, names: &Names, longest: Duration) -> Result<(), Failure> {
    let session = member.session().await?;
    let mut watch = CircleWatch::new(session.clone()).intervals(Duration::from_secs(1), longest);
    eprintln!("Watching. Stop with Ctrl-C.");
    loop {
        match watch.next().await? {
            WatchUpdate::Event(event) => {
                show(&event, names)?;
                session.acknowledge(event.sequence).await?;
            }
            WatchUpdate::Interrupted(e) => eprintln!("The server cannot be reached; still trying: {}", visible(&e.to_string())),
            WatchUpdate::Restored => {
                eprintln!("The server can be reached again.");
                if let Err(e) = settle(&session).await {
                    eprintln!("{e}");
                }
            }
            WatchUpdate::Closed { history_incomplete, .. } => {
                eprintln!("The Circle is closed.");
                if history_incomplete {
                    eprintln!("Some messages could not be read.");
                }
                return Ok(());
            }
        }
    }
}

pub async fn leave(member: &CircleMember) -> Result<(), Failure> {
    match member.leave().await? {
        LeaveOutcome::Left(_) => {
            eprintln!("You left. The Circle is closed for everybody.");
            Ok(())
        }
        LeaveOutcome::Pending { reason, .. } => {
            Err(Failure::new(format!("the server has not confirmed it: {}\nRun 'leave' again.", visible(&reason))))
        }
    }
}
