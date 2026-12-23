use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A framed block in a message: title, text, fields, pictures. Texts accept Markdown in the description and the fields.
///
/// ```
/// use nookup::Embed;
/// let e = Embed::new().title("Friday party").description("Everyone is **welcome**.").color(0x6C00FF).inline_field("Time", "8 pm").image("https://example.com/party.png");
/// ```
///
/// Pictures are public `https://` addresses. A message holds 5 embeds and 6,000 characters in them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Embed {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Like `#6c00ff`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<EmbedAuthor>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<EmbedField>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footer: Option<EmbedFooter>,
    /// In milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<i64>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmbedAuthor {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmbedFooter {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub inline: bool,
}
impl Embed {
    pub fn new() -> Self {
        Self::default()
    }
    /// 256 characters at most.
    pub fn title(mut self, text: impl Into<String>) -> Self {
        self.title = Some(text.into());
        self
    }
    /// Opened by a click on the title.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }
    /// 4,000 characters at most.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }
    /// Color of the side line, for example `0x6C00FF`.
    pub fn color(mut self, rgb: u32) -> Self {
        self.color = Some(format!("#{:06x}", rgb & 0xFF_FFFF));
        self
    }
    pub fn author(mut self, name: impl Into<String>) -> Self {
        self.author.get_or_insert_with(Default::default).name = name.into();
        self
    }
    /// Small picture next to the author.
    pub fn author_icon(mut self, url: impl Into<String>) -> Self {
        self.author.get_or_insert_with(Default::default).icon = Some(url.into());
        self
    }
    pub fn author_url(mut self, url: impl Into<String>) -> Self {
        self.author.get_or_insert_with(Default::default).url = Some(url.into());
        self
    }
    /// A field on its own line. 25 fields at most.
    pub fn field(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields.push(EmbedField { name: name.into(), value: value.into(), inline: false });
        self
    }
    /// A field placed next to the other inline ones.
    pub fn inline_field(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields.push(EmbedField { name: name.into(), value: value.into(), inline: true });
        self
    }
    /// Large picture.
    pub fn image(mut self, url: impl Into<String>) -> Self {
        self.image = Some(url.into());
        self
    }
    /// Small picture on the right.
    pub fn thumbnail(mut self, url: impl Into<String>) -> Self {
        self.thumbnail = Some(url.into());
        self
    }
    pub fn footer(mut self, text: impl Into<String>) -> Self {
        self.footer.get_or_insert_with(Default::default).text = text.into();
        self
    }
    pub fn footer_icon(mut self, url: impl Into<String>) -> Self {
        self.footer.get_or_insert_with(Default::default).icon = Some(url.into());
        self
    }
    /// A date in the footer, in milliseconds since 1970.
    pub fn timestamp(mut self, milliseconds: i64) -> Self {
        self.timestamp = Some(milliseconds);
        self
    }
    /// The current date in the footer.
    pub fn now(self) -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        self.timestamp(now)
    }
}

/// A button under a message. A click runs the function given to [`Bot::button`](crate::Bot::button).
///
/// Whatever follows a `:` in the id is yours: `Button::new("vote:12", "Vote")` runs `bot.button("vote", …)` with `ctx.arg` equal to `12`.
/// Old buttons keep working after a restart, since the id is all the bot needs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Button {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub label: String,
    pub emoji: String,
    /// `primary`, `secondary`, `success` or `danger`. None for a link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    pub disabled: bool,
}
impl Button {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Button { id: Some(id.into()), label: label.into(), style: Some("primary".into()), ..Default::default() }
    }
    /// A button that opens an address. The bot does not know who clicks on it.
    pub fn link(url: impl Into<String>, label: impl Into<String>) -> Self {
        Button { url: Some(url.into()), label: label.into(), ..Default::default() }
    }
    fn style(mut self, style: &str) -> Self {
        if self.id.is_some() {
            self.style = Some(style.into());
        }
        self
    }
    /// Grey.
    pub fn secondary(self) -> Self {
        self.style("secondary")
    }
    /// Green.
    pub fn success(self) -> Self {
        self.style("success")
    }
    /// Red.
    pub fn danger(self) -> Self {
        self.style("danger")
    }
    pub fn emoji(mut self, emoji: impl Into<String>) -> Self {
        self.emoji = emoji.into();
        self
    }
    /// Visible, but nobody can click on it.
    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

/// A window to fill in, opened with [`Interaction::open_modal`](crate::Interaction::open_modal). What the person writes goes to [`Bot::modal`](crate::Bot::modal).
///
/// ```
/// use nookup::Modal;
/// let m = Modal::new("review", "Your review").integer("stars", "Stars, from 1 to 5").long_text("why", "Why?").optional();
/// ```
///
/// Fields are required unless [`Modal::optional`] follows them. 10 fields at most.
#[derive(Debug, Clone, Serialize)]
pub struct Modal {
    id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    submit: Option<String>,
    fields: Vec<Value>,
}
impl Modal {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Modal { id: id.into(), title: title.into(), text: None, submit: None, fields: Vec::new() }
    }
    /// A text above the fields.
    pub fn intro(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }
    /// The text of the button that sends the answers.
    pub fn submit_label(mut self, label: impl Into<String>) -> Self {
        self.submit = Some(label.into());
        self
    }
    fn field(mut self, kind: &str, name: &str, label: &str) -> Self {
        self.fields.push(json!({ "name": name.to_lowercase(), "label": label, "type": kind, "required": true }));
        self
    }
    fn last(mut self, key: &str, value: Value) -> Self {
        if let Some(f) = self.fields.last_mut() {
            f[key] = value;
        }
        self
    }
    /// One line of text.
    pub fn text(self, name: &str, label: &str) -> Self {
        self.field("text", name, label)
    }
    /// Several lines of text, 2,000 characters at most. Read it with `ctx.text(name)`.
    pub fn long_text(self, name: &str, label: &str) -> Self {
        self.field("long_text", name, label)
    }
    pub fn integer(self, name: &str, label: &str) -> Self {
        self.field("integer", name, label)
    }
    pub fn number(self, name: &str, label: &str) -> Self {
        self.field("number", name, label)
    }
    pub fn boolean(self, name: &str, label: &str) -> Self {
        self.field("boolean", name, label)
    }
    /// A member of the group.
    pub fn member(self, name: &str, label: &str) -> Self {
        self.field("user", name, label)
    }
    /// One text among a list. Read it with `ctx.text(name)`.
    pub fn choice<S: Into<String>>(self, name: &str, label: &str, choices: impl IntoIterator<Item = S>) -> Self {
        let choices: Vec<String> = choices.into_iter().map(Into::into).collect();
        self.field("choice", name, label).last("choices", choices.into())
    }
    /// Makes the field just before optional.
    pub fn optional(self) -> Self {
        self.last("required", false.into())
    }
    /// An example shown while the text field just before is empty.
    pub fn placeholder(self, text: &str) -> Self {
        self.last("placeholder", text.into())
    }
    /// What the text field just before already holds when the window opens.
    pub fn value(self, text: &str) -> Self {
        self.last("value", text.into())
    }
    /// A help text for the field just before.
    pub fn help(self, text: &str) -> Self {
        self.last("description", text.into())
    }
}
