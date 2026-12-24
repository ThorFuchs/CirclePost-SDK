//! What the desktop chat examples have in common before a window or a page
//! exists: options, directory, key store and the way to the others.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use circlepost::core::encoding::Id16;
use circlepost::core::rng::OsRng;
use circlepost::{
    AuthorizationKeySlot, AuthorizationKeyStore, CirclePostClient, DeliveryOrigin, FormationId, HttpTransport, KeyStoreError, PlainFileKeyStore,
};
use circlepost_chat::{Carrier, ChatDevice, ClientFactory, Error, Way};

pub const USAGE: &str = "\
Options, all for trying things out:
  --home DIRECTORY        keep keys and messages here, for a second person on one computer
  --loopback-port PORT    reach every server at this port of this computer, without TLS
  --via DIRECTORY         form Circles over a shared directory instead of the local network
  --plain-file-keys       keep the keys in unencrypted files that only you can read";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub home: Option<PathBuf>,
    pub loopback_port: Option<u16>,
    pub via: Option<PathBuf>,
    pub plain_file_keys: bool,
}

impl Options {
    /// The arguments without the name of the program. An error is the
    /// argument that is wrong.
    pub fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut options = Options::default();
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            let name = argument.to_string_lossy().into_owned();
            let mut value = || arguments.next().ok_or_else(|| name.clone());
            match name.as_str() {
                "--home" => options.home = Some(value()?.into()),
                "--via" => options.via = Some(value()?.into()),
                "--loopback-port" => options.loopback_port = Some(value()?.to_str().and_then(|p| p.parse().ok()).ok_or(name)?),
                "--plain-file-keys" => options.plain_file_keys = true,
                _ => return Err(name),
            }
        }
        Ok(options)
    }
}

fn default_home() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let data = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|home| home.join(".local/share")))
    };
    data.map(|data| data.join("circlepost-chat"))
}

/// Opens the chat of this person on this computer.
pub async fn open(options: Options) -> Result<ChatDevice, Error> {
    let home = options.home.or_else(default_home).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory"))?;
    let plain = options.plain_file_keys;
    let directory = home.clone();
    let keys = tokio::task::spawn_blocking(move || key_store(&directory, plain)).await.map_err(|_| circlepost::Error::RuntimeStopped)??;
    let client: ClientFactory = match options.loopback_port {
        Some(port) => Arc::new(move |origin: DeliveryOrigin| Ok(CirclePostClient::new(origin, transport(HttpTransport::loopback(port))?))),
        None => {
            // One for all servers: it keeps the certificates and connections.
            let shared = transport(HttpTransport::new())?;
            Arc::new(move |origin: DeliveryOrigin| Ok(CirclePostClient::new(origin, shared.clone())))
        }
    };
    let carrier = Carrier::open(options.via.as_deref().map_or(Way::Lan, Way::Directory))?;
    ChatDevice::open(home, keys, carrier, client).await
}

fn transport<E: std::fmt::Display>(made: Result<HttpTransport, E>) -> Result<HttpTransport, circlepost::Error> {
    made.map_err(|e| circlepost::Error::Internal(e.to_string()))
}

fn key_store(home: &Path, plain: bool) -> Result<Arc<dyn AuthorizationKeyStore>, Error> {
    let id = home_id(home)?;
    let failed = |e: KeyStoreError| Error::from(circlepost::Error::from(e));
    let keys: Arc<dyn AuthorizationKeyStore> =
        if plain { Arc::new(PlainFileKeyStore::open(home.join("keys")).map_err(failed)?) } else { system_keys(&id).map_err(failed)? };
    // Fails now, not in the middle of a formation, if there is no key store.
    keys.load(FormationId::random(&mut OsRng), AuthorizationKeySlot::Active).map_err(failed)?;
    Ok(keys)
}

/// Names this directory's entries in the key store of the system. Two people
/// on one computer can be members of the same Circle, so they must differ.
fn home_id(home: &Path) -> io::Result<String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(home)?;
    let path = home.join("id");
    match fs::read_to_string(&path) {
        Ok(id) => Ok(id),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let id = Id16::random(&mut OsRng).text();
            let new = home.join(format!("id.{id}"));
            fs::write(&new, &id)?;
            // Of two programs that start at once, one wins: both read that.
            let linked = fs::hard_link(&new, &path);
            fs::remove_file(&new)?;
            match linked {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
                _ => fs::read_to_string(&path),
            }
        }
        Err(e) => Err(e),
    }
}

#[cfg(any(target_os = "macos", windows, target_os = "linux", target_os = "freebsd"))]
fn system_keys(id: &str) -> Result<Arc<dyn AuthorizationKeyStore>, KeyStoreError> {
    Ok(Arc::new(circlepost::SystemKeyStore::open(format!("org.circlepost.chat.{id}"))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Options, String> {
        Options::parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn options() {
        assert_eq!(parse(&[]).unwrap(), Options::default());
        let all = parse(&["--home", "h", "--loopback-port", "8787", "--via", "v", "--plain-file-keys"]).unwrap();
        assert_eq!(all, Options { home: Some("h".into()), loopback_port: Some(8787), via: Some("v".into()), plain_file_keys: true });
        for (wrong, named) in [(&["--home"][..], "--home"), (&["--loopback-port", "x"], "--loopback-port"), (&["file"], "file")] {
            assert_eq!(parse(wrong).unwrap_err(), named);
        }
    }

    #[tokio::test]
    async fn a_directory_keeps_its_name_and_has_one_program() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("a/b");
        let options = Options { home: Some(home.clone()), via: Some(dir.path().into()), plain_file_keys: true, loopback_port: Some(1) };
        let device = open(options.clone()).await.unwrap();
        let id = home_id(&home).unwrap();
        assert_eq!(id.len(), 22);
        assert_eq!(open(options.clone()).await.err().unwrap().code(), "alreadyOpen");
        device.close().await;
        drop(device);
        open(options).await.unwrap();
        assert_eq!(home_id(&home).unwrap(), id);
    }
}
