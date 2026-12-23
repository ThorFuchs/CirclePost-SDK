//! A shared directory that carries the messages of a formation.
//!
//! Every message is a file named after its SHA-256. A message that is sent
//! again is the same file, and a terminal that starts later still finds it.
//! The messages are encrypted or public; the directory needs no protection
//! beyond that nobody may delete from it.

use std::collections::HashSet;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use circlepost::core::encoding::base64url;
use circlepost::core::formation::envelope::MAX_ENVELOPE_BYTES;
use sha2::{Digest, Sha256};

const SUFFIX: &str = "oob";

pub struct Carrier {
    directory: PathBuf,
    /// Files that this process wrote or handed out.
    seen: HashSet<PathBuf>,
}

impl Carrier {
    pub fn open(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        Ok(Carrier { directory: directory.to_path_buf(), seen: HashSet::new() })
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn path(&self, message: &[u8]) -> PathBuf {
        self.directory.join(format!("{}.{SUFFIX}", base64url::encode(&Sha256::digest(message))))
    }

    pub fn send(&mut self, message: &[u8]) -> io::Result<()> {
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

    /// Takes back a message that has become useless.
    pub fn withdraw(&mut self, message: &[u8]) {
        let _ = fs::remove_file(self.path(message));
    }

    /// The messages that are new for this process, the oldest first.
    pub fn receive(&mut self) -> io::Result<Vec<Vec<u8>>> {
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
        let (mut a, mut b) = (Carrier::open(dir.path()).unwrap(), Carrier::open(dir.path()).unwrap());
        a.send(b"one").unwrap();
        a.send(b"one").unwrap();
        fs::write(dir.path().join("notes.txt"), "no message").unwrap();
        fs::write(dir.path().join("large.oob"), vec![0; MAX_ENVELOPE_BYTES + 1]).unwrap();
        assert_eq!(b.receive().unwrap(), [b"one"]);
        assert!(b.receive().unwrap().is_empty());
        assert!(a.receive().unwrap().is_empty());
        // A terminal that starts later still gets it, until it is withdrawn.
        assert_eq!(Carrier::open(dir.path()).unwrap().receive().unwrap(), [b"one"]);
        a.withdraw(b"one");
        assert!(Carrier::open(dir.path()).unwrap().receive().unwrap().is_empty());
    }
}
