use std::{
    collections::HashMap,
    future::Future,
    ops::Deref,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use serde::Deserialize;
use serde_json::Value;

use crate::{
    bot::{boxed, GroupRef, Handler},
    model::{Message, User},
    Modal, NewMessage, Result,
};

/// Someone clicked a button of the bot.
#[derive(Debug, Clone, Deserialize)]
pub struct ButtonClick {
    pub id: String,
    pub group_id: String,
    pub user: User,
    /// Id given to the button.
    pub button: String,
    /// The message that holds the button.
    pub message: Option<Message>,
}

/// Someone filled in a window opened by the bot.
#[derive(Debug, Clone, Deserialize)]
pub struct ModalSubmit {
    pub id: String,
    pub group_id: String,
    pub user: User,
    /// Id given to the window.
    pub modal: String,
    #[serde(default)]
    pub values: HashMap<String, Value>,
    /// The message whose button opened the window, if there is one.
    pub message: Option<Message>,
}

/// A `/` command, a click on a button or a filled in window.
/// The bot has 15 minutes and 10 answers. It also has every function of [`GroupRef`].
#[derive(Clone)]
pub struct Interaction {
    group: GroupRef,
    pub id: String,
    /// The command, the button or the window, without what follows the `:`.
    pub name: String,
    /// What follows the `:` in the id of a button or a window. For `vote:12`, this is `12`.
    pub arg: String,
    pub user: User,
    /// The message that holds the button.
    pub message: Option<Message>,
    values: HashMap<String, Value>,
    answered: Arc<AtomicBool>,
}
impl Interaction {
    pub(crate) fn new(group: GroupRef, id: String, name: &str, user: User, message: Option<Message>, values: HashMap<String, Value>) -> Self {
        let (name, arg) = name.split_once(':').unwrap_or((name, ""));
        Interaction { group, id, name: name.into(), arg: arg.into(), user, message, values, answered: Default::default() }
    }
    pub(crate) fn group_id(&self) -> String {
        self.group.id.clone()
    }
    fn done<T>(&self, v: T) -> Result<T> {
        self.answered.store(true, Ordering::Relaxed);
        Ok(v)
    }
    /// Answers in the group. Everyone sees it, with what the person did.
    pub async fn reply(&self, message: impl Into<NewMessage>) -> Result<Message> {
        self.done(self.client.http.reply_interaction(&self.group.id, &self.id, message).await?)
    }
    /// Answers with a text or embeds that only this person sees. It is not kept: it goes away when they reload Nookup.
    pub async fn reply_private(&self, message: impl Into<NewMessage>) -> Result {
        self.done(self.client.http.reply_interaction_private(&self.group.id, &self.id, message).await?)
    }
    /// Replaces the message that holds the button: its text, its embeds and its buttons.
    pub async fn update(&self, message: impl Into<NewMessage>) -> Result<Message> {
        self.done(self.client.http.update_interaction(&self.group.id, &self.id, message).await?)
    }
    /// Opens a window to fill in. Only once, and within 15 seconds after a command or a click.
    pub async fn open_modal(&self, modal: Modal) -> Result {
        self.done(self.client.http.open_modal(&self.group.id, &self.id, &modal).await?)
    }
    pub fn author(&self) -> &User {
        &self.user
    }
    /// True if this person owns the group.
    pub async fn author_is_owner(&self) -> Result<bool> {
        Ok(self.info().await?.owner_id.as_deref() == Some(&self.user.id))
    }
    /// True if this person is an admin of the group, or its owner.
    pub async fn author_is_admin(&self) -> Result<bool> {
        Ok(self.info().await?.moderated_by(&self.user))
    }
    fn value(&self, name: &str) -> Option<&Value> {
        self.values.get(&name.to_lowercase())
    }
    /// The option or the field was filled in.
    pub fn has(&self, name: &str) -> bool {
        self.value(name).is_some()
    }
    /// A text or a choice. Empty if it was not filled in.
    pub fn text(&self, name: &str) -> String {
        self.value(name).and_then(Value::as_str).unwrap_or_default().into()
    }
    pub fn integer(&self, name: &str) -> Option<i64> {
        let v = self.value(name)?;
        v.as_i64().or_else(|| v.as_f64().map(|n| n as i64))
    }
    pub fn number(&self, name: &str) -> Option<f64> {
        self.value(name)?.as_f64()
    }
    /// `false` if it was not filled in.
    pub fn boolean(&self, name: &str) -> bool {
        self.value(name).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn member(&self, name: &str) -> Option<User> {
        serde_json::from_value(self.value(name)?.clone()).ok()
    }
}
impl Deref for Interaction {
    type Target = GroupRef;
    fn deref(&self) -> &GroupRef {
        &self.group
    }
}

/// Runs the function, then tells the app to stop waiting if it gave no answer.
pub(crate) fn handler<F, Fut, T>(f: F) -> Handler<Interaction>
where
    F: Fn(Interaction) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
    T: Send + 'static,
{
    let f = Arc::new(f);
    boxed(move |ctx: Interaction| {
        let f = f.clone();
        async move {
            let end = f(ctx.clone()).await.map(|_| ());
            if !ctx.answered.load(Ordering::Relaxed) {
                // If this fails, the app gives up by itself.
                let _ = ctx.client.http.finish_interaction(&ctx.group.id, &ctx.id, end.is_err()).await;
            }
            end
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bot, Button, Embed};
    use serde_json::json;

    #[test]
    fn describes_and_reads() {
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
        let e: crate::Event = serde_json::from_value(json!({ "event": "modal.submit", "data": { "id": "1", "group_id": "g-1", "user": user, "modal": "review:12:b", "message": null, "values": { "title": "Night", "volume": 40, "to": user, "loud": true } } })).unwrap();
        let crate::Event::Modal(m) = e else { panic!("wrong event") };
        let ctx = Interaction::new(bot.client().group("g-1"), m.id, &m.modal, m.user, m.message, m.values);
        assert_eq!((ctx.name.as_str(), ctx.arg.as_str()), ("review", "12:b"));
        assert_eq!((ctx.text("Title").as_str(), ctx.text("none").as_str()), ("Night", ""));
        assert_eq!((ctx.integer("volume"), ctx.number("volume"), ctx.integer("none")), (Some(40), Some(40.0), None));
        assert!(ctx.boolean("loud") && !ctx.boolean("none") && ctx.has("to"));
        assert_eq!(ctx.member("to").unwrap().username, "bob");
    }

    #[test]
    fn writes_embeds_buttons_and_modals() {
        let e = Embed::new().title("Party").color(0x6C00FF).author("Bob").author_icon("https://a.fr/i.png").inline_field("Where", "Here").footer("Bye").timestamp(12);
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "title": "Party", "color": "#6c00ff", "author": { "name": "Bob", "icon": "https://a.fr/i.png" }, "fields": [{ "name": "Where", "value": "Here", "inline": true }], "footer": { "text": "Bye" }, "timestamp": 12 }));
        assert_eq!(serde_json::to_value(Button::new("ok:1", "OK").success().emoji("👍")).unwrap(), json!({ "id": "ok:1", "label": "OK", "emoji": "👍", "style": "success", "disabled": false }));
        assert_eq!(serde_json::to_value(Button::link("https://a.fr", "Site")).unwrap(), json!({ "url": "https://a.fr", "label": "Site", "emoji": "", "disabled": false }));
        let m = Modal::new("review:1", "Review").integer("Stars", "Stars").long_text("why", "Why?").placeholder("Tell us").optional();
        assert_eq!(serde_json::to_value(&m).unwrap(), json!({ "id": "review:1", "title": "Review", "fields": [
            { "name": "stars", "label": "Stars", "type": "integer", "required": true },
            { "name": "why", "label": "Why?", "type": "long_text", "required": false, "placeholder": "Tell us" },
        ] }));
    }
}
