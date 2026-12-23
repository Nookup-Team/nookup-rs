// The smallest bot: write !ping in a group.
use nookup::prelude::*;

#[tokio::main]
async fn main() -> Result {
    let mut bot = Bot::from_env()?;
    bot.permissions([Permission::SendMessages]);

    bot.command("ping", |ctx| async move {
        ctx.reply("Pong!").await?;
        Ok(())
    });

    bot.run().await
}
