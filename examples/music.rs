// A music bot. Start a call in the group, then: !play <link>, !pause, !resume, !volume <0-200>, !stop, !leave
use nookup::prelude::*;
use std::{collections::HashMap, sync::{Arc, Mutex}};

type Playing = Arc<Mutex<HashMap<String, nookup::Playback>>>;

#[tokio::main]
async fn main() -> Result {
    let mut bot = Bot::from_env()?;
    bot.permissions([Permission::SendMessages, Permission::JoinCalls]);
    let playing = Playing::default();
    let current = |playing: &Playing, group: &str| playing.lock().unwrap().get(group).filter(|p| !p.is_done()).cloned().ok_or(Error::from("Nothing is playing."));

    let list = playing.clone();
    bot.command("play", move |ctx| {
        let list = list.clone();
        async move {
            if ctx.rest.is_empty() {
                ctx.reply("Give me a link: `!play https://…/song.mp3`").await?;
                return Ok(());
            }
            let call = match ctx.join_call().await {
                Ok(call) => call,
                Err(e) if e.code() == Some("no_active_call") => {
                    ctx.reply("Start a call first, then I will join you.").await?;
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            // Audio::url refuses anything that is not a link: nobody can play the files of your machine.
            match call.play(Audio::url(&ctx.rest)).await {
                Ok(p) => {
                    list.lock().unwrap().insert(ctx.id.clone(), p);
                    ctx.react("👍").await
                }
                Err(e) => ctx.reply(format!("I cannot play this: {e}")).await.map(|_| ()),
            }
        }
    });

    for name in ["pause", "resume", "stop"] {
        let list = playing.clone();
        bot.command(name, move |ctx| {
            let p = current(&list, &ctx.id);
            async move {
                match (p, name) {
                    (Err(e), _) => return ctx.reply(e.to_string()).await.map(|_| ()),
                    (Ok(p), "pause") => p.pause(),
                    (Ok(p), "resume") => p.resume(),
                    (Ok(p), _) => p.stop(),
                }
                ctx.react("👍").await
            }
        });
    }
    let list = playing.clone();
    bot.command("volume", move |ctx| {
        let p = current(&list, &ctx.id);
        async move {
            match (p, ctx.rest.trim_end_matches('%').parse::<f32>()) {
                (Ok(p), Ok(v)) => {
                    p.set_volume(v / 100.0);
                    ctx.react("👍").await
                }
                _ => ctx.reply("Play something, then write a number: `!volume 50`").await.map(|_| ()),
            }
        }
    });
    bot.command("leave", |ctx| async move {
        if let Some(call) = ctx.call() {
            call.leave().await;
        }
        Ok(())
    });

    bot.run().await
}
