use std::{collections::HashMap, future::Future, ops::Deref, sync::atomic::{AtomicBool, Ordering}, sync::Arc};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    bot::{boxed, Bot, GroupRef},
    model::{Message, User},
    NewMessage, Result,
};

/// Someone used a `/` command of the bot.
#[derive(Debug, Clone, Deserialize)]
pub struct CommandUse {
    pub id: String,
    pub group_id: String,
    pub user: User,
    /// Name of the command, without the `/`.
    pub command: String,
    #[serde(default)]
    pub options: HashMap<String, Value>,
    pub created_at: i64,
    /// The bot can no longer answer after this date: 15 minutes.
    pub expires_at: i64,
}

/// A `/` command being described. Made by [`Bot::slash`], it ends with [`Slash::run`].
///
/// Options are required unless [`Slash::optional`] follows them. Required ones come first.
#[must_use = "the command exists only once run() is called"]
pub struct Slash<'a> {
    bot: &'a mut Bot,
    name: String,
    description: String,
    options: Vec<Value>,
}
impl<'a> Slash<'a> {
    pub(crate) fn new(bot: &'a mut Bot, name: &str, description: &str) -> Self {
        Slash { bot, name: name.trim_start_matches('/').to_lowercase(), description: description.into(), options: Vec::new() }
    }
    fn option(mut self, kind: &str, name: &str, description: &str) -> Self {
        self.options.push(json!({ "name": name.to_lowercase(), "description": description, "type": kind, "required": true }));
        self
    }
    /// A text. Read it with [`SlashContext::text`].
    pub fn text(self, name: &str, description: &str) -> Self {
        self.option("text", name, description)
    }
    /// A whole number. Read it with [`SlashContext::integer`].
    pub fn integer(self, name: &str, description: &str) -> Self {
        self.option("integer", name, description)
    }
    /// A number, with or without decimals. Read it with [`SlashContext::number`].
    pub fn number(self, name: &str, description: &str) -> Self {
        self.option("number", name, description)
    }
    /// Yes or no. Read it with [`SlashContext::boolean`].
    pub fn boolean(self, name: &str, description: &str) -> Self {
        self.option("boolean", name, description)
    }
    /// A member of the group. Read it with [`SlashContext::member`].
    pub fn member(self, name: &str, description: &str) -> Self {
        self.option("user", name, description)
    }
    /// One text among a list. Read it with [`SlashContext::text`].
    pub fn choice<S: Into<String>>(self, name: &str, description: &str, choices: impl IntoIterator<Item = S>) -> Self {
        let mut s = self.option("choice", name, description);
        if let Some(o) = s.options.last_mut() {
            o["choices"] = choices.into_iter().map(Into::into).collect::<Vec<String>>().into();
        }
        s
    }
    /// Makes the option just before optional.
    pub fn optional(mut self) -> Self {
        if let Some(o) = self.options.last_mut() {
            o["required"] = false.into();
        }
        self
    }
    /// What the bot does when someone uses the command.
    pub fn run<F, Fut, T>(self, f: F)
    where
        F: Fn(SlashContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        let f = Arc::new(f);
        let handler = boxed(move |ctx: SlashContext| {
            let f = f.clone();
            async move {
                let (http, group, id, answered) = (ctx.client.http.clone(), ctx.id.clone(), ctx.used.id.clone(), ctx.answered.clone());
                let end = f(ctx).await.map(|_| ());
                if !answered.load(Ordering::Relaxed) {
                    // The app stops waiting for an answer. If it fails, the app gives up by itself.
                    let _ = http.finish_command(&group, &id, end.is_err()).await;
                }
                end
            }
        });
        let command = json!({ "name": self.name, "description": self.description, "options": self.options });
        self.bot.add_slash(self.name, command, handler);
    }
}

/// A use of a `/` command, with everything needed to answer. It also has every function of [`GroupRef`].
#[derive(Clone)]
pub struct SlashContext {
    group: GroupRef,
    /// The use itself: who, when, and the raw options.
    pub used: CommandUse,
    answered: Arc<AtomicBool>,
}
impl SlashContext {
    pub(crate) fn new(group: GroupRef, used: CommandUse) -> Self {
        SlashContext { group, used, answered: Default::default() }
    }
    /// Answers in the group. Everyone sees it, with the name of the command and of the person who used it.
    pub async fn reply(&self, message: impl Into<NewMessage>) -> Result<Message> {
        let m = self.client.http.reply_command(&self.id, &self.used.id, message).await?;
        self.answered.store(true, Ordering::Relaxed);
        Ok(m)
    }
    /// Answers with a text that only the person who used the command sees. It is not kept: it goes away when they reload Nookup.
    pub async fn reply_private(&self, text: impl Into<String>) -> Result {
        self.client.http.reply_command_private(&self.id, &self.used.id, &text.into()).await?;
        self.answered.store(true, Ordering::Relaxed);
        Ok(())
    }
    /// The person who used the command.
    pub fn author(&self) -> &User {
        &self.used.user
    }
    /// This person owns the group: handy for sensitive commands.
    pub async fn author_is_owner(&self) -> Result<bool> {
        Ok(self.info().await?.owner_id.as_deref() == Some(&self.used.user.id))
    }
    fn option(&self, name: &str) -> Option<&Value> {
        self.used.options.get(&name.to_lowercase())
    }
    /// The option was filled in.
    pub fn has(&self, name: &str) -> bool {
        self.option(name).is_some()
    }
    /// A text or a choice. Empty if it was not filled in.
    pub fn text(&self, name: &str) -> String {
        self.option(name).and_then(Value::as_str).unwrap_or_default().into()
    }
    pub fn integer(&self, name: &str) -> Option<i64> {
        let v = self.option(name)?;
        v.as_i64().or_else(|| v.as_f64().map(|n| n as i64))
    }
    pub fn number(&self, name: &str) -> Option<f64> {
        self.option(name)?.as_f64()
    }
    /// `false` if it was not filled in.
    pub fn boolean(&self, name: &str) -> bool {
        self.option(name).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn member(&self, name: &str) -> Option<User> {
        serde_json::from_value(self.option(name)?.clone()).ok()
    }
}
impl Deref for SlashContext {
    type Target = GroupRef;
    fn deref(&self) -> &GroupRef {
        &self.group
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_and_reads_options() {
        let mut bot = Bot::new("nkb_test").unwrap();
        bot.slash("/Play", "Plays a track").text("Title", "Title or link").integer("volume", "0 to 100").optional().choice("mode", "How", ["once", "loop"]).optional().run(|ctx| async move { ctx.reply("ok").await });
        bot.slash("ping", "Answers").run(|_| async move { Ok(()) });
        let list = bot.slash_list();
        assert_eq!(list[0], json!({ "name": "play", "description": "Plays a track", "options": [
            { "name": "title", "description": "Title or link", "type": "text", "required": true },
            { "name": "volume", "description": "0 to 100", "type": "integer", "required": false },
            { "name": "mode", "description": "How", "type": "choice", "required": false, "choices": ["once", "loop"] },
        ] }));
        assert_eq!(list.len(), 2);

        let user = json!({ "id": "a", "username": "bob", "name": "Bob", "bot": false, "avatar_url": null });
        let used: CommandUse = serde_json::from_value(json!({ "id": "1", "group_id": "g-1", "user": user, "command": "play", "created_at": 1, "expires_at": 2, "options": { "title": "Night", "volume": 40, "to": user, "loud": true } })).unwrap();
        let ctx = SlashContext::new(bot.client().group("g-1"), used);
        assert_eq!((ctx.text("Title").as_str(), ctx.text("none").as_str()), ("Night", ""));
        assert_eq!((ctx.integer("volume"), ctx.number("volume"), ctx.integer("none")), (Some(40), Some(40.0), None));
        assert!(ctx.boolean("loud") && !ctx.boolean("none") && ctx.has("to"));
        assert_eq!(ctx.member("to").unwrap().username, "bob");
    }
}
