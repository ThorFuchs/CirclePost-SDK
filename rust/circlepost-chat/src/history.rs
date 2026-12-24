//! What the chat keeps itself, next to the engine database: the messages. The
//! engine hands out each plaintext only until it is acknowledged, and the
//! echo of an own message has none.
//!
//! Which Circles there are is not here: the engine knows. The file is
//! readable only by the user and not encrypted, like the engine database.

use std::fs::OpenOptions;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

use crate::Error;

/// Where an own message stands (CP-MLS-001 §9). Never show one as another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Delivery {
    /// Only on this device.
    NotSent,
    /// Prepared; whether the log has it is not known yet.
    Sending,
    /// In the log. That says nothing about whether others have read it.
    Stored,
    /// Proven not to be in the log.
    Failed,
}

const DELIVERIES: [Delivery; 4] = [Delivery::NotSent, Delivery::Sending, Delivery::Stored, Delivery::Failed];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    /// Its place in the log.
    pub sequence: Option<u64>,
    /// MemberID.
    pub sender: Option<String>,
    pub own: bool,
    /// `None` for something other than a text message.
    pub text: Option<String>,
    pub delivery: Delivery,
}

pub(crate) enum Change {
    /// Unless one with this id or this place in the log is there.
    Append(Message),
    /// The own message `id` was read from the log.
    OwnEcho { id: String, sequence: u64 },
    SetDelivery { id: String, delivery: Delivery },
}

const SCHEMA: &str = "
CREATE TABLE message (
    number INTEGER PRIMARY KEY,
    formation TEXT NOT NULL,
    id TEXT NOT NULL,
    sequence INTEGER,
    sender TEXT,
    own INTEGER NOT NULL,
    text TEXT,
    delivery INTEGER NOT NULL,
    UNIQUE (formation, id),
    UNIQUE (formation, sequence)
) STRICT;
-- Removed by the person; the engine never forgets a formation.
CREATE TABLE removed (formation TEXT PRIMARY KEY) STRICT;
PRAGMA user_version = 1;
";

#[derive(Clone)]
pub(crate) struct History(Arc<Mutex<Connection>>);

fn message(row: &Row<'_>) -> rusqlite::Result<Message> {
    let delivery = row.get::<_, u8>("delivery")?;
    Ok(Message {
        id: row.get("id")?,
        sequence: row.get::<_, Option<i64>>("sequence")?.map(|s| s as u64),
        sender: row.get("sender")?,
        own: row.get("own")?,
        text: row.get("text")?,
        delivery: *DELIVERIES.get(usize::from(delivery)).ok_or(rusqlite::Error::IntegralValueOutOfRange(0, delivery.into()))?,
    })
}

impl History {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(path)?;
        let mut db = Connection::open(path)?;
        db.pragma_update(None, "secure_delete", true)?;
        db.pragma_update(None, "synchronous", "FULL")?;
        let tx = db.transaction()?;
        match tx.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? {
            0 => tx.execute_batch(SCHEMA)?,
            1 => {}
            // A newer version of the program was here.
            v => return Err(std::io::Error::other(format!("chat history of a newer version ({v})")).into()),
        }
        tx.commit()?;
        Ok(History(Arc::new(Mutex::new(db))))
    }

    async fn run<T: Send + 'static>(&self, work: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static) -> Result<T, Error> {
        let db = self.0.clone();
        let done = tokio::task::spawn_blocking(move || work(&mut db.lock().unwrap_or_else(|e| e.into_inner())));
        Ok(done.await.map_err(|_| circlepost::Error::RuntimeStopped)??)
    }

    /// In the order in which they came to this device.
    pub async fn messages(&self, formation: &str) -> Result<Vec<Message>, Error> {
        let formation = formation.to_string();
        self.run(move |db| {
            let mut query = db.prepare("SELECT * FROM message WHERE formation = ? ORDER BY number")?;
            let rows = query.query_map([formation], message)?;
            rows.collect()
        })
        .await
    }

    pub async fn message(&self, formation: &str, id: &str) -> Result<Option<Message>, Error> {
        let key = [formation.to_string(), id.to_string()];
        self.run(move |db| db.query_row("SELECT * FROM message WHERE formation = ? AND id = ?", key, message).optional()).await
    }

    /// The own messages of which it is not known that the log has them.
    pub async fn unsettled(&self, formation: &str) -> Result<Vec<Message>, Error> {
        let formation = formation.to_string();
        self.run(move |db| {
            let mut query = db.prepare("SELECT * FROM message WHERE formation = ? AND own AND delivery <> ? ORDER BY number")?;
            let rows = query.query_map(params![formation, Delivery::Stored as i64], message)?;
            rows.collect()
        })
        .await
    }

    /// All changes are on disk when this returns, or none. Returns whether
    /// anything is different now.
    pub async fn apply(&self, formation: &str, changes: Vec<Change>) -> Result<bool, Error> {
        let formation = formation.to_string();
        self.run(move |db| {
            let tx = db.transaction()?;
            let mut changed = 0;
            for change in changes {
                changed += match change {
                    Change::Append(m) => tx.execute(
                        "INSERT INTO message (formation, id, sequence, sender, own, text, delivery) VALUES (?, ?, ?, ?, ?, ?, ?)
                         ON CONFLICT DO NOTHING",
                        params![formation, m.id, m.sequence.map(|s| s as i64), m.sender, m.own, m.text, m.delivery as i64],
                    )?,
                    Change::OwnEcho { id, sequence } => tx.execute(
                        "UPDATE message SET sequence = ?3, delivery = ?4
                         WHERE formation = ?1 AND id = ?2 AND own AND (sequence IS NOT ?3 OR delivery <> ?4)",
                        params![formation, id, sequence as i64, Delivery::Stored as i64],
                    )?,
                    Change::SetDelivery { id, delivery } => tx.execute(
                        "UPDATE message SET delivery = ?3 WHERE formation = ?1 AND id = ?2 AND delivery <> ?3",
                        params![formation, id, delivery as i64],
                    )?,
                };
            }
            tx.commit()?;
            Ok(changed > 0)
        })
        .await
    }

    /// Erases the messages and marks the formation as removed.
    pub async fn remove(&self, formation: &str) -> Result<(), Error> {
        let formation = formation.to_string();
        self.run(move |db| {
            let tx = db.transaction()?;
            tx.execute("DELETE FROM message WHERE formation = ?", [&formation])?;
            tx.execute("INSERT INTO removed VALUES (?) ON CONFLICT DO NOTHING", [&formation])?;
            tx.commit()
        })
        .await
    }

    pub async fn removed(&self) -> Result<std::collections::HashSet<String>, Error> {
        self.run(|db| db.prepare("SELECT formation FROM removed")?.query_map([], |r| r.get(0))?.collect()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn received(id: &str, sequence: u64) -> Message {
        let text = Some(format!("text {id}"));
        Message { id: id.into(), sequence: Some(sequence), sender: Some("m".into()), own: false, text, delivery: Delivery::Stored }
    }

    #[tokio::test]
    async fn messages_come_once_and_keep_their_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        let history = History::open(&path).unwrap();
        let own = Message { sequence: None, own: true, delivery: Delivery::NotSent, ..received("own", 0) };
        let first = vec![Change::Append(own.clone()), Change::Append(received("a", 1))];
        assert!(history.apply("f", first).await.unwrap());
        // The same id, the same place, and another Circle.
        assert!(!history.apply("f", vec![Change::Append(received("a", 9)), Change::Append(received("b", 1))]).await.unwrap());
        assert!(history.apply("g", vec![Change::Append(received("a", 1))]).await.unwrap());
        assert_eq!(history.unsettled("f").await.unwrap(), std::slice::from_ref(&own));

        let sending = Change::SetDelivery { id: "own".into(), delivery: Delivery::Sending };
        assert!(history.apply("f", vec![sending]).await.unwrap());
        let echo = || vec![Change::OwnEcho { id: "own".into(), sequence: 2 }];
        assert!(history.apply("f", echo()).await.unwrap());
        assert!(!history.apply("f", echo()).await.unwrap());
        drop(history);

        let history = History::open(&path).unwrap();
        let stored = Message { sequence: Some(2), delivery: Delivery::Stored, ..own };
        assert_eq!(history.messages("f").await.unwrap(), [stored, received("a", 1)]);
        history.remove("f").await.unwrap();
        assert_eq!(history.messages("f").await.unwrap(), []);
        assert_eq!(history.messages("g").await.unwrap().len(), 1);
        assert_eq!(history.removed().await.unwrap(), ["f".to_string()].into());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[tokio::test]
    async fn a_batch_is_stored_as_a_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let history = History::open(&dir.path().join("h")).unwrap();
        history.apply("f", vec![Change::Append(received("a", 1))]).await.unwrap();
        // Two messages cannot have one place: the second change fails.
        let own = Message { sequence: None, own: true, ..received("own", 0) };
        let changes = vec![Change::Append(own), Change::OwnEcho { id: "own".into(), sequence: 1 }];
        assert!(history.apply("f", changes).await.is_err());
        assert_eq!(history.messages("f").await.unwrap(), [received("a", 1)]);
    }

    #[test]
    fn a_newer_history_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h");
        Connection::open(&path).unwrap().pragma_update(None, "user_version", 2).unwrap();
        assert!(History::open(&path).is_err());
    }
}
