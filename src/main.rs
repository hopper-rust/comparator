//! Comparator, Hopper's Discord bot. It answers three slash commands from usehopper.dev, and announces merged
//! pull requests in one channel.

mod commands;
mod limit;
mod merges;
mod site;
mod text;

use serenity::all::{
    ChannelId, Client, Command, CommandInteraction, Context, CreateAllowedMentions, CreateAutocompleteResponse, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditInteractionResponse, EventHandler,
    GatewayIntents, Http, Interaction, MessageFlags, Ready,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const GITHUB: &str = "https://api.github.com";
/// How often GitHub is asked. It allows 60 requests an hour without an account.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// The first one's pull requests are shown as `#12`, the others' as `ports#12`.
const REPOS: &str = "hopper-rust/hopper,hopper-rust/ports,hopper-rust/comparator";

struct Feed {
    channel: ChannelId,
    repos: Vec<String>,
    state: PathBuf,
}

struct Bot {
    site: site::Site,
    limiter: limit::Limiter,
    feed: Option<Arc<Feed>>,
    feeding: AtomicBool,
}

impl Bot {
    async fn answer(&self, command: &CommandInteraction) -> CreateEmbed {
        let asked = command.data.options.first().and_then(|o| o.value.as_str()).unwrap_or_default();
        match command.data.name.as_str() {
            "check" if !self.limiter.allow(command.user.id.get()) => {
                commands::failed("You've checked a lot of mods in a short time. Wait a few minutes and try again.")
            }
            "check" => match self.site.check(asked).await {
                Ok(checked) => commands::check(&self.site, &checked),
                Err(e) => commands::failed(&e),
            },
            "library" => match self.site.library().await {
                Ok(entries) => commands::library(&self.site, &entries, asked),
                Err(e) => commands::failed(&e),
            },
            "ports" => match self.site.ports().await {
                Ok(list) => commands::ports(&self.site, &list),
                Err(e) => commands::failed(&e),
            },
            _ => commands::failed("That command doesn't exist anymore."),
        }
    }

    async fn command(&self, http: &Http, command: &CommandInteraction) -> serenity::Result<()> {
        // A check can take longer than the three seconds Discord waits, so say "thinking" first.
        let thinking = CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new());
        command.create_response(http, thinking).await?;
        let embed = self.answer(command).await;
        let reply = EditInteractionResponse::new().embed(embed).allowed_mentions(CreateAllowedMentions::new());
        command.edit_response(http, reply).await?;
        Ok(())
    }

    async fn suggest(&self, http: &Http, typing: &CommandInteraction) -> serenity::Result<()> {
        let typed = typing.data.autocomplete().map(|o| o.value).unwrap_or_default();
        let entries = self.site.library().await.unwrap_or_default();
        let reply = CreateAutocompleteResponse::new().set_choices(commands::suggestions(&entries, typed));
        typing.create_response(http, CreateInteractionResponse::Autocomplete(reply)).await
    }
}

/// Announces new merges, now and every [`EVERY`].
async fn announce(http: Arc<Http>, web: reqwest::Client, feed: Arc<Feed>) {
    let mut timer = tokio::time::interval(EVERY);
    loop {
        timer.tick().await;
        if let Err(e) = announce_once(&http, &web, &feed).await {
            eprintln!("merges: {e}");
        }
    }
}

async fn announce_once(http: &Http, web: &reqwest::Client, feed: &Feed) -> Result<(), String> {
    let seen = merges::load(&feed.state)?;
    let (new, now) = merges::check(web, GITHUB, &feed.repos, &seen).await;
    // If this can't be saved, post nothing: the same merges would be posted again every time.
    merges::save(&feed.state, &seen)?;
    for text in merges::messages(&new) {
        // Quiet, and unable to ping anyone.
        let message = CreateMessage::new()
            .content(text)
            .flags(MessageFlags::SUPPRESS_EMBEDS | MessageFlags::SUPPRESS_NOTIFICATIONS)
            .allowed_mentions(CreateAllowedMentions::new());
        feed.channel.send_message(http, message).await.map_err(|e| e.to_string())?;
    }
    // Only once they're posted: if Discord is down, they're tried again.
    if now != seen {
        merges::save(&feed.state, &now)?;
    }
    Ok(())
}

#[serenity::async_trait]
impl EventHandler for Bot {
    async fn ready(&self, ctx: Context, ready: Ready) {
        println!("Connected as {}", ready.user.name);
        if let Err(e) = Command::set_global_commands(&ctx.http, commands::all()).await {
            eprintln!("commands: {e}");
        }
        // Discord says "ready" again after a lost connection; one feed is enough.
        if let Some(feed) = &self.feed {
            if !self.feeding.swap(true, Ordering::SeqCst) {
                tokio::spawn(announce(ctx.http.clone(), self.site.http.clone(), feed.clone()));
            }
        }
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        let result = match &interaction {
            Interaction::Command(command) => self.command(&ctx.http, command).await,
            Interaction::Autocomplete(typing) => self.suggest(&ctx.http, typing).await,
            _ => Ok(()),
        };
        if let Err(e) = result {
            eprintln!("answer: {e}");
        }
    }
}

/// An environment variable, unless it's missing or empty.
fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn repos() -> Vec<String> {
    let list = setting("FEED_REPOS").unwrap_or_else(|| REPOS.into());
    list.split(',').map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect()
}

/// The merge feed, if a channel is set for it.
fn feed() -> Result<Option<Feed>, String> {
    let Some(channel) = setting("FEED_CHANNEL") else { return Ok(None) };
    let id = channel.parse().ok().filter(|id: &u64| *id != 0).ok_or("FEED_CHANNEL isn't a channel id")?;
    // systemd gives the bot a folder of its own.
    let folder = PathBuf::from(setting("STATE_DIRECTORY").unwrap_or_else(|| ".".into()));
    Ok(Some(Feed { channel: ChannelId::new(id), repos: repos(), state: folder.join("merges.state.json") }))
}

/// `--preview <time>`: prints what the feed would say about the merges since then, without Discord.
async fn preview(web: &reqwest::Client, since: &str) {
    let repos = repos();
    let seen = repos.iter().map(|r| (r.clone(), since.to_string())).collect();
    let (new, _) = merges::check(web, GITHUB, &repos, &seen).await;
    for text in merges::messages(&new) {
        println!("{text}----");
    }
}

/// `--ask <command> <text>`: prints what a command would answer, without Discord.
async fn ask(site: &site::Site, command: &str, asked: &str) -> Result<CreateEmbed, String> {
    Ok(match command {
        "check" => commands::check(site, &site.check(asked).await?),
        "library" => commands::library(site, &site.library().await?, asked),
        "ports" => commands::ports(site, &site.ports().await?),
        _ => return Err(format!("there's no /{command}")),
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let web = reqwest::Client::builder().user_agent("comparator").timeout(Duration::from_secs(60)).build()?;
    let site = site::Site::new(web.clone(), setting("HOPPER_SITE").unwrap_or_else(|| "https://usehopper.dev".into()));

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {}
        ["--preview", since] => {
            preview(&web, since).await;
            return Ok(());
        }
        ["--ask", command, ref text @ ..] => {
            println!("{}", serde_json::to_string_pretty(&ask(&site, command, &text.join(" ")).await?)?);
            return Ok(());
        }
        _ => return Err("usage: comparator [--preview <2026-12-31T00:00:00Z> | --ask <command> <text>]".into()),
    }

    let token = setting("DISCORD_TOKEN").ok_or("DISCORD_TOKEN isn't set")?;
    let feed = feed()?.map(Arc::new);
    let bot = Bot { site, limiter: limit::Limiter::default(), feed, feeding: AtomicBool::new(false) };
    // Slash commands need no intents: the bot can't read messages.
    Client::builder(token, GatewayIntents::empty()).event_handler(bot).await?.start().await?;
    Ok(())
}
