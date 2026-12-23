// Everything a bot can do, one command each. Write !help in a group.
use nookup::{prelude::*, BuiltinTrack};

const HELP: &str = "**Commands**
`!me` who I am
`!poll Question | Yes | No` a poll
`!file` a file
`!dice` a number from 1 to 6
`!say` a sound in the call
`!film <link>` a video as a shared screen
`!record` listens for five seconds and tells who spoke
`!walk` a walk in the room
`!night` the room at night (the room chief must allow it)
`!speaker` music on the speaker (same)
`!bye` leaves the call";

#[tokio::main]
async fn main() -> Result {
    let mut bot = Bot::from_env()?;
    bot.permissions(Permission::ALL);

    bot.command("help", |ctx| async move { ctx.reply(HELP).await.map(|_| ()) });
    bot.command("me", |ctx| async move {
        let me = ctx.client.http.me().await?;
        ctx.reply(format!("I am **{}** (@{}), in {} groups. My id is `{}`.", me.name, me.username, me.group_count, me.id)).await?;
        Ok(())
    });
    bot.command("poll", |ctx| async move {
        let mut parts = ctx.rest.split('|').map(str::trim).filter(|p| !p.is_empty());
        let question = parts.next().unwrap_or("Shall we play?").to_string();
        let mut options: Vec<&str> = parts.collect();
        if options.is_empty() {
            options = vec!["Yes", "No"];
        }
        ctx.send(NewPoll::new(question, options).lasting(PollDuration::OneHour)).await?;
        Ok(())
    });
    bot.command("file", |ctx| async move {
        ctx.reply(NewMessage::text("Here it is.").bytes("hello.txt", "Hello from a bot!")).await?;
        Ok(())
    });
    bot.command("dice", |ctx| async move {
        ctx.typing().await?;
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() % 6 + 1);
        ctx.reply(format!("🎲 {n}")).await?;
        Ok(())
    });

    bot.command("say", |ctx| async move {
        let call = ctx.join_call().await?;
        // Two notes, computed by the bot. A file works the same way: call.play("song.mp3")
        let notes = [523.25f32, 659.25].iter().flat_map(|hz| (0..24_000).map(move |i| ((i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin() * 9_000.0) as i16));
        call.play(Audio::samples(notes.collect::<Vec<_>>())).await?.finished().await;
        Ok(())
    });
    bot.command("film", |ctx| async move {
        let call = ctx.join_call().await?;
        call.share_screen(Video::url(&ctx.rest)).await?;
        Ok(())
    });
    bot.command("record", |ctx| async move {
        let call = ctx.join_call().await?;
        let mut voices = call.listen()?;
        ctx.reply("I am listening for five seconds. Nothing is kept.").await?;
        let mut heard = std::collections::BTreeMap::new();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(v) = voices.recv().await {
                *heard.entry(v.from.id).or_insert(0.0) += v.samples.len() as f64 / nookup::SAMPLE_RATE as f64;
            }
        })
        .await;
        let mut text = String::from("Heard:");
        for (id, seconds) in heard {
            text += &format!("\n- {}: {seconds:.1} s", ctx.client.http.user(&id).await?.name);
        }
        ctx.reply(text).await?;
        Ok(())
    });
    bot.command("walk", |ctx| async move {
        let call = ctx.join_call().await?;
        for (x, y) in [(700.0, 850.0), (1300.0, 850.0), (1000.0, 850.0)] {
            call.walk_to(x, y).await?;
        }
        call.sit()
    });
    bot.command("night", |ctx| async move {
        match ctx.join_call().await?.set_scene(Scene::ChillquartersNight) {
            Err(Error::NotRoomManager) => ctx.reply("The room chief has to allow me first.").await.map(|_| ()),
            r => r,
        }
    });
    bot.command("speaker", |ctx| async move {
        match ctx.join_call().await?.speaker_play_builtin(BuiltinTrack::BlueHour) {
            Err(Error::NotRoomManager) => ctx.reply("The room chief has to allow me first.").await.map(|_| ()),
            r => r,
        }
    });
    bot.command("bye", |ctx| async move {
        if let Some(call) = ctx.call() {
            call.leave().await;
        }
        Ok(())
    });

    bot.on_message(|ctx| async move {
        if ctx.message.mentions_me {
            ctx.reply("Write `!help` to see what I can do.").await?;
        }
        Ok(())
    });
    bot.on_event(|client, event| async move {
        match event {
            Event::GroupJoin { group, .. } => drop(client.group(&group.id).send("Hello! Write `!help` to see what I can do.").await?),
            Event::PollEnd { group_id, question, winners, .. } if !winners.is_empty() => drop(client.group(&group_id).send(format!("**{}**: {}", question.unwrap_or_default(), winners.join(", "))).await?),
            _ => {}
        }
        Ok(())
    });

    bot.run().await
}
