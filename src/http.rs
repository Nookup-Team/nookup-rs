use std::{
    path::Path,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::{error::ApiError, model::*, Error, Modal, NewMessage, Permission, Result};

/// What replaces a message. Files and polls stay as they are.
fn content(m: NewMessage) -> Result<Value> {
    if !m.files.is_empty() || m.poll.is_some() {
        return Err("Only the text, the embeds and the buttons of a message can change.".into());
    }
    Ok(json!({ "text": m.text, "embeds": m.embeds, "buttons": m.buttons }))
}

/// Direct access to the API. Most bots only need [`Context`](crate::Context), which knows the current group.
///
/// Requests refused because the bot is too fast wait for the delay given by Nookup, then are sent again.
#[derive(Clone)]
pub struct Http {
    pub(crate) inner: Arc<Inner>,
}
pub(crate) struct Inner {
    client: reqwest::Client,
    pub base: String,
    pub token: String,
    declared: AtomicU32,
}

/// Longest wait accepted before a request is sent again.
const MAX_WAIT: f64 = 30.0;

enum Body {
    None,
    Json(Value),
    Raw(Vec<u8>, String),
}

fn lasting(duration: Option<Duration>) -> Body {
    Body::Json(duration.map_or_else(|| json!({}), |d| json!({ "duration": d.as_secs() })))
}

impl Http {
    pub fn new(token: &str, base: &str) -> Result<Http> {
        let token = token.trim().trim_start_matches("Bot ").to_string();
        if !token.starts_with("nkb_") {
            return Err(Error::Config("This does not look like a Nookup bot token: it starts with \"nkb_\". Copy it from the developer portal.".into()));
        }
        let client = reqwest::Client::builder()
            .user_agent(concat!("nookup-rs/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| Error::Config(e.to_string()))?;
        Ok(Http { inner: Arc::new(Inner { client, base: base.trim_end_matches('/').to_string(), token, declared: AtomicU32::new(u32::MAX) }) })
    }

    pub(crate) fn declare(&self, bits: u32) {
        self.inner.declared.store(bits, Ordering::Relaxed);
    }
    /// Refuses what the code has not declared. Without a [`Bot`](crate::Bot), only Nookup checks.
    pub(crate) fn need(&self, p: Permission) -> Result {
        if self.inner.declared.load(Ordering::Relaxed) & p.bit() == 0 { Err(Error::MissingPermission(p)) } else { Ok(()) }
    }

    async fn send<T: DeserializeOwned>(&self, method: Method, path: &str, body: Body) -> Result<T> {
        let mut tries = 0;
        loop {
            tries += 1;
            let mut r = self.inner.client.request(method.clone(), format!("{}{path}", self.inner.base)).header("authorization", format!("Bot {}", self.inner.token));
            r = match &body {
                Body::None => r,
                Body::Json(v) => r.json(v),
                Body::Raw(bytes, name) => r.header("content-type", "application/octet-stream").header("x-file-name", encode(name)).body(bytes.clone()),
            };
            let rep = match r.send().await {
                Ok(rep) => rep,
                // Only requests that change nothing are sent again: a message must never arrive twice.
                Err(_) if method == Method::GET && tries < 3 => {
                    tokio::time::sleep(Duration::from_millis(500 * tries)).await;
                    continue;
                }
                Err(e) => return Err(Error::Network(e.without_url().to_string())),
            };
            let status = rep.status();
            let bytes = rep.bytes().await.map_err(|e| Error::Network(e.without_url().to_string()))?;
            if status.is_success() {
                let text: &[u8] = if status == StatusCode::NO_CONTENT || bytes.is_empty() { b"null" } else { &bytes };
                return serde_json::from_slice(text).map_err(|e| Error::Network(format!("unexpected answer: {e}")));
            }
            let mut e = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| serde_json::from_value::<ApiError>(v["error"].clone()).ok()).unwrap_or_else(|| ApiError {
                code: "unavailable".into(),
                message: "Nookup is unavailable for now.".into(),
                status: status.as_u16(),
                retry_after: None,
                request_id: None,
            });
            e.status = status.as_u16();
            match e.retry_after {
                Some(wait) if e.code == "rate_limited" && wait <= MAX_WAIT && tries < 6 => tokio::time::sleep(Duration::from_secs_f64(wait.max(0.05) + 0.05)).await,
                _ if status.is_server_error() && method == Method::GET && tries < 3 => tokio::time::sleep(Duration::from_millis(700 * tries)).await,
                _ => return Err(Error::Api(e)),
            }
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.send(Method::GET, path, Body::None).await
    }

    /// The bot: id, name, picture, number of groups, limit, permissions.
    pub async fn me(&self) -> Result<Me> {
        self.get("/me").await
    }
    pub async fn set_bio(&self, bio: &str) -> Result<Me> {
        self.send(Method::PATCH, "/me", Body::Json(json!({ "bio": bio }))).await
    }
    pub async fn set_status(&self, status: Status) -> Result<Me> {
        self.send(Method::PATCH, "/me", Body::Json(json!({ "status": status }))).await
    }
    pub async fn groups(&self) -> Result<Vec<Group>> {
        take(self.get("/me/groups").await?, "groups")
    }
    pub async fn group(&self, group: &str) -> Result<Group> {
        self.get(&format!("/groups/{}", encode(group))).await
    }
    pub async fn leave_group(&self, group: &str) -> Result {
        self.send(Method::DELETE, &format!("/groups/{}", encode(group)), Body::None).await
    }
    pub async fn members(&self, group: &str) -> Result<Vec<Member>> {
        take(self.get(&format!("/groups/{}/members", encode(group))).await?, "members")
    }
    /// Removes someone from a group, from their id. It needs the agreement of the group owner. Never the owner nor another bot.
    pub async fn remove_member(&self, group: &str, user: &str) -> Result {
        self.need(Permission::RemoveMembers)?;
        self.send(Method::DELETE, &format!("/groups/{}/members/{}", encode(group), encode(user)), Body::None).await
    }
    /// People banned from a group. Like every function about bans, it needs the agreement of the group owner.
    pub async fn bans(&self, group: &str) -> Result<Vec<Ban>> {
        self.need(Permission::BanMembers)?;
        take(self.get(&format!("/groups/{}/bans", encode(group))).await?, "bans")
    }
    /// Removes someone from a group, and nobody can add them again before the end of the ban. Never the owner, an admin nor another bot.
    /// The duration goes from one minute to one year. `None` for no time limit.
    pub async fn ban_member(&self, group: &str, user: &str, duration: impl Into<Option<Duration>>) -> Result {
        self.need(Permission::BanMembers)?;
        self.send(Method::PUT, &format!("/groups/{}/bans/{}", encode(group), encode(user)), lasting(duration.into())).await
    }
    pub async fn unban_member(&self, group: &str, user: &str) -> Result {
        self.need(Permission::BanMembers)?;
        self.send(Method::DELETE, &format!("/groups/{}/bans/{}", encode(group), encode(user)), Body::None).await
    }
    /// Stops someone from writing, reacting and speaking in a group. Never the owner, an admin nor another bot. The duration works like in `ban_member`.
    pub async fn mute_member(&self, group: &str, user: &str, duration: impl Into<Option<Duration>>) -> Result {
        self.need(Permission::MuteMembers)?;
        self.send(Method::PUT, &format!("/groups/{}/mutes/{}", encode(group), encode(user)), lasting(duration.into())).await
    }
    pub async fn unmute_member(&self, group: &str, user: &str) -> Result {
        self.need(Permission::MuteMembers)?;
        self.send(Method::DELETE, &format!("/groups/{}/mutes/{}", encode(group), encode(user)), Body::None).await
    }
    pub async fn user(&self, user: &str) -> Result<User> {
        self.get(&format!("/users/{}", encode(user))).await
    }
    /// People in the call of a group. Empty when there is no call.
    pub async fn call_participants(&self, group: &str) -> Result<Vec<CallParticipant>> {
        take(self.get(&format!("/groups/{}/call", encode(group))).await?, "participants")
    }
    pub async fn typing(&self, group: &str) -> Result {
        self.send(Method::POST, &format!("/groups/{}/typing", encode(group)), Body::None).await
    }

    /// Sends a message. Its files are uploaded first.
    pub async fn send_message(&self, group: &str, message: impl Into<NewMessage>) -> Result<Message> {
        self.post_message(group, "messages", message.into()).await
    }
    async fn post_message<T: DeserializeOwned>(&self, group: &str, to: &str, m: NewMessage) -> Result<T> {
        if m.poll.is_some() {
            self.need(Permission::CreatePolls)?;
        } else if !m.text.trim().is_empty() || m.files.is_empty() || !m.embeds.is_empty() || !m.buttons.is_empty() {
            self.need(Permission::SendMessages)?;
        }
        if !m.files.is_empty() {
            self.need(Permission::SendFiles)?;
        }
        let mut ids = Vec::new();
        for f in m.files {
            let (name, bytes) = f.read().await?;
            let a: Value = self.send(Method::POST, &format!("/groups/{}/attachments", encode(group)), Body::Raw(bytes, name)).await?;
            ids.push(a["id"].clone());
        }
        let mut body = json!({ "text": m.text, "embeds": m.embeds, "buttons": m.buttons });
        if !ids.is_empty() {
            body["attachments"] = ids.into();
        }
        if let Some(r) = m.reply_to {
            body["reply_to"] = r.into();
        }
        if let Some(p) = m.poll {
            body = json!({ "poll": { "question": p.question, "options": p.options, "multiple": p.multiple, "duration": p.duration.as_secs() }, "reply_to": body["reply_to"] });
        }
        self.send(Method::POST, &format!("/groups/{}/{to}", encode(group)), Body::Json(body)).await
    }

    /// Writes in private to someone who shares a group with the bot. It accepts text and files.
    pub async fn send_direct_message(&self, user: &str, message: impl Into<NewMessage>) -> Result<DirectMessage> {
        let m: NewMessage = message.into();
        self.need(Permission::SendDirectMessages)?;
        if m.poll.is_some() || !m.embeds.is_empty() || !m.buttons.is_empty() {
            return Err(Error::Config("A direct message accepts text and files, but no poll, embed or button.".into()));
        }
        if !m.files.is_empty() {
            self.need(Permission::SendFiles)?;
        }
        let user = encode(user);
        let mut ids = Vec::new();
        for f in m.files {
            let (name, bytes) = f.read().await?;
            let a: Value = self.send(Method::POST, &format!("/users/{user}/attachments"), Body::Raw(bytes, name)).await?;
            ids.push(a["id"].clone());
        }
        self.send(Method::POST, &format!("/users/{user}/messages"), Body::Json(json!({ "text": m.text, "attachments": ids, "reply_to": m.reply_to }))).await
    }
    pub async fn edit_direct_message(&self, user: &str, message: &str, text: &str) -> Result<DirectMessage> {
        self.send(Method::PATCH, &format!("/users/{}/messages/{}", encode(user), encode(message)), Body::Json(json!({ "text": text }))).await
    }
    pub async fn delete_direct_message(&self, user: &str, message: &str) -> Result {
        self.send(Method::DELETE, &format!("/users/{}/messages/{}", encode(user), encode(message)), Body::None).await
    }
    pub async fn direct_typing(&self, user: &str) -> Result {
        self.send(Method::POST, &format!("/users/{}/typing", encode(user)), Body::None).await
    }

    /// Replaces the `/` commands of the bot. [`Bot::slash`](crate::Bot::slash) does it for you.
    pub async fn set_commands(&self, commands: &[Value]) -> Result {
        self.send::<Value>(Method::PUT, "/me/commands", Body::Json(json!({ "commands": commands }))).await.map(|_| ())
    }
    /// Answers a `/` command, a click or a filled in window, in the group.
    pub async fn reply_interaction(&self, group: &str, id: &str, message: impl Into<NewMessage>) -> Result<Message> {
        take(self.post_message(group, &format!("interactions/{}/reply", encode(id)), message.into()).await?, "message")
    }
    async fn interaction<T: DeserializeOwned>(&self, group: &str, id: &str, action: &str, body: Value) -> Result<T> {
        self.send(Method::POST, &format!("/groups/{}/interactions/{}/{action}", encode(group), encode(id)), Body::Json(body)).await
    }
    /// Answers with a text or embeds that only this person sees.
    pub async fn reply_interaction_private(&self, group: &str, id: &str, message: impl Into<NewMessage>) -> Result {
        self.need(Permission::SendMessages)?;
        let m: NewMessage = message.into();
        if !m.files.is_empty() || m.poll.is_some() || !m.buttons.is_empty() {
            return Err("A private reply only accepts a text and embeds.".into());
        }
        self.interaction::<Value>(group, id, "reply", json!({ "text": m.text, "embeds": m.embeds, "private": true })).await.map(|_| ())
    }
    /// Replaces the message that holds the button.
    pub async fn update_interaction(&self, group: &str, id: &str, message: impl Into<NewMessage>) -> Result<Message> {
        self.need(Permission::SendMessages)?;
        self.interaction(group, id, "update", content(message.into())?).await
    }
    /// Opens a window to fill in.
    pub async fn open_modal(&self, group: &str, id: &str, modal: &Modal) -> Result {
        self.need(Permission::SendMessages)?;
        self.interaction(group, id, "modal", serde_json::to_value(modal)?).await
    }
    /// Tells the app that no answer will come.
    pub async fn finish_interaction(&self, group: &str, id: &str, failed: bool) -> Result {
        self.interaction(group, id, "done", json!({ "failed": failed })).await
    }
    pub async fn message(&self, group: &str, message: &str) -> Result<Message> {
        self.get(&format!("/groups/{}/messages/{}", encode(group), encode(message))).await
    }
    /// Latest messages, newest first (100 at most). Needs the "Read all messages" permission.
    pub async fn history(&self, group: &str, limit: u8, before: Option<&str>) -> Result<Vec<Message>> {
        self.need(Permission::ReadAllMessages)?;
        let before = before.map(|b| format!("&before={}", encode(b))).unwrap_or_default();
        take(self.get(&format!("/groups/{}/messages?limit={limit}{before}", encode(group))).await?, "messages")
    }
    /// Replaces the text, the embeds and the buttons of a message of the bot.
    pub async fn edit_message(&self, group: &str, message: &str, new: impl Into<NewMessage>) -> Result<Message> {
        self.need(Permission::SendMessages)?;
        self.send(Method::PATCH, &format!("/groups/{}/messages/{}", encode(group), encode(message)), Body::Json(content(new.into())?)).await
    }
    /// Deletes a message. For the messages of others, see [`Permission::DeleteMessages`].
    pub async fn delete_message(&self, group: &str, message: &str) -> Result {
        self.send(Method::DELETE, &format!("/groups/{}/messages/{}", encode(group), encode(message)), Body::None).await
    }
    pub async fn react(&self, group: &str, message: &str, emoji: &str) -> Result {
        self.need(Permission::SendMessages)?;
        self.send(Method::PUT, &format!("/groups/{}/messages/{}/reactions", encode(group), encode(message)), Body::Json(json!({ "emoji": emoji }))).await
    }
    pub async fn unreact(&self, group: &str, message: &str, emoji: &str) -> Result {
        self.need(Permission::SendMessages)?;
        self.send(Method::DELETE, &format!("/groups/{}/messages/{}/reactions?emoji={}", encode(group), encode(message), encode(emoji)), Body::None).await
    }
    pub async fn end_poll(&self, group: &str, message: &str) -> Result<Message> {
        self.need(Permission::CreatePolls)?;
        self.send(Method::POST, &format!("/groups/{}/messages/{}/poll/end", encode(group), encode(message)), Body::None).await
    }

    /// The bot's music library, for the speaker of a room.
    pub async fn music(&self) -> Result<Vec<Track>> {
        take(self.get("/me/music").await?, "tracks")
    }
    pub async fn upload_music(&self, path: impl AsRef<Path>) -> Result<Track> {
        self.need(Permission::ManageRooms)?;
        let path = path.as_ref();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.send(Method::POST, "/me/music", Body::Raw(tokio::fs::read(path).await?, name)).await
    }
    pub async fn delete_music(&self, id: &str) -> Result {
        self.send(Method::DELETE, &format!("/me/music/{}", encode(id)), Body::None).await
    }

    /// Address and headers of a WebSocket of the API.
    pub(crate) fn socket(&self, path: &str) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let url = format!("{}{path}", self.inner.base.replacen("http", "ws", 1));
        let mut r = url.into_client_request().map_err(|e| Error::Config(e.to_string()))?;
        let auth = format!("Bot {}", self.inner.token).parse().map_err(|_| Error::Config("The token contains invalid characters.".into()))?;
        r.headers_mut().insert("authorization", auth);
        Ok(r)
    }
}

fn take<T: DeserializeOwned>(mut v: Value, key: &str) -> Result<T> {
    serde_json::from_value(v[key].take()).map_err(|e| Error::Network(format!("unexpected answer: {e}")))
}

/// Percent-encoding of one path segment, query value or header.
pub(crate) fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Error of a refused WebSocket connection, with the reason given by the API.
pub(crate) fn socket_error(e: tokio_tungstenite::tungstenite::Error) -> Error {
    use tokio_tungstenite::tungstenite::Error as Ws;
    match e {
        Ws::Http(r) => {
            let status = r.status().as_u16();
            r.body().as_ref().and_then(|b| serde_json::from_slice::<Value>(b).ok()).and_then(|v| serde_json::from_value::<ApiError>(v["error"].clone()).ok()).map_or_else(
                || Error::Network(format!("HTTP {status}")),
                |mut e| {
                    e.status = status;
                    Error::Api(e)
                },
            )
        }
        e => Error::Network(e.to_string()),
    }
}
