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
    #[error("this is not a pairing code")]
    NotACode,
    #[error("a message has 1 to {} bytes", crate::payload::MAX_TEXT_BYTES)]
    TextLength,
    #[error("this Circle, formation or message does not exist")]
    Unknown,
    #[error("a Circle can be removed once it is closed")]
    NotClosed,
    /// Another program, or a second start of this one, uses the directory.
    #[error("the chat is open already")]
    AlreadyOpen,
    #[error("chat history: {0}")]
    History(#[from] rusqlite::Error),
}

impl From<CircleMlsError> for Error {
    fn from(e: CircleMlsError) -> Self {
        Error::Sdk(e.into())
    }
}

impl Error {
    /// A name for an interface, which has its own words for it.
    pub fn code(&self) -> &'static str {
        match self {
            Error::CodePairingStopped => "codePairingStopped",
            Error::NotACode => "notACode",
            Error::TextLength => "textLength",
            Error::Unknown => "unknown",
            Error::NotClosed => "notClosed",
            Error::AlreadyOpen => "alreadyOpen",
            Error::Carrier(_) => "network",
            Error::Sdk(circlepost::Error::Closed { .. } | circlepost::Error::Leaving) => "closed",
            Error::Sdk(circlepost::Error::PendingRecord { .. }) => "earlierMessagePending",
            Error::Sdk(circlepost::Error::CirclePost(_)) => "server",
            e if e.refusal().is_some() => "refused",
            _ => "failed",
        }
    }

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
