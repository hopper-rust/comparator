//! usehopper.dev's answers. The bot knows nothing itself: the site does the work.

use serde::Deserialize;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// How long the library is kept, for `/library`'s suggestions.
const KEEP: Duration = Duration::from_secs(10 * 60);

#[derive(Deserialize)]
pub struct Checked {
    pub slug: String,
    pub title: String,
    pub icon_url: Option<String>,
    pub report: Report,
}

#[derive(Deserialize)]
pub struct Report {
    pub verdict: String,
    pub summary: String,
    pub license: License,
    pub scan: Option<Scan>,
}

#[derive(Deserialize)]
pub struct License {
    pub id: String,
}

#[derive(Deserialize)]
pub struct Scan {
    #[serde(default)]
    pub mapped: Vec<Mapped>,
    #[serde(default)]
    pub unknown: Vec<serde_json::Value>,
    #[serde(default)]
    pub unknown_mixins: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
pub struct Mapped {
    pub status: String,
}

#[derive(Deserialize)]
pub struct Entry {
    pub id: String,
    pub names: Vec<String>,
    pub horizon: Side,
    /// Left out when it's the same as Horizon.
    pub sunrise: Option<Side>,
}

#[derive(Deserialize)]
pub struct Side {
    pub to: Option<String>,
    pub status: String,
    pub notes: String,
}

#[derive(Deserialize)]
struct Ports {
    ports: Vec<Port>,
}

#[derive(Deserialize)]
pub struct Port {
    pub horizon: PortHorizon,
}

#[derive(Deserialize)]
pub struct PortHorizon {
    pub name: String,
    pub builds: Option<String>,
    pub download: Option<String>,
}

#[derive(Deserialize)]
struct Failed {
    error: String,
}

type Library = Arc<Vec<Entry>>;

pub struct Site {
    pub http: reqwest::Client,
    base: String,
    library: Mutex<Option<(Instant, Library)>>,
}

impl Site {
    pub fn new(http: reqwest::Client, base: String) -> Self {
        Self { http, base, library: Mutex::default() }
    }

    /// An address on the site, for a link.
    pub fn link(&self, path: &str) -> String {
        format!("{}/{path}", self.base)
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T, String> {
        let unreachable = |e: reqwest::Error| {
            eprintln!("{path}: {e}");
            "usehopper.dev isn't answering right now. Try again in a few minutes.".to_string()
        };
        let response = self.http.get(self.link(path)).query(query).send().await.map_err(unreachable)?;
        if response.status().is_success() {
            return response.json().await.map_err(unreachable);
        }
        // The site's own errors say what's wrong; Cloudflare's pages don't.
        let status = response.status();
        match response.json::<Failed>().await {
            Ok(failed) => Err(failed.error),
            Err(_) => Err(format!("usehopper.dev answered with an error ({status}). Try again in a few minutes.")),
        }
    }

    pub async fn check(&self, target: &str) -> Result<Checked, String> {
        self.get("api/check", &[("mod", target)]).await
    }

    pub async fn ports(&self) -> Result<Vec<Port>, String> {
        self.get::<Ports>("api/ports", &[]).await.map(|p| p.ports)
    }

    pub async fn library(&self) -> Result<Library, String> {
        let mut kept = self.library.lock().await;
        if let Some((at, entries)) = &*kept {
            if at.elapsed() < KEEP {
                return Ok(entries.clone());
            }
        }
        match self.get::<Vec<Entry>>("api/library/entries", &[]).await {
            Ok(entries) => {
                let entries = Arc::new(entries);
                *kept = Some((Instant::now(), entries.clone()));
                Ok(entries)
            }
            // An old copy is better than none.
            Err(e) => kept.as_ref().map(|(_, entries)| entries.clone()).ok_or(e),
        }
    }
}

/// `net.minecraft.world.entity.Mob#isAlive` is `Mob#isAlive`.
pub fn short(name: &str) -> &str {
    let class = name.split('#').next().unwrap_or(name);
    class.rfind('.').map_or(name, |dot| &name[dot + 1..])
}

/// How well `name` matches `query` (both as [`same`] writes them): lower is better.
fn rank(name: &str, query: &str) -> Option<(u8, usize)> {
    let (full, short) = (same(name), same(short(name)));
    let member = short.rsplit('.').next().unwrap_or(&short);
    let rank = match () {
        _ if full == query || short == query => 0,
        _ if member == query => 1,
        _ if short.starts_with(query) => 2,
        _ if short.contains(query) => 3,
        _ if full.contains(query) => 4,
        _ => return None,
    };
    Some((rank, short.len()))
}

/// People write a member as Mob.isAlive as often as Mob#isAlive.
fn same(name: &str) -> String {
    name.trim().to_lowercase().replace(['#', '$'], ".")
}

/// The entries with a name that matches `query`, best first, each with that name.
pub fn find<'a>(entries: &'a [Entry], query: &str, max: usize) -> Vec<(&'a Entry, &'a str)> {
    let query = same(query);
    let mut found = Vec::new();
    for e in entries {
        let best = e.names.iter().filter_map(|n| rank(n, &query).map(|r| (r, n.as_str()))).min();
        found.extend(best.map(|(r, name)| (r, name, e)));
    }
    found.sort_by_key(|(r, name, _)| (*r, *name));
    found.into_iter().take(max).map(|(_, name, e)| (e, name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, names: &[&str]) -> Entry {
        let names = names.iter().map(|n| n.to_string()).collect();
        let horizon = Side { to: None, status: "missing".into(), notes: String::new() };
        Entry { id: id.into(), names, horizon, sunrise: None }
    }

    #[test]
    fn short_names() {
        assert_eq!(short("net.minecraft.world.entity.Mob#isAlive"), "Mob#isAlive");
        assert_eq!(short("net.minecraft.client.KeyMapping$Category"), "KeyMapping$Category");
        assert_eq!(short("Mob"), "Mob");
    }

    #[test]
    fn the_closest_name_comes_first() {
        let all = [entry("a", &["x.Mobile"]), entry("b", &["x.Entity#isAlive", "x.Mob#isAlive"]), entry("c", &["x.Mob"])];
        let found = |q: &str| find(&all, q, 9).iter().map(|(e, n)| format!("{} {n}", e.id)).collect::<Vec<_>>();
        assert_eq!(found("mob.isalive"), ["b x.Mob#isAlive"]);
        assert_eq!(found("Mob")[0], "c x.Mob");
        assert_eq!(found("Mob").len(), 3);
        assert!(found("isAlive")[0].starts_with("b "));
        assert!(found("nothing").is_empty());
    }
}
