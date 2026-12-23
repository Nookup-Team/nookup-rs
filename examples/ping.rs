// The smallest bot: write !ping in a group.
use nookup::prelude::*;

#[tokio::main]
async fn main() -> Result {
    let mut bot = Bot::from_env()?;

    bot.on_ready(|client| async move {
        let me = client.http.me().await?;
        println!("{} is online in {} groups.", me.name, me.group_count);
        Ok(())
    });
    bot.command("ping", |ctx| async move {
        ctx.reply("Pong!").await?;
        Ok(())
    });

    bot.run().await
}
