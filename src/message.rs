use std::{path::PathBuf, time::Duration};

use crate::{Button, Embed, Result};

/// A message to send: text with Markdown, files, embeds, buttons, a poll, a reply.
///
/// ```
/// use nookup::NewMessage;
/// let m = NewMessage::text("**Hello!** The rules are here: https://nookup.me").file("rules.pdf");
/// ```
///
/// A plain `&str` or `String` works wherever a message is expected.
#[derive(Debug, Clone, Default)]
pub struct NewMessage {
    pub(crate) text: String,
    pub(crate) files: Vec<File>,
    pub(crate) reply_to: Option<String>,
    pub(crate) poll: Option<NewPoll>,
    pub(crate) embeds: Vec<Embed>,
    pub(crate) buttons: Vec<Button>,
}

impl NewMessage {
    pub fn text(text: impl Into<String>) -> Self {
        NewMessage { text: text.into(), ..Default::default() }
    }
    /// Adds a file from the disk: image, video, sound or anything else (50 MB each, 10 at most).
    pub fn file(mut self, path: impl Into<PathBuf>) -> Self {
        self.files.push(File::Path(path.into()));
        self
    }
    /// Adds a file made by the bot.
    pub fn bytes(mut self, name: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        self.files.push(File::Bytes(name.into(), bytes.into()));
        self
    }
    /// Adds an embed (5 at most).
    pub fn embed(mut self, embed: Embed) -> Self {
        self.embeds.push(embed);
        self
    }
    /// Adds a button under the message (15 at most).
    pub fn button(mut self, button: Button) -> Self {
        self.buttons.push(button);
        self
    }
    /// Id of the message to answer.
    pub fn reply_to(mut self, message_id: impl Into<String>) -> Self {
        self.reply_to = Some(message_id.into());
        self
    }
}

impl From<&str> for NewMessage {
    fn from(t: &str) -> Self {
        NewMessage::text(t)
    }
}
impl From<String> for NewMessage {
    fn from(t: String) -> Self {
        NewMessage::text(t)
    }
}
impl From<&String> for NewMessage {
    fn from(t: &String) -> Self {
        NewMessage::text(t.as_str())
    }
}
impl From<Embed> for NewMessage {
    fn from(e: Embed) -> Self {
        NewMessage::default().embed(e)
    }
}
impl From<NewPoll> for NewMessage {
    fn from(p: NewPoll) -> Self {
        NewMessage { poll: Some(p), ..Default::default() }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum File {
    Path(PathBuf),
    Bytes(String, Vec<u8>),
}
impl File {
    pub async fn read(self) -> Result<(String, Vec<u8>)> {
        Ok(match self {
            File::Bytes(name, b) => (name, b),
            File::Path(p) => (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("file".into()), tokio::fs::read(&p).await.map_err(|e| format!("{}: {e}", p.display()))?),
        })
    }
}

/// A poll to send, open for a day unless told otherwise.
///
/// ```
/// use nookup::{NewPoll, PollDuration};
/// let p = NewPoll::new("Movie night?", ["Friday", "Saturday"]).lasting(PollDuration::ThreeDays);
/// ```
#[derive(Debug, Clone)]
pub struct NewPoll {
    pub(crate) question: String,
    pub(crate) options: Vec<String>,
    pub(crate) multiple: bool,
    pub(crate) duration: Duration,
}
impl NewPoll {
    pub fn new<S: Into<String>>(question: impl Into<String>, options: impl IntoIterator<Item = S>) -> Self {
        NewPoll { question: question.into(), options: options.into_iter().map(Into::into).collect(), multiple: false, duration: Duration::from_secs(86400) }
    }
    /// Lets each person choose several options.
    pub fn multiple(mut self) -> Self {
        self.multiple = true;
        self
    }
    pub fn lasting(mut self, d: PollDuration) -> Self {
        self.duration = Duration::from_secs(d as u64);
        self
    }
}

/// Durations accepted by Nookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollDuration {
    OneMinute = 60,
    OneHour = 3600,
    FourHours = 14400,
    EightHours = 28800,
    OneDay = 86400,
    ThreeDays = 259200,
    OneWeek = 604800,
}
