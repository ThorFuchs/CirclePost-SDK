use circlepost::mls::CircleMlsError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Sdk(#[from] circlepost::Error),
    #[error(transparent)]
    Carrier(#[from] std::io::Error),
    /// Three attempts with a code failed for this person. Somebody may have
    /// used a wrong or an overheard code: ask before
    /// [`crate::FormationHub::continue_code_pairing`].
    #[error("three attempts with a code failed for this person")]
    CodePairingStopped,
}

impl From<CircleMlsError> for Error {
    fn from(e: CircleMlsError) -> Self {
        Error::Sdk(e.into())
    }
}

impl Error {
    /// The reason, if the engine refused what it was given. Other errors
    /// concern this device, such as its storage.
    pub fn refusal(&self) -> Option<String> {
        match self {
            Error::Sdk(circlepost::Error::Engine(
                e @ (CircleMlsError::InvalidInput(_) | CircleMlsError::NotPermitted(_) | CircleMlsError::Formation(_)),
            )) => Some(e.to_string()),
            _ => None,
        }
    }
}
