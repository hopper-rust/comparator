//! The slash commands, as the embeds they answer with.

use crate::site::{find, short, Checked, Entry, Port, Side, Site};
use crate::text::{cut, plain};
use serenity::all::{AutocompleteChoice, CommandOptionType, CreateCommand, CreateCommandOption, CreateEmbed, CreateEmbedFooter};

const ORANGE: u32 = 0xD2602A;
const GREEN: u32 = 0x3BA55D;
const YELLOW: u32 = 0xE0A82E;
const RED: u32 = 0xD83C3E;
const FOOTER: &str = "usehopper.dev · Hopper is not an official Horizon or Sunrise project";

pub fn all() -> Vec<CreateCommand> {
    let text = |name, about| CreateCommandOption::new(CommandOptionType::String, name, about).required(true).max_length(200);
    vec![
        CreateCommand::new("check")
            .description("Can this mod be ported to Horizon?")
            .add_option(text("mod", "A Modrinth link or name")),
        CreateCommand::new("library")
            .description("What a Minecraft, Fabric or NeoForge name becomes in Horizon and Sunrise")
            .add_option(text("name", "A class or method, like Mob.isAlive").set_autocomplete(true)),
        CreateCommand::new("ports").description("The finished ports"),
    ]
}

fn embed(color: u32) -> CreateEmbed {
    CreateEmbed::new().color(color).footer(CreateEmbedFooter::new(FOOTER))
}

pub fn failed(message: &str) -> CreateEmbed {
    embed(RED).description(plain(&cut(message, 500)))
}

pub fn check(site: &Site, c: &Checked) -> CreateEmbed {
    let (verdict, color) = match c.report.verdict.as_str() {
        "easy" => ("Easy to port", GREEN),
        "partial" => ("Partly portable", YELLOW),
        "needs_a_person" => ("Needs a person", ORANGE),
        "cant_port" => ("Can't be ported", RED),
        _ => ("No verdict", ORANGE),
    };
    let mut e = embed(color)
        .title(cut(&format!("{}: {verdict}", plain(&c.title)), 250))
        .url(format!("https://modrinth.com/mod/{}", c.slug))
        .description(plain(&cut(&c.report.summary, 1500)))
        .field("License", plain(&cut(&c.report.license.id, 200)), true);
    if let Some(scan) = &c.report.scan {
        let known = scan.mapped.iter().filter(|m| m.status != "missing").count();
        let total = scan.mapped.len() + scan.unknown.len() + scan.unknown_mixins.len();
        e = e.field("Hopper knows", format!("{known} of the {total} things it uses"), true);
    }
    e = e.field("Full report", format!("Paste the mod's link on [usehopper.dev]({})", site.link("")), false);
    if let Some(icon) = c.icon_url.as_ref().filter(|u| u.starts_with("https://")) {
        e = e.thumbnail(icon);
    }
    e
}

/// What `/library` suggests while someone types. Picking one sends back the entry's id.
pub fn suggestions(entries: &[Entry], typed: &str) -> Vec<AutocompleteChoice> {
    if typed.trim().is_empty() {
        return Vec::new();
    }
    find(entries, typed, 25)
        .into_iter()
        // Discord's limit.
        .filter(|(e, _)| e.id.len() <= 100)
        .map(|(e, name)| AutocompleteChoice::new(cut(short(name), 100), e.id.clone()))
        .collect()
}

fn side(s: &Side) -> String {
    let to = s.to.as_ref().map_or_else(String::new, |to| format!("`{}` ", to.replace('`', "'")));
    let status = match s.status.as_str() {
        "direct" => "(a direct match)",
        "partial" => "(a partial match)",
        _ => "(missing)",
    };
    cut(&format!("{to}{status}\n{}", plain(&s.notes)), 1000)
}

pub fn library(site: &Site, entries: &[Entry], asked: &str) -> CreateEmbed {
    let by_id = entries.iter().find(|e| e.id == asked).and_then(|e| Some((e, e.names.first()?.as_str())));
    let Some((entry, name)) = by_id.or_else(|| find(entries, asked, 1).first().copied()) else {
        return failed(&format!("The library doesn't know \"{}\" yet.", cut(asked, 100)));
    };
    let sunrise = entry.sunrise.as_ref().map_or_else(|| "The same.".to_string(), side);
    let mut e = embed(ORANGE)
        .title(cut(&plain(short(name)), 250))
        .url(site.link("library"))
        .field("Horizon", side(&entry.horizon), false)
        .field("Sunrise", sunrise, false);
    let others: Vec<_> = entry.names.iter().filter(|n| *n != name).map(|n| plain(short(n))).collect();
    if !others.is_empty() {
        let more = others.len().saturating_sub(8);
        let mut text = others.into_iter().take(8).collect::<Vec<_>>().join(", ");
        if more > 0 {
            text.push_str(&format!(" and {more} more"));
        }
        e = e.field("Also covers", cut(&text, 1000), false);
    }
    e
}

pub fn ports(site: &Site, ports: &[Port]) -> CreateEmbed {
    let mut text = String::new();
    for p in ports {
        let h = &p.horizon;
        let name = match h.download.as_ref().filter(|u| u.starts_with("https://")) {
            Some(url) => format!("**[{}]({url})**", plain(&h.name)),
            None => format!("**{}**", plain(&h.name)),
        };
        let builds = h.builds.as_ref().map_or_else(String::new, |b| format!(" · {}", plain(b)));
        let line = format!("{name}{builds}\n");
        if text.chars().count() + line.chars().count() > 3500 {
            text.push_str("…\n");
            break;
        }
        text.push_str(&line);
    }
    embed(ORANGE).title("Finished ports").url(site.link("ports")).description(text)
}
