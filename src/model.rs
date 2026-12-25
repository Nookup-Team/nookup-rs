use serde::Deserialize;

/// Status of a member, or of the bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Status {
    /// Green.
    #[default]
    Online,
    /// Yellow.
    Idle,
    /// Do not disturb: red.
    Dnd,
    /// The bot works, but looks offline.
    Invisible,
    /// Never chosen by a bot: only read on members.
    #[serde(other)]
    Offline,
}

/// The bot itself.
#[derive(Debug, Clone, Deserialize)]
pub struct Me {
    /// Status chosen by the bot.
    #[serde(default)]
    pub status: Status,
    pub id: String,
    pub username: String,
    pub name: String,
    pub bio: String,
    pub prefix: String,
    pub avatar_url: Option<String>,
    pub public: bool,
    pub verified: bool,
    pub group_count: u32,
    /// `None` once the bot is verified: no limit.
    pub group_limit: Option<u32>,
    pub permissions: Permissions,
    /// `/` commands known by Nookup.
    #[serde(default)]
    pub command_count: u32,
    /// Milliseconds since 1970, like every date of the API.
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Permissions {
    pub send_messages: bool,
    pub send_files: bool,
    pub create_polls: bool,
    pub read_all_messages: bool,
    pub join_calls: bool,
    pub share_screen: bool,
    pub listen_to_calls: bool,
    pub manage_rooms: bool,
    pub delete_messages: bool,
    pub send_direct_messages: bool,
    pub remove_members: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    pub name: String,
    pub bot: bool,
    #[serde(default)]
    pub deleted: bool,
    pub avatar_url: Option<String>,
}

impl User {
    /// Text that notifies this person once sent in a message.
    pub fn mention(&self) -> String {
        format!("@{}", self.username)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub owner_id: Option<String>,
    pub created_at: i64,
    /// People only: bots are counted in `bot_count`.
    pub member_count: u32,
    pub bot_count: u32,
    pub in_call: bool,
    /// What the bot can do here: the group owner can turn permissions off.
    #[serde(default)]
    pub permissions: Permissions,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Member {
    #[serde(flatten)]
    pub user: User,
    pub online: bool,
    /// [`Status::Offline`] also covers people who are invisible.
    #[serde(default)]
    pub status: Status,
    pub owner: bool,
    pub joined_at: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    pub id: String,
    pub group_id: String,
    pub author: User,
    pub text: String,
    pub created_at: i64,
    pub edited_at: Option<i64>,
    pub reply_to: Option<ReplyTo>,
    /// The message mentions the bot or replies to it.
    #[serde(default)]
    pub mentions_me: bool,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    pub poll: Option<Poll>,
    #[serde(default)]
    pub embeds: Vec<crate::Embed>,
    #[serde(default)]
    pub buttons: Vec<crate::Button>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReplyTo {
    pub id: String,
    pub author_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub mime: Option<String>,
    pub kind: Option<String>,
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Poll {
    pub question: String,
    pub multiple: bool,
    pub ends_at: i64,
    pub closed: bool,
    pub voter_count: u32,
    pub options: Vec<PollOption>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PollOption {
    pub id: i64,
    pub text: String,
    pub votes: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CallParticipant {
    #[serde(flatten)]
    pub user: User,
    pub muted: bool,
    pub deafened: bool,
}

/// A track of the bot's own music library, which the speaker of a room can play.
#[derive(Debug, Clone, Deserialize)]
pub struct Track {
    pub id: String,
    pub name: String,
    /// Seconds.
    #[serde(default)]
    pub duration: Option<f64>,
}

/// A private message between the bot and someone.
#[derive(Debug, Clone, Deserialize)]
pub struct DirectMessage {
    pub id: String,
    /// The person the bot talks with, whoever wrote the message.
    pub user: User,
    pub author: User,
    /// Empty when the message only contains files.
    pub text: String,
    pub created_at: i64,
    pub edited_at: Option<i64>,
    pub reply_to: Option<ReplyTo>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
}

/// What happens in the groups of the bot. Use it with [`Bot::on_event`](crate::Bot::on_event).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "event", content = "data")]
#[non_exhaustive]
pub enum Event {
    #[serde(rename = "ready")]
    Ready { bot: Me, groups: Vec<Group> },
    #[serde(rename = "message.create")]
    Message(Message),
    /// Someone used a `/` command. [`Bot::slash`](crate::Bot::slash) is simpler.
    #[serde(rename = "command.use")]
    Command(crate::CommandUse),
    /// Someone clicked a button. [`Bot::button`](crate::Bot::button) is simpler.
    #[serde(rename = "button.click")]
    Button(crate::ButtonClick),
    /// Someone filled in a window. [`Bot::modal`](crate::Bot::modal) is simpler.
    #[serde(rename = "modal.submit")]
    Modal(crate::ModalSubmit),
    /// Someone wrote to the bot in private. [`Bot::on_direct_message`](crate::Bot::on_direct_message) is simpler.
    #[serde(rename = "direct_message.create")]
    DirectMessage(DirectMessage),
    #[serde(rename = "message.update")]
    MessageUpdate(Message),
    #[serde(rename = "message.delete")]
    MessageDelete { group_id: String, message_id: String },
    #[serde(rename = "reaction.add")]
    ReactionAdd { group_id: String, message_id: String, user: User, emoji: String },
    #[serde(rename = "reaction.remove")]
    ReactionRemove { group_id: String, message_id: String, user: User, emoji: String },
    #[serde(rename = "poll.vote")]
    PollVote {
        group_id: String,
        message_id: String,
        user: User,
        #[serde(default)]
        option_ids: Vec<i64>,
    },
    #[serde(rename = "poll.end")]
    PollEnd { group_id: String, question: Option<String>, winners: Vec<String>, votes: u32 },
    #[serde(rename = "member.join")]
    MemberJoin { group_id: String, members: Vec<User>, added_by: Option<User> },
    #[serde(rename = "member.leave")]
    MemberLeave { group_id: String, member: Option<User>, removed_by: Option<User> },
    #[serde(rename = "group.join")]
    GroupJoin { group: Group, added_by: Option<User> },
    #[serde(rename = "group.leave")]
    GroupLeave { group_id: String },
    #[serde(rename = "group.update")]
    GroupUpdate { group: Group },
    #[serde(rename = "call.start")]
    CallStart { group_id: String, started_by: Option<User> },
    #[serde(rename = "call.update")]
    CallUpdate { group_id: String, participants: Vec<CallParticipant> },
    #[serde(rename = "call.end")]
    CallEnd { group_id: String },
}

impl Event {
    /// The group where it happened.
    pub fn group_id(&self) -> Option<&str> {
        Some(match self {
            Event::Ready { .. } | Event::DirectMessage(_) => return None,
            Event::Message(m) | Event::MessageUpdate(m) => &m.group_id,
            Event::Command(c) => &c.group_id,
            Event::Button(c) => &c.group_id,
            Event::Modal(c) => &c.group_id,
            Event::GroupJoin { group, .. } | Event::GroupUpdate { group } => &group.id,
            Event::MessageDelete { group_id, .. } | Event::ReactionAdd { group_id, .. } | Event::ReactionRemove { group_id, .. } | Event::PollVote { group_id, .. } | Event::PollEnd { group_id, .. }
            | Event::MemberJoin { group_id, .. } | Event::MemberLeave { group_id, .. } | Event::GroupLeave { group_id } | Event::CallStart { group_id, .. } | Event::CallUpdate { group_id, .. } | Event::CallEnd { group_id } => group_id,
        })
    }
}
