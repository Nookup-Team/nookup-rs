use std::fmt;

/// What a bot is allowed to do. Each one must be turned on in the developer portal, under Bot > Permissions,
/// then declared in the code with [`Bot::permissions`](crate::Bot::permissions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Permission {
    /// Write, reply, edit its messages, add reactions.
    SendMessages,
    SendFiles,
    /// Start a poll and end it.
    CreatePolls,
    /// Receive every message, and read the history. Without it, the bot only gets its commands, mentions and replies.
    ReadAllMessages,
    /// Enter a call, speak, play sound and move in the room.
    JoinCalls,
    /// Share a screen in a call. Needs `JoinCalls` too.
    ShareScreen,
    /// Receive the voices and the shared screens of a call. Needs `JoinCalls` too.
    ListenToCalls,
    /// Change the place and use the speaker, if the room chief allows it too.
    ManageRooms,
    /// Delete the messages of others, if the group owner allows it too.
    DeleteMessages,
    /// Write in private to people who share a group with the bot, and receive their answers.
    SendDirectMessages,
    /// Remove people from a group, if the group owner allows it too.
    RemoveMembers,
    /// Ban people from a group and unban them, if the group owner allows it too.
    BanMembers,
    /// Mute people in a group and unmute them, if the group owner allows it too.
    MuteMembers,
}

impl Permission {
    /// Every permission. Declare only what your bot uses: each one must be turned on in the portal.
    pub const ALL: [Permission; 13] =
        [Self::SendMessages, Self::SendFiles, Self::CreatePolls, Self::ReadAllMessages, Self::JoinCalls, Self::ShareScreen, Self::ListenToCalls, Self::ManageRooms, Self::DeleteMessages, Self::SendDirectMessages, Self::RemoveMembers, Self::BanMembers, Self::MuteMembers];

    /// Its name in the API, such as `share_screen`.
    pub fn key(self) -> &'static str {
        match self {
            Self::SendMessages => "send_messages",
            Self::SendFiles => "send_files",
            Self::CreatePolls => "create_polls",
            Self::ReadAllMessages => "read_all_messages",
            Self::JoinCalls => "join_calls",
            Self::ShareScreen => "share_screen",
            Self::ListenToCalls => "listen_to_calls",
            Self::ManageRooms => "manage_rooms",
            Self::DeleteMessages => "delete_messages",
            Self::SendDirectMessages => "send_direct_messages",
            Self::RemoveMembers => "remove_members",
            Self::BanMembers => "ban_members",
            Self::MuteMembers => "mute_members",
        }
    }
    pub(crate) fn bit(self) -> u32 {
        1 << self as u32
    }
}
impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SendMessages => "Send messages",
            Self::SendFiles => "Send files",
            Self::CreatePolls => "Create polls",
            Self::ReadAllMessages => "Read all messages",
            Self::JoinCalls => "Join calls",
            Self::ShareScreen => "Share a screen",
            Self::ListenToCalls => "Listen to calls",
            Self::ManageRooms => "Manage rooms",
            Self::DeleteMessages => "Delete messages",
            Self::SendDirectMessages => "Send direct messages",
            Self::RemoveMembers => "Remove members",
            Self::BanMembers => "Ban members",
            Self::MuteMembers => "Mute members",
        })
    }
}
