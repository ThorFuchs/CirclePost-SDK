//! A profile: one local member identity with its server, keys and Circles.

use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use circlepost::core::encoding::Id16;
use circlepost::core::rng::OsRng;
use circlepost::mls::{FormationStage, FormationStatus};
use circlepost::{
    AdmissionAttester, AdmissionWallet, AuthorizationKeySlot, AuthorizationKeyStore, CircleEngine, CircleMember, CirclePostClient, CircleStorage,
    DeliveryOrigin, EnrollmentTokenAttester, Error, FormationId, HttpTransport, MemberCredential, MemberId, Phase, PlainFileKeyStore,
};
use serde::{Deserialize, Serialize};

use crate::Failure;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Keys {
    /// The key store of the operating system.
    System,
    /// Unencrypted files that only you can read.
    PlainFile,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Names this profile's entries in the key store of the system. Two
    /// profiles can be members of the same Circle, so they must differ.
    pub id: String,
    /// What the other members see.
    pub label: String,
    pub server: String,
    pub keys: Keys,
    /// Connect to this port of this computer without TLS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loopback_port: Option<u16>,
    /// PEM file with certificates to trust in addition to the system's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_file: Option<PathBuf>,
    /// File with an enrollment token for servers with client admission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enrollment_token_file: Option<PathBuf>,
}

const SETTINGS: &str = "profile.json";

/// Creates `directory` with its parents, for the user only.
fn create_private_dir(directory: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(directory)
}

pub fn default_home() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let data = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|home| home.join(".local/share")))
    };
    data.map(|data| data.join("circlepost-cli"))
}

fn check_name(name: &str) -> Result<(), Failure> {
    let ok = !name.is_empty() && name.len() <= 32 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(Failure::new("a profile name has 1 to 32 characters: a to z, 0 to 9 and '-'"))
    }
}

/// The names and settings of all profiles.
pub fn list(home: &Path) -> Result<Vec<(String, Settings)>, Failure> {
    let entries = match fs::read_dir(home) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut profiles = Vec::new();
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if home.join(&name).join(SETTINGS).exists() {
            let settings = read(home, &name)?;
            profiles.push((name, settings));
        }
    }
    profiles.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(profiles)
}

fn read(home: &Path, name: &str) -> Result<Settings, Failure> {
    let path = home.join(name).join(SETTINGS);
    let text = fs::read_to_string(&path).map_err(|e| match e.kind() {
        ErrorKind::NotFound => Failure::new(format!("there is no profile '{name}'; create it with 'profile create'")),
        _ => Failure::new(format!("{}: {e}", path.display())),
    })?;
    serde_json::from_str(&text).map_err(|e| Failure::new(format!("{}: {e}", path.display())))
}

/// Checks the settings and writes them.
pub async fn create(home: &Path, name: &str, settings: Settings) -> Result<(), Failure> {
    check_name(name)?;
    let directory = home.join(name);
    if directory.join(SETTINGS).exists() {
        return Err(Failure::new(format!("the profile '{name}' exists already")));
    }
    settings.client()?;
    settings.attester()?;
    create_private_dir(&directory)?;
    // Fails now, not in the middle of a formation, if there is no key store.
    let hint = |e: Failure| Failure::new(format!("{e}\nWithout a key store of the system, --keys plain-file keeps the keys in unencrypted files."));
    let keys = settings.key_store(&directory).map_err(hint)?;
    let probe = move || keys.load(FormationId::random(&mut OsRng), AuthorizationKeySlot::Active);
    let probed = tokio::task::spawn_blocking(probe).await.map_err(|e| Failure::new(e.to_string()))?;
    probed.map_err(|e| hint(Error::from(e).into()))?;
    let text = serde_json::to_string_pretty(&settings).map_err(|e| Failure::new(e.to_string()))?;
    fs::File::create_new(directory.join(SETTINGS))?.write_all(text.as_bytes())?;
    Ok(())
}

pub fn new_id() -> String {
    Id16::random(&mut OsRng).text()
}

impl Settings {
    fn client(&self) -> Result<CirclePostClient, Failure> {
        let origin = DeliveryOrigin::parse(&self.server).map_err(|e| Failure::new(e.to_string()))?;
        let transport = match (self.loopback_port, &self.ca_file) {
            (Some(port), _) => HttpTransport::loopback(port),
            (None, Some(file)) => {
                let pem = fs::read(file).map_err(|e| Failure::new(format!("{}: {e}", file.display())))?;
                HttpTransport::builder().root_certificates_pem(pem).build()
            }
            (None, None) => HttpTransport::new(),
        };
        Ok(CirclePostClient::new(origin, transport.map_err(|e| Failure::new(e.to_string()))?))
    }

    fn attester(&self) -> Result<Option<EnrollmentTokenAttester>, Failure> {
        let Some(file) = &self.enrollment_token_file else { return Ok(None) };
        let text = fs::read_to_string(file).map_err(|e| Failure::new(format!("{}: {e}", file.display())))?;
        Ok(Some(EnrollmentTokenAttester::from_base64url(text.trim()).map_err(|e| Failure::new(e.to_string()))?))
    }

    fn key_store(&self, directory: &Path) -> Result<Arc<dyn AuthorizationKeyStore>, Failure> {
        Ok(match self.keys {
            Keys::PlainFile => Arc::new(PlainFileKeyStore::open(directory.join("keys")).map_err(Error::from)?),
            Keys::System => system_key_store(&self.id)?,
        })
    }
}

#[cfg(any(target_os = "macos", windows, target_os = "linux", target_os = "freebsd"))]
fn system_key_store(id: &str) -> Result<Arc<dyn AuthorizationKeyStore>, Failure> {
    Ok(Arc::new(circlepost::SystemKeyStore::open(format!("org.circlepost.cli.{id}")).map_err(Error::from)?))
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux", target_os = "freebsd")))]
fn system_key_store(_: &str) -> Result<Arc<dyn AuthorizationKeyStore>, Failure> {
    Err(Failure::new("no key store of this system is supported; use --keys plain-file"))
}

/// An open profile.
pub struct Profile {
    pub settings: Settings,
    pub engine: CircleEngine,
    pub client: CirclePostClient,
    pub keys: Arc<dyn AuthorizationKeyStore>,
    directory: PathBuf,
}

impl Profile {
    pub async fn open(home: &Path, name: &str) -> Result<Self, Failure> {
        check_name(name)?;
        let settings = read(home, name)?;
        let directory = home.join(name);
        Ok(Profile {
            engine: CircleStorage::open_engine(directory.join("circles")).await?,
            client: settings.client()?,
            keys: settings.key_store(&directory)?,
            settings,
            directory,
        })
    }

    /// A client for the server of this formation. A Circle stays at the
    /// server it was formed for, and this profile knows only its own.
    pub fn check_origin(&self, status: &FormationStatus) -> Result<(), Failure> {
        match &status.delivery_origin {
            Some(origin) if *origin != self.settings.server => {
                Err(Failure::new(format!("this Circle is for the server {origin}, but the profile uses {}", self.settings.server)))
            }
            _ => Ok(()),
        }
    }

    /// Tokens for a server that admits clients (CP-CA-001), if the profile
    /// has an enrollment token.
    pub async fn wallet(&self) -> Result<Option<Arc<AdmissionWallet>>, Failure> {
        let Some(attester) = self.settings.attester()? else { return Ok(None) };
        let Some(capability) = self.client.capabilities().await.map_err(Error::from)?.client_admission else { return Ok(None) };
        let attesters: Vec<Box<dyn AdmissionAttester>> = vec![Box::new(attester)];
        let wallet = AdmissionWallet::new(self.directory.join("admission"), self.client.clone(), capability, attesters).map_err(Error::from)?;
        Ok(Some(Arc::new(wallet)))
    }

    /// Runs `work` with the key store, which may block.
    pub async fn with_keys<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn AuthorizationKeyStore) -> Result<T, circlepost::KeyStoreError> + Send + 'static,
    ) -> Result<T, Failure> {
        let keys = self.keys.clone();
        let result = tokio::task::spawn_blocking(move || work(keys.as_ref())).await;
        Ok(result.map_err(|e| Failure::new(e.to_string()))?.map_err(Error::from)?)
    }

    /// The key and member that this device bound in a formation.
    pub async fn credential(&self, status: &FormationStatus) -> Result<MemberCredential, Failure> {
        let id = formation_id(status)?;
        let key = self.with_keys(move |keys| keys.load(id, AuthorizationKeySlot::Active)).await?;
        let key = key.ok_or(Error::NoAuthorizationKey { formation_id: status.formation_id.clone() })?;
        let member = MemberId::parse(&status.member_id).map_err(|e| Failure::new(e.to_string()))?;
        Ok(MemberCredential::new(member, key))
    }

    pub async fn formations(&self) -> Result<Vec<FormationStatus>, Failure> {
        let mut found = Vec::new();
        for id in self.engine.formation_ids().await? {
            found.push(self.engine.formation_status(&id).await?);
        }
        Ok(found)
    }

    /// The one formation that `wanted` accepts and, if given, whose ID starts
    /// with `prefix`.
    pub async fn select(&self, prefix: Option<&str>, what: &str, wanted: impl Fn(&FormationStatus) -> bool) -> Result<FormationStatus, Failure> {
        let mut found = self.formations().await?;
        found.retain(|s| wanted(s) && prefix.is_none_or(|p| s.formation_id.starts_with(p)));
        match (found.len(), found.pop()) {
            (1, Some(one)) => Ok(one),
            (0, _) => Err(Failure::new(format!("there is no {what}; see 'circle list'"))),
            (n, _) => Err(Failure::new(format!("there are {n} of them; choose one with --circle and the first characters of its ID from 'circle list'"))),
        }
    }

    /// The member of an active Circle, with the names of all members.
    pub async fn member(&self, prefix: Option<&str>) -> Result<(CircleMember, HashMap<String, String>), Failure> {
        let mut usable = Vec::new();
        for status in self.formations().await? {
            if status.stage == FormationStage::Activated && self.phase(&status).await? != Some(Phase::Erased) {
                usable.push(status.formation_id);
            }
        }
        let status = self.select(prefix, "Circle to talk in", |s| usable.contains(&s.formation_id)).await?;
        self.check_origin(&status)?;
        let names = status.slots.iter().filter_map(|s| Some((s.member_id.clone()?, s.display_label.clone()))).collect();
        let member = CircleMember::open(self.engine.clone(), self.client.clone(), formation_id(&status)?, self.keys.clone()).await?;
        Ok((member, names))
    }

    /// Where the Circle of a formation stands, once it has a CircleID.
    pub async fn phase(&self, status: &FormationStatus) -> Result<Option<Phase>, Failure> {
        let Some(circle) = status.circle_id.clone() else { return Ok(None) };
        Ok(Some(self.engine.call(move |mls| mls.status(&circle)).await?.phase))
    }
}

pub fn formation_id(status: &FormationStatus) -> Result<FormationId, Failure> {
    FormationId::parse(&status.formation_id).map_err(|e| Failure::new(e.to_string()))
}
