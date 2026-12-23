use std::fmt;

use crate::Permission;

/// Everything that can go wrong. Every function of the crate returns this type.
#[non_exhaustive]
pub enum Error {
    /// Nookup refused the request. `code` is stable and listed in the documentation; `message` explains it in English.
    Api(ApiError),
    /// Nookup could not be reached.
    Network(String),
    /// Something is missing or wrong in the bot's setup, such as the token.
    Config(String),
    /// A sound or a video could not be read or sent.
    Media(String),
    /// The call is over, or the bot has left it.
    CallClosed,
    /// The room chief has not allowed this bot to manage the room.
    NotRoomManager,
    /// The code uses something it has not declared with [`Bot::permissions`](crate::Bot::permissions).
    MissingPermission(Permission),
    /// Any other error raised by your own code.
    Other(String),
}

/// An error answered by the API.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub status: u16,
    /// Seconds to wait before trying again, for errors about speed.
    #[serde(default)]
    pub retry_after: Option<f64>,
    /// Give this number to the Nookup team if you report a problem.
    #[serde(default)]
    pub request_id: Option<String>,
}

impl Error {
    /// A permission is missing, in the code or in the portal: the bot stops rather than work halfway.
    pub(crate) fn is_permission(&self) -> bool {
        matches!(self, Error::MissingPermission(_)) || matches!(self.code(), Some("missing_permission" | "missing_permissions" | "missing_read_permission" | "invalid_permissions" | "verification_required"))
    }
    /// The code of an API error, for example `Some("group_not_found")`.
    pub fn code(&self) -> Option<&str> {
        match self {
            Error::Api(e) => Some(&e.code),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Api(e) => {
                write!(f, "{} ({}, HTTP {})", e.message, e.code, e.status)?;
                e.request_id.as_ref().map_or(Ok(()), |id| write!(f, " [request {id}]"))
            }
            Error::Network(m) => write!(f, "Nookup could not be reached: {m}"),
            Error::Config(m) | Error::Media(m) | Error::Other(m) => f.write_str(m),
            Error::CallClosed => f.write_str("The call is over, or the bot has left it."),
            Error::NotRoomManager => f.write_str("The room chief has not allowed this bot to manage the room."),
            Error::MissingPermission(p) => {
                write!(f, "This bot uses the \"{p}\" permission without declaring it. Add Permission::{p:?} to bot.permissions([...]) in your code, and turn it on in the developer portal.")
            }
        }
    }
}
impl std::error::Error for Error {}
/// The same text as `Display`: this is what Rust prints when `main` returns an error.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Other(e.to_string())
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Other(e.to_string())
    }
}
impl From<std::num::ParseIntError> for Error {
    fn from(e: std::num::ParseIntError) -> Self {
        Error::Other(e.to_string())
    }
}
impl From<Box<dyn std::error::Error + Send + Sync>> for Error {
    fn from(e: Box<dyn std::error::Error + Send + Sync>) -> Self {
        Error::Other(e.to_string())
    }
}
impl From<String> for Error {
    fn from(e: String) -> Self {
        Error::Other(e)
    }
}
impl From<&str> for Error {
    fn from(e: &str) -> Self {
        Error::Other(e.into())
    }
}

pub type Result<T = ()> = std::result::Result<T, Error>;
