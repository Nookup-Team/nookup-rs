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
mod media;
mod message;
mod model;
mod permission;

pub use bot::{Bot, Client, Context, GroupRef};
pub use call::{BuiltinTrack, Call, CallEvent, Caller, Playback, Scene, ScreenFrame, ScreenShare, Speaker, Voice};
pub use error::{ApiError, Error, Result};
pub use http::Http;
pub use media::{Audio, Video, SAMPLE_RATE};
pub use message::{NewMessage, NewPoll, PollDuration};
pub use model::*;
pub use permission::Permission;

/// Everything most bots need.
pub mod prelude {
    pub use crate::{Audio, Bot, Call, CallEvent, Client, Context, Error, Event, NewMessage, NewPoll, Permission, PollDuration, Result, Scene, Video};
}
