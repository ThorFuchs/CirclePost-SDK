//! What carries the messages of a formation: a shared directory or the local
//! network.
//!
//! In the directory every message is a file named after its SHA-256. A message that is sent
//! again is the same file, and a terminal that starts later still finds it.
//! The messages are encrypted or public; the directory needs no protection
//! beyond that nobody may delete from it.
//!
//! In the network nothing is kept: whoever connects gets the current messages
//! again, and a message for somebody else is passed on.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use circlepost::core::encoding::base64url;
use circlepost::core::formation::envelope::MAX_ENVELOPE_BYTES;
use circlepost_lan::{LanCarrier, LanEvent};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

const SUFFIX: &str = "oob";

/// Without a peer for this long, the person is told what may be wrong.
const LONELY: Duration = Duration::from_secs(20);
/// Most events taken from the network at a time.
const BATCH: usize = 64;

/// Whether to use the local network, or else this directory.
pub enum Way<'a> {
    Directory(&'a Path),
    Lan,
}

pub struct Carrier(Kind);

enum Kind {
    Directory(Directory),
    Lan(Lan),
}

/// A message, and in the network the peer it came from.
pub(crate) struct Received {
    pub message: Vec<u8>,
    pub from: Option<String>,
}

impl Carrier {
    pub fn open(way: Way<'_>) -> io::Result<Self> {
        match way {
            Way::Directory(path) => Directory::open(path).map(|d| Carrier(Kind::Directory(d))),
            Way::Lan => Lan::open().map(|lan| Carrier(Kind::Lan(lan))),
        }
    }

    pub(crate) fn send(&mut self, message: &[u8]) -> io::Result<()> {
        match &mut self.0 {
            Kind::Directory(directory) => directory.send(message),
            Kind::Lan(lan) => lan.carrier.send(message),
        }
    }

    /// Takes back a message that has become useless.
    pub(crate) fn withdraw(&mut self, message: &[u8]) {
        if let Kind::Directory(directory) = &mut self.0 {
            directory.withdraw(message);
        }
    }

    /// Passes on a message for somebody else. A directory shows it to all.
    pub(crate) fn forward(&self, received: &Received) -> io::Result<()> {
        match (&self.0, &received.from) {
            (Kind::Lan(lan), Some(from)) => lan.carrier.forward(&received.message, from),
            _ => Ok(()),
        }
    }

    /// The messages that are new for this process, and who has connected and
    /// may have missed what was sent before.
    pub(crate) fn receive(&mut self) -> io::Result<(Vec<Received>, Vec<String>)> {
        match &mut self.0 {
            Kind::Directory(directory) => {
                Ok((directory.receive()?.into_iter().map(|message| Received { message, from: None }).collect(), Vec::new()))
            }
            Kind::Lan(lan) => Ok(lan.receive()),
        }
    }

    /// Looks for the devices of these attempts, by their rendezvous tags.
    pub(crate) fn look_for(&mut self, tags: BTreeSet<String>) -> io::Result<()> {
        match &mut self.0 {
            Kind::Directory(_) => Ok(()),
            Kind::Lan(lan) => lan.look_for(tags),
        }
    }

    /// The devices that are connected; none for a directory.
    pub(crate) fn peers(&self) -> BTreeSet<String> {
        match &self.0 {
            Kind::Directory(_) => BTreeSet::new(),
            Kind::Lan(lan) => lan.carrier.connected_peers(),
        }
    }

    /// Whether it reaches only those who are there now.
    pub fn is_live(&self) -> bool {
        matches!(self.0, Kind::Lan(_))
    }

    /// Whether nobody has been found for a while. True once.
    pub(crate) fn is_lonely(&mut self) -> bool {
        match &mut self.0 {
            Kind::Lan(lan) if lan.alone_since.is_some_and(|since| since.elapsed() >= LONELY) => {
                lan.alone_since = None;
                true
            }
            _ => false,
        }
    }

    /// Before the program ends: sends what is still queued.
    pub(crate) async fn close(self) {
        if let Kind::Lan(lan) = self.0 {
            lan.carrier.close().await;
        }
    }
}

struct Lan {
    carrier: LanCarrier,
    events: mpsc::Receiver<LanEvent>,
    /// While it looks for others; None once somebody was there.
    alone_since: Option<Instant>,
    looking: bool,
}

impl Lan {
    fn open() -> io::Result<Self> {
        let (carrier, events) = LanCarrier::new()?;
        Ok(Lan { carrier, events, alone_since: None, looking: false })
    }

    fn look_for(&mut self, tags: BTreeSet<String>) -> io::Result<()> {
        let looking = !tags.is_empty();
        if looking != self.looking {
            self.alone_since = looking.then(Instant::now);
            self.looking = looking;
        }
        self.carrier.set_tags(tags)
    }

    fn receive(&mut self) -> (Vec<Received>, Vec<String>) {
        let (mut messages, mut connected) = (Vec::new(), Vec::new());
        for _ in 0..BATCH {
            match self.events.try_recv() {
                Ok(LanEvent::Connected { peer }) => {
                    connected.push(peer);
                    self.alone_since = None;
                }
                Ok(LanEvent::Envelope { envelope, peer }) => messages.push(Received { message: envelope, from: Some(peer) }),
                Ok(LanEvent::Disconnected { .. }) => {}
                Err(_) => break,
            }
        }
        (messages, connected)
    }
}

struct Directory {
    directory: PathBuf,
    /// Files that this process wrote or handed out.
    seen: HashSet<PathBuf>,
}

impl Directory {
    fn open(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        Ok(Directory { directory: directory.to_path_buf(), seen: HashSet::new() })
    }

    fn path(&self, message: &[u8]) -> PathBuf {
        self.directory.join(format!("{}.{SUFFIX}", base64url::encode(&Sha256::digest(message))))
    }

    fn send(&mut self, message: &[u8]) -> io::Result<()> {
        let path = self.path(message);
        if !path.exists() {
            // Readers skip the temporary name, so they never see half a file.
            let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
            fs::write(&temporary, message)?;
            fs::rename(&temporary, &path)?;
        }
        self.seen.insert(path);
        Ok(())
    }

    fn withdraw(&mut self, message: &[u8]) {
        let _ = fs::remove_file(self.path(message));
    }

    /// The messages that are new for this process, the oldest first.
    fn receive(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != SUFFIX) || self.seen.contains(&path) {
                continue;
            }
            match fs::metadata(&path) {
                Ok(data) if data.is_file() && data.len() <= MAX_ENVELOPE_BYTES as u64 => found.push((data.modified()?, path)),
                // Withdrawn in the meantime, or not a message.
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        found.sort();
        let mut messages = Vec::new();
        for (_, path) in found {
            match fs::read(&path) {
                Ok(message) => messages.push(message),
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
            self.seen.insert(path);
        }
        Ok(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_arrives_once_and_not_at_its_sender() {
        let dir = tempfile::tempdir().unwrap();
        let (mut a, mut b) = (Directory::open(dir.path()).unwrap(), Directory::open(dir.path()).unwrap());
        a.send(b"one").unwrap();
        a.send(b"one").unwrap();
        fs::write(dir.path().join("notes.txt"), "no message").unwrap();
        fs::write(dir.path().join("large.oob"), vec![0; MAX_ENVELOPE_BYTES + 1]).unwrap();
        assert_eq!(b.receive().unwrap(), [b"one"]);
        assert!(b.receive().unwrap().is_empty());
        assert!(a.receive().unwrap().is_empty());
        // A terminal that starts later still gets it, until it is withdrawn.
        assert_eq!(Directory::open(dir.path()).unwrap().receive().unwrap(), [b"one"]);
        a.withdraw(b"one");
        assert!(Directory::open(dir.path()).unwrap().receive().unwrap().is_empty());
    }
}
