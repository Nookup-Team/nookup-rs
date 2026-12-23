use std::{collections::HashMap, future::Future};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    interaction::{handler, Interaction},
    model::User,
    Bot, Result,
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
    /// A text. Read it with [`Interaction::text`].
    pub fn text(self, name: &str, description: &str) -> Self {
        self.option("text", name, description)
    }
    /// A whole number. Read it with [`Interaction::integer`].
    pub fn integer(self, name: &str, description: &str) -> Self {
        self.option("integer", name, description)
    }
    /// A number, with or without decimals. Read it with [`Interaction::number`].
    pub fn number(self, name: &str, description: &str) -> Self {
        self.option("number", name, description)
    }
    /// Yes or no. Read it with [`Interaction::boolean`].
    pub fn boolean(self, name: &str, description: &str) -> Self {
        self.option("boolean", name, description)
    }
    /// A member of the group. Read it with [`Interaction::member`].
    pub fn member(self, name: &str, description: &str) -> Self {
        self.option("user", name, description)
    }
    /// One text among a list. Read it with [`Interaction::text`].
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
        F: Fn(Interaction) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        let command = json!({ "name": self.name, "description": self.description, "options": self.options });
        self.bot.add_slash(self.name, command, handler(f));
    }
}
