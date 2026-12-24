//! Create bots for [Nookup](https://nookup.me).
//!
//! ```no_run
//! use nookup::prelude::*;
//!
//! #[tokio::main]
//! async fn main() -> Result {
//!     let mut bot = Bot::from_env()?;
//!     // What the bot uses. Turn on the same ones in the developer portal.
//!     bot.permissions([Permission::SendMessages, Permission::JoinCalls]);
//!
//!     bot.command("hello", |ctx| async move {
//!         ctx.reply(format!("Hello **{}**!", ctx.author().name)).await?;
//!         Ok(())
//!     });
//!     bot.command("play", |ctx| async move {
//!         let call = ctx.join_call().await?;
//!         call.play("song.mp3").await?;
//!         Ok(())
//!     });
//!
//!     // Shown in the menu that opens when someone types "/".
//!     bot.slash("dice", "Rolls a die").integer("sides", "6 by default").optional().run(|ctx| async move {
//!         ctx.reply(format!("A die with {} sides", ctx.integer("sides").unwrap_or(6))).await
//!     });
//!
//!     bot.run().await
//! }
//! ```
//!
//! The token comes from the [developer portal](https://nookup.me/portal), in the `NOOKUP_TOKEN` variable.
//! The full guide and the list of error codes are on <https://nookup.me/docs/bots>.
mod bot;
mod call;
mod crypto;
mod error;
mod http;
mod interaction;
mod media;
mod message;
mod model;
mod permission;
mod rich;
mod slash;

pub use bot::{Bot, Client, Context, DirectContext, GroupRef};
pub use call::{BuiltinTrack, Call, CallEvent, Caller, Collisions, Playback, Scene, ScreenFrame, ScreenShare, Speaker, Voice};
pub use error::{ApiError, Error, Result};
pub use http::Http;
pub use media::{Audio, Video, SAMPLE_RATE};
pub use message::{NewMessage, NewPoll, PollDuration};
pub use model::*;
pub use permission::Permission;
pub use interaction::{ButtonClick, Interaction, ModalSubmit};
pub use rich::{Button, Embed, EmbedAuthor, EmbedField, EmbedFooter, Modal};
pub use slash::{CommandUse, Slash};

/// Everything most bots need.
pub mod prelude {
    pub use crate::{Audio, Bot, Button, Call, CallEvent, Client, Collisions, Context, DirectContext, Embed, Error, Event, Interaction, Modal, NewMessage, NewPoll, Permission, PollDuration, Result, Scene, Status, Video};
}
