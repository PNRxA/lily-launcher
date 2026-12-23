//! The list of games: games.toml, as built in and as fetched from the main branch.

use std::collections::HashSet;

use serde::Deserialize;

use crate::{OWNER, online::Service, releases::Platform};

pub const EMBEDDED: &str = include_str!("../games.toml");
include!(concat!(env!("OUT_DIR"), "/covers.rs"));

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Game {
    pub id: String,
    #[serde(default)]
    pub repo: String,
    pub title: String,
    #[serde(default)]
    pub tagline: String,
    /// Whether friends can join through the online service.
    #[serde(default)]
    pub online: bool,
    linux: Option<String>,
    windows: Option<String>,
    macos: Option<String>,
}

impl Game {
    pub fn new(id: &str, repo: &str, title: &str) -> Self {
        Self { id: id.into(), repo: repo.into(), title: title.into(), ..Self::default() }
    }

    /// The program to start, where games.toml names one.
    pub fn program(&self, platform: Platform) -> Option<&str> {
        match platform {
            Platform::Linux => self.linux.as_deref(),
            Platform::Windows => self.windows.as_deref(),
            Platform::Mac => self.macos.as_deref(),
        }
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{OWNER}/{}", self.repo)
    }

    /// The list may come from the network, and ids become folders: only the harmless gets through.
    fn checked(mut self) -> Option<Self> {
        if self.repo.is_empty() {
            self.repo.clone_from(&self.id);
        }
        let id_ok = (1..=64).contains(&self.id.len())
            && self.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !self.id.starts_with('-')
            && !reserved(&self.id);
        let repo_ok = (1..=100).contains(&self.repo.len())
            && self.repo.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            && !self.repo.starts_with('.');
        let programs_ok = [&self.linux, &self.windows, &self.macos]
            .into_iter()
            .flatten()
            .all(|p| crate::archive::safe_path(p).is_ok());
        self.title = line(&self.title, 60);
        self.tagline = line(&self.tagline, 200);
        (id_ok && repo_ok && programs_ok && !self.title.is_empty()).then_some(self)
    }
}

/// Names Windows keeps for devices.
pub fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

fn line(text: &str, max: usize) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(max).collect();
    text.trim().to_owned()
}

pub struct Catalog {
    pub games: Vec<Game>,
    /// The service for online play, if there is one yet.
    pub online: Option<Service>,
}

/// Reads a list and leaves out entries that are not in order. `None` if no game is left.
pub fn parse(text: &str) -> Option<Catalog> {
    #[derive(Deserialize)]
    struct File {
        game: Vec<toml::Value>,
        online: Option<toml::Value>,
    }
    let file: File = toml::from_str(text).ok()?;
    let mut seen = HashSet::new();
    let games: Vec<Game> = file
        .game
        .into_iter()
        .filter_map(|value| value.try_into::<Game>().ok()?.checked())
        .filter(|game| seen.insert(game.id.clone()))
        .take(200)
        .collect();
    let online = file.online.as_ref().and_then(|o| Service::parse(o.get("server")?.as_str()?));
    (!games.is_empty()).then_some(Catalog { games, online })
}

pub fn embedded() -> Catalog {
    parse(EMBEDDED).expect("the built-in games.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_list_is_complete() {
        let Catalog { games, online } = embedded();
        assert_eq!(online.is_some(), EMBEDDED.contains("\n[online]"));
        assert_eq!(games.len(), EMBEDDED.matches("\n[[game]]").count());
        for game in games {
            assert!(COVERS.iter().any(|(id, _)| *id == game.id), "{} has no cover", game.id);
            assert!(!game.tagline.is_empty());
        }
    }

    #[test]
    fn bad_entries_are_dropped_and_good_ones_kept() {
        let titles = |text: &str| Some(parse(text)?.games.into_iter().map(|g| g.title).collect::<Vec<_>>());
        let entry = |id: &str, more: &str| format!("[[game]]\nid = {id:?}\ntitle = \"T\"\n{more}\n");
        for bad in ["", "..", "a/b", "a\\b", "A", "-a", "con", "com1", "a.b", "ä", "a b", &"a".repeat(65)] {
            assert_eq!(titles(&entry(bad, "")), None, "{bad:?}");
        }
        for bad in [
            "repo = \"..\"",
            "repo = \"a/b\"",
            "repo = \"a?b\"",
            "linux = \"../../bin/sh\"",
            "macos = \"/bin/sh\"",
            "repo = 3",
        ] {
            assert_eq!(titles(&entry("ok", bad)), None, "{bad}");
        }
        assert_eq!(titles("nonsense ["), None);
        assert_eq!(titles(""), None);

        let text =
            format!("{}{}{}", entry("../x", ""), entry("ok", "future = 1\nlinux = \"bin/run\""), entry("ok", ""));
        let games = parse(&text).unwrap().games;
        assert_eq!(games.len(), 1);
        assert_eq!((games[0].id.as_str(), games[0].repo.as_str()), ("ok", "ok"));
        assert_eq!(games[0].program(Platform::Linux), Some("bin/run"));
        assert_eq!(titles("[[game]]\nid=\"a\"\ntitle=\"\\u0007 x\\n\"").unwrap(), ["x"]);
    }

    #[test]
    fn the_online_service_is_optional_and_checked() {
        let game = "[[game]]\nid = \"a\"\ntitle = \"A\"\nonline = true\n";
        let online = |text: &str| {
            let catalog = parse(&format!("{game}{text}")).expect("the games, whatever the service");
            assert!(catalog.games[0].online);
            catalog.online
        };
        assert_eq!(online(""), None);
        assert_eq!(online("[online]\nserver = \"192.0.2.1:7000\""), Service::parse("192.0.2.1:7000"));
        let bad = ["", "server = 3", "server = \"http://a.org\"", "url = \"a.org\""];
        for bad in bad.map(|line| format!("[online]\n{line}")) {
            assert_eq!(online(&bad), None, "{bad}");
        }
        assert_eq!(online("[[online]]\nserver = \"a.org\""), None);
        assert!(!parse("[[game]]\nid = \"a\"\ntitle = \"A\"").unwrap().games[0].online);
    }
}
