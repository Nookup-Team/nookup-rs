# nookup

Create bots for [Nookup](https://nookup.me) in Rust.

```rust
use nookup::prelude::*;

#[tokio::main]
async fn main() -> Result {
    let mut bot = Bot::from_env()?;
    bot.permissions([Permission::SendMessages]);

    bot.command("ping", |ctx| async move {
        ctx.reply("Pong!").await?;
        Ok(())
    });
    // Shown in the menu that opens when someone types "/".
    bot.slash("hello", "Says hello").run(|ctx| async move {
        ctx.reply(format!("Hello {}!", ctx.author().name)).await
    });

    bot.run().await
}
```

1. Create an app on the [developer portal](https://nookup.me/portal), open its Bot page and copy the token.
2. `cargo new my-bot && cd my-bot && cargo add nookup && cargo add tokio --features full`
3. Paste the code above in `src/main.rs`, then start it: `NOOKUP_TOKEN=nkb_… cargo run`

You can also write `NOOKUP_TOKEN=…` in a `.env` file next to `Cargo.toml`. Never publish it.

## Features

| | |
| --- | --- |
| Messages | `ctx.reply`, `ctx.send`, `edit`, `delete`, `react`, Markdown, mentions |
| Members | `ctx.members`, `ctx.remove_member`, `ctx.author_is_admin` |
| Moderation | `ctx.ban_member(id, Duration::from_secs(7 * 86_400))`, `ctx.unban_member`, `ctx.bans`, `ctx.mute_member(id, None)`, `ctx.unmute_member` |
| `/` commands | `bot.slash("play", "Plays a track").text("title", "Title or link").run(…)`, `ctx.reply_private` |
| Embeds | `Embed::new().title("Party").color(0x6C00FF).image("https://…")` |
| Buttons | `NewMessage::text("Coming?").button(Button::new("yes", "Yes"))`, then `bot.button("yes", …)` |
| Windows to fill in | `ctx.open_modal(Modal::new("review", "Review").long_text("why", "Why?"))`, then `bot.modal("review", …)` |
| Status | `bot.status(Status::Dnd)`, then `ctx.client.set_status(Status::Idle)` |
| Files | `NewMessage::text("Look").file("cat.mp4")`, 50 MB each |
| Polls | `NewPoll::new("Tonight?", ["Yes", "No"])` |
| Sound in a call | `ctx.join_call().await?.play("song.mp3").await?` |
| Microphone and headset | `call.set_muted(true)?`, `call.set_deafened(true)?`, `ctx.join_call_deafened()` |
| Hearing people | `call.listen()?`, for bots verified by Nookup |
| Screen sharing | `call.share_screen("film.mp4").await?` |
| Rooms | `call.walk_to(700.0, 850.0)`, `call.set_scene(Scene::ExecutiveDecisions)`, `call.speaker_play(&track)`, `call.speaker_live("My radio", "https://…").await?`, `call.kick(user_id)` |

Calls need [ffmpeg](https://ffmpeg.org/download.html) to read sounds and videos. Set `NOOKUP_FFMPEG` if it is not in the `PATH`.
They are end-to-end encrypted, the crate handles the keys.

## Examples

- [`ping`](examples/ping.rs): the smallest bot
- [`music`](examples/music.rs): plays links in a call
- [`tour`](examples/tour.rs): one command per feature

`NOOKUP_TOKEN=nkb_… cargo run --example tour`

## Hosting

The [`eggs`](eggs) folder has an egg for Pterodactyl (`.json`) and one for Pelican (`.yaml`).

Full guide and error codes: <https://nookup.me/docs/bots>
