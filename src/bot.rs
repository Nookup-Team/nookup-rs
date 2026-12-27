use std::{
    collections::HashMap,
    future::Future,
    ops::Deref,
    pin::Pin,
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use futures_util::StreamExt;
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};
use tokio_tungstenite::{connect_async, tungstenite::Message as Ws};

use crate::{
    call::{Call, Entry},
    http::{socket_error, Http},
    model::*,
    interaction::{handler, Interaction},
    slash::Slash,
    Error, NewMessage, Permission, Result,
};

const API: &str = "https://nookup.me/api/bot/v1";

pub(crate) type Handler<A> = Arc<dyn Fn(A) -> Pin<Box<dyn Future<Output = Result> + Send>> + Send + Sync>;
pub(crate) fn boxed<A, F, Fut>(f: F) -> Handler<A>
where
    F: Fn(A) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result> + Send + 'static,
{
    Arc::new(move |a| Box::pin(f(a)))
}

/// Your bot. Give it commands, then call [`Bot::run`].
///
/// ```no_run
/// use nookup::{Bot, Permission};
///
/// #[tokio::main]
/// async fn main() -> nookup::Result {
///     let mut bot = Bot::from_env()?;
///     bot.permissions([Permission::SendMessages]);
///     bot.command("ping", |ctx| async move {
///         ctx.reply("Pong!").await?;
///         Ok(())
///     });
///     bot.run().await
/// }
/// ```
pub struct Bot {
    client: Client,
    commands: HashMap<String, Handler<Context>>,
    /// Name, description sent to Nookup, function.
    slash: Vec<(String, serde_json::Value, Handler<Interaction>)>,
    buttons: HashMap<String, Handler<Interaction>>,
    modals: HashMap<String, Handler<Interaction>>,
    messages: Vec<Handler<Context>>,
    directs: Vec<Handler<DirectContext>>,
    ready: Vec<Handler<Client>>,
    events: Vec<Handler<(Client, Event)>>,
    errors: Option<Arc<dyn Fn(Error) + Send + Sync>>,
    status: Option<Status>,
    declared: Option<Vec<Permission>>,
    fatal: mpsc::UnboundedSender<Error>,
}

impl Bot {
    /// A bot with the token given by the developer portal.
    pub fn new(token: &str) -> Result<Bot> {
        let http = Http::new(token, &std::env::var("NOOKUP_API").unwrap_or(API.into()))?;
        http.declare(0);
        Ok(Bot { declared: None, status: None, fatal: mpsc::unbounded_channel().0, client: Client { http, me: Default::default(), calls: Default::default() }, commands: HashMap::new(), slash: Vec::new(), buttons: HashMap::new(), modals: HashMap::new(), messages: Vec::new(), directs: Vec::new(), ready: Vec::new(), events: Vec::new(), errors: None })
    }

    /// Reads the token from `NOOKUP_TOKEN`, in the environment or in a `.env` file next to the bot.
    pub fn from_env() -> Result<Bot> {
        let file = || {
            let text = std::fs::read_to_string(".env").ok()?;
            text.lines().find_map(|l| l.trim().strip_prefix("NOOKUP_TOKEN=").map(|v| v.trim().trim_matches(['"', '\'']).to_string()))
        };
        let token = std::env::var("NOOKUP_TOKEN").ok().or_else(file).filter(|t| !t.is_empty());
        Bot::new(&token.ok_or_else(|| Error::Config("NOOKUP_TOKEN is missing. Put the token of your bot in this environment variable or in a .env file.".into()))?)
    }

    /// Declares what the bot uses. Turn on the same permissions in the developer portal, under Bot > Permissions:
    /// if one is off, the bot stops as soon as it starts and says which one.
    ///
    /// ```no_run
    /// # use nookup::{Bot, Permission};
    /// # let mut bot = Bot::from_env().unwrap();
    /// bot.permissions([Permission::SendMessages, Permission::JoinCalls, Permission::ShareScreen]);
    /// ```
    pub fn permissions(&mut self, list: impl IntoIterator<Item = Permission>) -> &mut Self {
        let list: Vec<_> = list.into_iter().collect();
        self.client.http.declare(list.iter().fold(0, |bits, p| bits | p.bit()));
        self.declared = Some(list);
        self
    }

    /// Access to the API without waiting for an event.
    pub fn client(&self) -> Client {
        self.client.clone()
    }

    /// Runs when someone writes the prefix followed by this name, such as `!play`. Capital letters do not matter.
    pub fn command<F, Fut>(&mut self, name: &str, f: F) -> &mut Self
    where
        F: Fn(Context) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result> + Send + 'static,
    {
        self.commands.insert(name.to_lowercase(), boxed(f));
        self
    }
    /// A command shown in the menu that opens when someone types `/`. Add its options, then call [`Slash::run`].
    /// The bot sends its list to Nookup by itself each time it connects.
    ///
    /// ```no_run
    /// # use nookup::{Bot, Permission};
    /// # let mut bot = Bot::from_env().unwrap();
    /// bot.slash("play", "Plays a track")
    ///     .text("title", "Title or link")
    ///     .integer("volume", "From 0 to 100").optional()
    ///     .run(|ctx| async move { ctx.reply(format!("Playing {}", ctx.text("title"))).await });
    /// ```
    pub fn slash(&mut self, name: &str, description: &str) -> Slash<'_> {
        Slash::new(self, name, description)
    }
    /// Runs when someone clicks a [`Button`](crate::Button) with this id, or with this id followed by `:` and anything else.
    ///
    /// ```no_run
    /// # use nookup::{Bot, Button, NewMessage};
    /// # let mut bot = Bot::from_env().unwrap();
    /// bot.command("poke", |ctx| async move {
    ///     ctx.reply(NewMessage::text("Click!").button(Button::new("poke:1", "Poke"))).await?;
    ///     Ok(())
    /// });
    /// bot.button("poke", |ctx| async move { ctx.reply(format!("{} poked number {}", ctx.user.name, ctx.arg)).await });
    /// ```
    pub fn button<F, Fut, T>(&mut self, id: &str, f: F) -> &mut Self
    where
        F: Fn(Interaction) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        self.buttons.insert(id.into(), handler(f));
        self
    }
    /// Runs when someone fills in a [`Modal`](crate::Modal) with this id, or with this id followed by `:` and anything else.
    pub fn modal<F, Fut, T>(&mut self, id: &str, f: F) -> &mut Self
    where
        F: Fn(Interaction) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        self.modals.insert(id.into(), handler(f));
        self
    }
    fn interact(&self, kind: &str, handlers: &HashMap<String, Handler<Interaction>>, i: Interaction) {
        match handlers.get(&i.name) {
            Some(h) => self.start(h, i),
            None if self.events.is_empty() => {
                eprintln!("[nookup] Nothing answers the {kind} \"{0}\". Add bot.{kind}(\"{0}\", ...) to your code.", i.name);
                tokio::spawn(async move { i.client.http.finish_interaction(&i.group_id(), &i.id, true).await });
            }
            None => {}
        }
    }
    pub(crate) fn add_slash(&mut self, name: String, command: serde_json::Value, handler: Handler<Interaction>) {
        self.slash.retain(|(n, ..)| *n != name);
        self.slash.push((name, command, handler));
    }
    pub(crate) fn slash_list(&self) -> Vec<serde_json::Value> {
        self.slash.iter().map(|(_, c, _)| c.clone()).collect()
    }
    /// Runs for every message the bot receives that is not one of its commands.
    ///
    /// Without the "Read all messages" permission, that means messages starting with the prefix, mentions and replies to the bot.
    pub fn on_message<F, Fut>(&mut self, f: F) -> &mut Self
    where
        F: Fn(Context) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result> + Send + 'static,
    {
        self.messages.push(boxed(f));
        self
    }
    /// Runs when someone writes to the bot in private. It needs the "Send direct messages" permission.
    ///
    /// ```no_run
    /// # use nookup::Bot;
    /// # let mut bot = Bot::from_env().unwrap();
    /// bot.on_direct_message(|dm| async move {
    ///     dm.reply(format!("You wrote: {}", dm.message.text)).await?;
    ///     Ok(())
    /// });
    /// ```
    pub fn on_direct_message<F, Fut>(&mut self, f: F) -> &mut Self
    where
        F: Fn(DirectContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result> + Send + 'static,
    {
        self.directs.push(boxed(f));
        self
    }
    /// Status the bot takes when it connects.
    ///
    /// ```no_run
    /// # use nookup::{Bot, Status};
    /// # let mut bot = Bot::from_env().unwrap();
    /// bot.status(Status::Dnd);
    /// ```
    ///
    /// Later, use [`Client::set_status`].
    pub fn status(&mut self, status: Status) -> &mut Self {
        self.status = Some(status);
        self
    }
    /// Runs once the bot is connected, and again after each new connection.
    pub fn on_ready<F, Fut>(&mut self, f: F) -> &mut Self
    where
        F: Fn(Client) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result> + Send + 'static,
    {
        self.ready.push(boxed(f));
        self
    }
    /// Runs for everything else: votes, reactions, arrivals, calls… See [`Event`].
    pub fn on_event<F, Fut>(&mut self, f: F) -> &mut Self
    where
        F: Fn(Client, Event) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result> + Send + 'static,
    {
        self.events.push(boxed(move |(c, e)| f(c, e)));
        self
    }
    /// Receives the errors returned by your functions. They are written to the console otherwise.
    pub fn on_error(&mut self, f: impl Fn(Error) + Send + Sync + 'static) -> &mut Self {
        self.errors = Some(Arc::new(f));
        self
    }

    fn start<A: Send + 'static>(&self, h: &Handler<A>, a: A) {
        let (work, errors, fatal) = (h(a), self.errors.clone(), self.fatal.clone());
        tokio::spawn(async move {
            if let Err(e) = work.await {
                if e.is_permission() {
                    let _ = fatal.send(e);
                    return;
                }
                match errors {
                    Some(f) => f(e),
                    None => eprintln!("[nookup] {e}"),
                }
            }
        });
    }

    fn dispatch(&self, e: Event) {
        match &e {
            Event::Ready { bot, .. } => {
                // Hosting panels wait for this line to show the bot as started.
                println!("[nookup] Connected as {} (@{}), in {} group(s).", bot.name, bot.username, bot.group_count);
                *self.client.me.write().unwrap_or_else(|e| e.into_inner()) = Some(bot.clone());
                if !self.slash.is_empty() || bot.command_count > 0 {
                    let (http, list, fatal) = (self.client.http.clone(), self.slash_list(), self.fatal.clone());
                    tokio::spawn(async move {
                        match http.set_commands(&list).await {
                            // A mistake in the code: better to stop than to run without commands.
                            Err(e) if e.code() == Some("invalid_commands") => drop(fatal.send(e)),
                            Err(e) => eprintln!("[nookup] The / commands could not be sent: {e}"),
                            Ok(()) => {}
                        }
                    });
                }
                if let Some(s) = self.status.filter(|s| *s != bot.status) {
                    let client = self.client.clone();
                    tokio::spawn(async move {
                        if let Err(e) = client.set_status(s).await {
                            eprintln!("[nookup] The status could not be changed: {e}");
                        }
                    });
                }
                self.ready.iter().for_each(|h| self.start(h, self.client.clone()));
            }
            Event::Message(m) => {
                let prefix = self.client.me().map(|b| b.prefix).unwrap_or_default();
                let line = m.text.strip_prefix(prefix.as_str()).filter(|_| !prefix.is_empty()).map(str::trim_start);
                let (name, rest) = line.map(|l| l.split_once(char::is_whitespace).unwrap_or((l, ""))).unwrap_or_default();
                let ctx = |rest: &str| Context { group: self.client.group(&m.group_id), message: m.clone(), rest: rest.trim().into(), args: rest.split_whitespace().map(Into::into).collect() };
                match self.commands.get(&name.to_lowercase()).filter(|_| !name.is_empty()) {
                    Some(h) => self.start(h, ctx(rest)),
                    None => self.messages.iter().for_each(|h| self.start(h, ctx(&m.text))),
                }
            }
            Event::DirectMessage(m) => self.directs.iter().for_each(|h| self.start(h, DirectContext { client: self.client.clone(), message: m.clone() })),
            Event::Command(u) => {
                if let Some((.., h)) = self.slash.iter().find(|(n, ..)| *n == u.command) {
                    self.start(h, Interaction::new(self.client.group(&u.group_id), u.id.clone(), &u.command, u.user.clone(), None, u.options.clone()));
                }
            }
            Event::Button(c) => self.interact("button", &self.buttons, Interaction::new(self.client.group(&c.group_id), c.id.clone(), &c.button, c.user.clone(), c.message.clone(), HashMap::new())),
            Event::Modal(c) => self.interact("modal", &self.modals, Interaction::new(self.client.group(&c.group_id), c.id.clone(), &c.modal, c.user.clone(), c.message.clone(), c.values.clone())),
            _ => {}
        }
        self.events.iter().for_each(|h| self.start(h, (self.client.clone(), e.clone())));
    }

    /// Connects the bot and keeps it connected. Returns only if it can no longer work: missing permission, wrong token, suspended bot,
    /// or the same bot started somewhere else.
    pub async fn run(&mut self) -> Result {
        let Some(list) = &self.declared else {
            return Err(Error::Config("Declare what your bot uses before bot.run(), for example: bot.permissions([Permission::SendMessages]); then turn on the same permissions in the developer portal.".into()));
        };
        let path = format!("/gateway?permissions={}", list.iter().map(|p| p.key()).collect::<Vec<_>>().join(","));
        let (fatal, mut stop) = mpsc::unbounded_channel();
        self.fatal = fatal;
        let mut wait = 1;
        loop {
            let end = tokio::select! {
                Some(e) = stop.recv() => return Err(e),
                end = self.listen(&path, &mut wait) => end,
            };
            match end {
                Err(e) if e.is_permission() => return Err(e),
                Err(Error::Api(e)) if ["missing_token", "invalid_token", "bot_suspended"].contains(&e.code.as_str()) => return Err(Error::Api(e)),
                Err(e @ Error::Config(_)) => return Err(e),
                Err(e) => {
                    if let Error::Api(a) = &e {
                        wait = wait.max(a.retry_after.unwrap_or(0.0).ceil() as u64);
                    }
                    eprintln!("[nookup] Disconnected: {e}. New attempt in {wait} s.");
                }
                Ok(()) => {}
            }
            // Random delay: after an outage, all bots would come back at the same second.
            sleep(Duration::from_millis(wait * 1000 + u64::from(rand::random::<u16>()) % 1000)).await;
            wait = (wait * 2).min(60);
        }
    }

    async fn listen(&self, path: &str, wait: &mut u64) -> Result {
        let (mut ws, _) = timeout(Duration::from_secs(20), connect_async(self.client.http.socket(path)?)).await.map_err(|_| Error::Network("no answer".into()))?.map_err(socket_error)?;
        loop {
            // Nookup pings every 25 seconds: a longer silence means the line is cut.
            let m = timeout(Duration::from_secs(70), ws.next()).await.map_err(|_| Error::Network("the connection was silent for too long".into()))?;
            match m {
                Some(Ok(Ws::Text(t))) => {
                    *wait = 1;
                    // An event added by a later version of Nookup is ignored.
                    if let Ok(e) = serde_json::from_str::<Event>(&t) {
                        self.dispatch(e);
                    }
                }
                Some(Ok(Ws::Close(c))) => {
                    return Err(match c.map(|c| u16::from(c.code)) {
                        Some(4003) => Error::Config("This bot was started somewhere else with the same token. Only one can run at a time.".into()),
                        Some(4004) => Error::Config("The token of this bot was changed. Use the new one.".into()),
                        Some(4005) => Error::Config("This bot has been suspended by the Nookup team.".into()),
                        Some(4006) => Error::Config("This bot was deleted.".into()),
                        Some(4007) => return Ok(()),
                        _ => Error::Network("connection closed".into()),
                    })
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(Error::Network(e.to_string())),
                None => return Err(Error::Network("connection closed".into())),
            }
        }
    }
}

/// The bot, seen from your functions. Cheap to clone.
#[derive(Clone)]
pub struct Client {
    pub http: Http,
    me: Arc<RwLock<Option<Me>>>,
    calls: Arc<Mutex<HashMap<String, Call>>>,
}
impl Client {
    /// The bot as it was at its last connection. [`Http::me`] asks Nookup for up-to-date values.
    pub fn me(&self) -> Option<Me> {
        self.me.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// Changes the status of the bot. It stays until the next change, even after a restart.
    ///
    /// Everyone in the groups of the bot is told, so Nookup accepts 5 changes in a row, then one every 30 seconds.
    pub async fn set_status(&self, status: Status) -> Result<Me> {
        self.http.set_status(status).await
    }
    /// Writes in private to someone who shares a group with the bot. `user` is an id, such as `ctx.author().id`.
    pub async fn send_direct(&self, user: &str, message: impl Into<NewMessage>) -> Result<DirectMessage> {
        self.http.send_direct_message(user, message).await
    }
    pub fn group(&self, id: &str) -> GroupRef {
        GroupRef { client: self.clone(), id: id.into() }
    }
}

/// A group where the bot can act.
#[derive(Clone)]
pub struct GroupRef {
    pub client: Client,
    pub id: String,
}
impl GroupRef {
    /// Sends a text, a [`NewMessage`] with files, or a [`NewPoll`](crate::NewPoll).
    pub async fn send(&self, message: impl Into<NewMessage>) -> Result<Message> {
        self.client.http.send_message(&self.id, message).await
    }
    /// Replaces a message of the bot: its text, its embeds and its buttons.
    pub async fn edit(&self, message_id: &str, message: impl Into<NewMessage>) -> Result<Message> {
        self.client.http.edit_message(&self.id, message_id, message).await
    }
    pub async fn delete(&self, message_id: &str) -> Result {
        self.client.http.delete_message(&self.id, message_id).await
    }
    pub async fn typing(&self) -> Result {
        self.client.http.typing(&self.id).await
    }
    pub async fn info(&self) -> Result<Group> {
        self.client.http.group(&self.id).await
    }
    pub async fn members(&self) -> Result<Vec<Member>> {
        self.client.http.members(&self.id).await
    }
    /// Removes someone from the group, from their id. The bot needs [`Permission::RemoveMembers`](crate::Permission::RemoveMembers), and the agreement of the group owner.
    pub async fn remove_member(&self, user_id: &str) -> Result {
        self.client.http.remove_member(&self.id, user_id).await
    }
    /// People banned from the group. The bot needs [`Permission::BanMembers`](crate::Permission::BanMembers), and the agreement of the group owner.
    pub async fn bans(&self) -> Result<Vec<Ban>> {
        self.client.http.bans(&self.id).await
    }
    /// Bans someone from the group, from their id: nobody can add them again before the end of the ban.
    /// The duration goes from one minute to one year. `None` for no time limit.
    /// The bot needs [`Permission::BanMembers`](crate::Permission::BanMembers), and the agreement of the group owner.
    pub async fn ban_member(&self, user_id: &str, duration: impl Into<Option<Duration>>) -> Result {
        self.client.http.ban_member(&self.id, user_id, duration).await
    }
    pub async fn unban_member(&self, user_id: &str) -> Result {
        self.client.http.unban_member(&self.id, user_id).await
    }
    /// Stops someone from writing, reacting and speaking in the group. The duration works like in `ban_member`.
    /// The bot needs [`Permission::MuteMembers`](crate::Permission::MuteMembers), and the agreement of the group owner.
    pub async fn mute_member(&self, user_id: &str, duration: impl Into<Option<Duration>>) -> Result {
        self.client.http.mute_member(&self.id, user_id, duration).await
    }
    pub async fn unmute_member(&self, user_id: &str) -> Result {
        self.client.http.unmute_member(&self.id, user_id).await
    }
    pub async fn leave(&self) -> Result {
        self.client.http.leave_group(&self.id).await
    }
    /// Joins the call of the group, or returns the one the bot is already in. Someone must have started it.
    pub async fn join_call(&self) -> Result<Call> {
        self.enter(Entry::Normal).await
    }
    /// Like `join_call`, but the bot comes in with its headset off: it hears nothing until [`Call::set_deafened`].
    /// People in the call are told that it listens only then.
    pub async fn join_call_deafened(&self) -> Result<Call> {
        self.enter(Entry::Deafened).await
    }
    /// Like `join_call`, but only to use the speaker of the room: the bot takes no seat and is not shown in the room.
    /// It hears nothing, and only what it plays with [`Call::speaker_live`] is heard. Needs [`Permission::ManageRooms`].
    ///
    /// If the bot is already in the call, it stays as it is.
    pub async fn join_call_for_speaker(&self) -> Result<Call> {
        self.enter(Entry::Speaker).await
    }
    async fn enter(&self, entry: Entry) -> Result<Call> {
        if let Some(c) = self.call() {
            return Ok(c);
        }
        let call = Call::join(self.client.http.clone(), self.id.clone(), entry).await?;
        self.client.calls.lock().unwrap_or_else(|e| e.into_inner()).insert(self.id.clone(), call.clone());
        Ok(call)
    }
    /// The call the bot is in, if any.
    pub fn call(&self) -> Option<Call> {
        let mut calls = self.client.calls.lock().unwrap_or_else(|e| e.into_inner());
        calls.retain(|_, c| !c.is_closed());
        calls.get(&self.id).cloned()
    }
}

#[derive(Clone)]
pub struct DirectContext {
    pub client: Client,
    pub message: DirectMessage,
}
impl DirectContext {
    pub async fn reply(&self, message: impl Into<NewMessage>) -> Result<DirectMessage> {
        let m: NewMessage = message.into();
        self.send(m.reply_to(&self.message.id)).await
    }
    /// Writes in the conversation, without quoting the message.
    pub async fn send(&self, message: impl Into<NewMessage>) -> Result<DirectMessage> {
        self.client.send_direct(&self.message.user.id, message).await
    }
    pub async fn typing(&self) -> Result {
        self.client.http.direct_typing(&self.message.user.id).await
    }
    pub fn author(&self) -> &User {
        &self.message.author
    }
}

/// A message received by the bot. It also has every function of [`GroupRef`].
#[derive(Clone)]
pub struct Context {
    group: GroupRef,
    pub message: Message,
    /// What follows the name of the command.
    pub rest: String,
    /// The same, cut at each space.
    pub args: Vec<String>,
}
impl Context {
    pub async fn reply(&self, message: impl Into<NewMessage>) -> Result<Message> {
        let m: NewMessage = message.into();
        self.send(m.reply_to(&self.message.id)).await
    }
    /// Deletes the message. The bot needs [`Permission::DeleteMessages`](crate::Permission::DeleteMessages), and the agreement of the group owner.
    pub async fn delete_message(&self) -> Result {
        self.client.http.need(crate::Permission::DeleteMessages)?;
        self.delete(&self.message.id).await
    }
    pub async fn react(&self, emoji: &str) -> Result {
        self.client.http.react(&self.id, &self.message.id, emoji).await
    }
    pub fn author(&self) -> &User {
        &self.message.author
    }
    /// True if the author owns the group.
    pub async fn author_is_owner(&self) -> Result<bool> {
        Ok(self.info().await?.owner_id.as_deref() == Some(&self.message.author.id))
    }
    /// True if the author is an admin of the group, or its owner.
    pub async fn author_is_admin(&self) -> Result<bool> {
        Ok(self.info().await?.moderated_by(&self.message.author))
    }
}
impl Deref for Context {
    type Target = GroupRef;
    fn deref(&self) -> &GroupRef {
        &self.group
    }
}
