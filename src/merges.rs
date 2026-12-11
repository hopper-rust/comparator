//! Announces merged pull requests, read from GitHub's public API.

use crate::text::{capital, plain};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How long a category (the "Library" of "Library: more names") may be.
const CATEGORY: usize = 30;
const OTHER: &str = "Other changes";
/// Discord's limit for one message.
const MESSAGE: usize = 2000;

#[derive(Deserialize)]
struct User {
    login: String,
}

#[derive(Deserialize)]
struct Pull {
    number: u64,
    title: String,
    html_url: String,
    merged_at: Option<String>,
    user: Option<User>,
    /// Only when one pull request is read, not in a list.
    merged_by: Option<User>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Merge {
    /// The repository's name without its owner, and whether it's the main one (shown as `#12`).
    pub repo: String,
    pub main: bool,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// As GitHub writes it: `2026-12-11T08:19:52Z`. These sort as text.
    pub at: String,
    pub author: String,
    pub by: Option<String>,
}

/// The newest merge already announced in each repository.
pub type Seen = BTreeMap<String, String>;

pub fn load(path: &Path) -> Result<Seen, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Seen::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Written beside the file, then put in place, so a crash can't leave half of it.
pub fn save(path: &Path, seen: &Seen) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    std::fs::write(&part, serde_json::to_vec_pretty(seen).map_err(|e| e.to_string())?).map_err(fail)?;
    std::fs::rename(&part, path).map_err(fail)
}

/// The merges in `pulls` newer than the last one announced, and the newest there is now. A
/// repository seen for the first time announces nothing: its old merges aren't news.
fn news(pulls: Vec<Pull>, last: Option<&String>) -> (Vec<Pull>, String) {
    let newest = pulls.iter().filter_map(|p| p.merged_at.clone()).chain(last.cloned()).max().unwrap_or_default();
    let new = match last {
        Some(last) => pulls.into_iter().filter(|p| p.merged_at.as_ref().is_some_and(|at| at > last)).collect(),
        None => Vec::new(),
    };
    (new, newest)
}

/// What merged in `repos` since `seen`, oldest first, and what to remember once it's announced.
/// A repository that can't be read is skipped and tried again next time.
pub async fn check(http: &reqwest::Client, api: &str, repos: &[String], seen: &Seen) -> (Vec<Merge>, Seen) {
    let (mut merges, mut now) = (Vec::new(), seen.clone());
    for (i, full) in repos.iter().enumerate() {
        match check_one(http, api, full, i == 0, seen.get(full)).await {
            Ok((new, newest)) => {
                merges.extend(new);
                now.insert(full.clone(), newest);
            }
            Err(e) => eprintln!("{full}: {e}"),
        }
    }
    merges.sort_by(|a, b| a.at.cmp(&b.at));
    (merges, now)
}

async fn check_one(
    http: &reqwest::Client,
    api: &str,
    full: &str,
    main: bool,
    last: Option<&String>,
) -> Result<(Vec<Merge>, String), reqwest::Error> {
    let list = format!("{api}/repos/{full}/pulls?state=closed&sort=updated&direction=desc&per_page=50");
    let pulls: Vec<Pull> = http.get(list).send().await?.error_for_status()?.json().await?;
    let (new, newest) = news(pulls, last);
    let mut out = Vec::new();
    for p in new {
        // Who merged it is only in the pull request's own page.
        let one = format!("{api}/repos/{full}/pulls/{}", p.number);
        let one: Pull = http.get(one).send().await?.error_for_status()?.json().await?;
        out.push(Merge {
            repo: full.rsplit('/').next().unwrap_or(full).to_string(),
            main,
            number: p.number,
            title: p.title,
            url: p.html_url,
            at: p.merged_at.unwrap_or_default(),
            author: p.user.map_or_else(|| "ghost".into(), |u| u.login),
            by: one.merged_by.map(|u| u.login),
        });
    }
    Ok((out, newest))
}

/// `"Library: more names"` is `("Library", "More names")`.
fn split(title: &str) -> (String, String) {
    match title.split_once(": ") {
        Some((category, rest)) if category.chars().count() <= CATEGORY && !rest.trim().is_empty() => {
            (capital(category.trim()), capital(rest.trim()))
        }
        _ => (OTHER.to_string(), capital(title.trim())),
    }
}

fn line(m: &Merge) -> String {
    let name = if m.main { format!("#{}", m.number) } else { format!("{}#{}", plain(&m.repo), m.number) };
    let by = m.by.as_ref().map_or_else(String::new, |by| format!(" · merged by {}", plain(by)));
    format!("[{name}](<{}>) {}\n-# {}{by}\n", m.url, plain(&split(&m.title).1), plain(&m.author))
}

/// The messages that announce `merges`, under a heading for each category.
pub fn messages(merges: &[Merge]) -> Vec<String> {
    let Some(last) = merges.last() else { return Vec::new() };
    let mut groups: Vec<(String, Vec<&Merge>)> = Vec::new();
    for m in merges {
        let category = split(&m.title).0;
        match groups.iter_mut().find(|(c, _)| *c == category) {
            Some((_, list)) => list.push(m),
            None => groups.push((category, vec![m])),
        }
    }
    groups.sort_by_key(|(c, _)| c == OTHER);

    let mut out = Vec::new();
    let mut text = format!("**Merged {} UTC**\n", last.at.get(11..16).unwrap_or("??:??"));
    for (category, list) in groups {
        let mut heading = format!("\n**{}**\n", plain(&category));
        for m in list {
            let next = format!("{heading}{}", line(m));
            if text.chars().count() + next.chars().count() > MESSAGE {
                // The category goes on in the next message, under its name again.
                let more = format!("**{}**\n{}", plain(&category), line(m));
                out.push(std::mem::replace(&mut text, more));
            } else {
                text.push_str(&next);
            }
            heading.clear();
        }
    }
    out.push(text);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merge(number: u64, title: &str) -> Merge {
        Merge {
            repo: "hopper".into(),
            main: true,
            number,
            title: title.into(),
            url: format!("https://github.com/hopper-rust/hopper/pull/{number}"),
            at: "2026-12-11T08:19:52Z".into(),
            author: "someone".into(),
            by: Some("selfmonoraque5".into()),
        }
    }

    fn pull(number: u64, merged_at: Option<&str>) -> Pull {
        Pull {
            number,
            title: "Library: x".into(),
            html_url: String::new(),
            merged_at: merged_at.map(Into::into),
            user: None,
            merged_by: None,
        }
    }

    #[test]
    fn one_merge() {
        let text = "**Merged 08:19 UTC**\n\n**Library**\n\
            [#120](<https://github.com/hopper-rust/hopper/pull/120>) Inherited methods\n\
            -# someone · merged by selfmonoraque5\n";
        assert_eq!(messages(&[merge(120, "Library: inherited methods")]), [text]);
        assert!(messages(&[]).is_empty());
    }

    #[test]
    fn merges_are_grouped_and_the_unnamed_ones_come_last() {
        let all = [merge(1, "Fix a typo"), merge(2, "Library: a"), merge(3, "Server: b"), merge(4, "library: c")];
        let all = messages(&all);
        assert_eq!(all.len(), 1);
        let order = ["**Library**", "[#2]", "[#4]", "**Server**", "[#3]", "**Other changes**", "[#1]"];
        let places: Vec<_> = order.iter().map(|s| all[0].find(s).unwrap()).collect();
        assert!(places.is_sorted(), "{}", all[0]);
        assert_eq!(all[0].matches("**Library**").count(), 1);
    }

    #[test]
    fn a_title_cannot_format_or_ping() {
        let text = messages(&[merge(1, "Library: @everyone [x](http://bad)")]).remove(0);
        assert!(text.contains("\\@everyone \\[x\\]\\(http://bad\\)"), "{text}");
    }

    #[test]
    fn many_merges_fit_discords_limit() {
        let all: Vec<_> = (0..60).map(|n| merge(n, "Library: a fairly long title for a pull request")).collect();
        let out = messages(&all);
        assert!(out.len() > 1 && out.iter().all(|m| m.chars().count() <= MESSAGE));
        let text = out.concat();
        assert!(all.iter().all(|m| text.contains(&format!("[#{}]", m.number))));
    }

    #[test]
    fn only_new_merges_are_news() {
        let (eight, nine) = ("2026-12-11T08:00:00Z".to_string(), "2026-12-11T09:00:00Z".to_string());
        let pulls = || vec![pull(3, Some(&nine)), pull(2, None), pull(1, Some(&eight))];
        // The first time, nothing is: the newest is only remembered.
        let (new, newest) = news(pulls(), None);
        assert!(new.is_empty());
        assert_eq!(newest, nine);
        let (new, newest) = news(pulls(), Some(&eight));
        assert_eq!(new.iter().map(|p| p.number).collect::<Vec<_>>(), [3]);
        assert!(news(pulls(), Some(&newest)).0.is_empty());
        // A repository with no merges yet announces its first one.
        assert_eq!(news(vec![], None).1, "");
        assert_eq!(news(pulls(), Some(&String::new())).0.len(), 2);
    }

    #[test]
    fn what_was_announced_is_kept() {
        let path = std::env::temp_dir().join(format!("comparator-test-{}.json", std::process::id()));
        assert!(load(&path).unwrap().is_empty());
        let seen = Seen::from([("a/b".to_string(), "2026".to_string())]);
        save(&path, &seen).unwrap();
        save(&path, &seen).unwrap();
        assert_eq!(load(&path).unwrap(), seen);
        std::fs::remove_file(path).unwrap();
    }
}
