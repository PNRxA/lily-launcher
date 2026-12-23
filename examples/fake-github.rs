//! Serves made-up releases, to see the launcher in all its states:
//!
//! ```sh
//! cargo run --example fake-github          # prints the variables to start the launcher with
//! ```
//!
//! While it runs, type a line: `new <id>` publishes a newer version of a game, `empty <id>` one
//! without downloads, `bad <id>` one with a wrong checksum, `limit` and `ok` switch the rate limit,
//! `online ok`, `online draining` and so on the state of the service for online play (`off` for none), and
//! `launcher <file>` publishes a launcher, as tools/package.py makes it.

#[path = "../tests/fake/mod.rs"]
mod fake;

use std::{
    collections::HashMap,
    env,
    io::stdin,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use fake::{Fake, FakeRelease, File, Reply, file, release, tar_gz, zip};
use launcher::releases::Platform;

const GAMES: [(&str, &str); 5] = [
    ("coop-action-rpg", "zip"),
    ("tumblefire", "zip"),
    ("hearthmoor", "tar.gz"),
    ("dassie-bay", "tar.gz"),
    ("tusk-and-tide", "tar.gz"),
];

/// A "game" that sleeps, among enough noise to see it download.
fn game(id: &str, format: &str, version: u32) -> File {
    let mut noise = vec![0_u8; 24 << 20];
    let mut x = 1_u32 + version;
    for byte in &mut noise {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *byte = x as u8;
    }
    let script = b"#!/bin/sh\nexec sleep \"${FAKE_GAME_SECONDS:-20}\"\n";
    let (platform, program) = match Platform::current() {
        Platform::Linux => ("linux-x86_64", format!("{id}.x86_64")),
        Platform::Windows => ("windows-x86_64", format!("{id}.exe")),
        Platform::Mac => ("macos-universal", format!("{id}.app/Contents/MacOS/{id}")),
    };
    let name = format!("{id}-0.{version}.0-{platform}");
    let (program, data) = (format!("{name}/{program}"), format!("{name}/{id}.pck"));
    let entries: [fake::Entry; 2] = [(&program, script, 0o755), (&data, &noise, 0o644)];
    let bytes = if format == "zip" { zip(&entries) } else { tar_gz(&entries) };
    let speed = env::var("FAKE_SPEED").ok().and_then(|s| s.parse().ok()).unwrap_or(6_000_000);
    File { speed, ..file(&format!("{name}.{format}"), bytes) }
}

/// The date of `days` ago, near enough.
fn date(days: u64) -> String {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 86400 - days;
    let (mut year, mut left) = (1970, days);
    let leap = |y: u64| y.is_multiple_of(4);
    while left >= 365 + u64::from(leap(year)) {
        left -= 365 + u64::from(leap(year));
        year += 1;
    }
    let mut month = 0;
    let lengths = [31, 28 + u64::from(leap(year)), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    while left >= lengths[month] {
        left -= lengths[month];
        month += 1;
    }
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() % 86400;
    format!("{year}-{:02}-{:02}T{:02}:{:02}:00Z", month + 1, left + 1, seconds / 3600, seconds / 60 % 60)
}

fn main() {
    let port = env::args().nth(1).and_then(|p| p.parse().ok()).unwrap_or(8765);
    let fake = Fake::start(port);
    let mut versions: HashMap<&str, Vec<(u32, &str)>> = GAMES.iter().map(|(id, _)| (*id, vec![(1, "")])).collect();
    versions.insert("tumblefire", vec![(1, "empty")]);
    versions.insert("dassie-bay", vec![]);
    let publish = |id: &str, versions: &[(u32, &str)]| {
        let format = GAMES.iter().find(|(i, _)| *i == id).unwrap().1;
        let made = |(version, kind): &(u32, &str)| {
            let mut files = if *kind == "empty" { vec![] } else { vec![game(id, format, *version)] };
            if *kind == "bad" {
                files[0].digest = Some(format!("sha256:{}", "0".repeat(64)));
            }
            let days = if *kind == "empty" { 0 } else { 9 - u64::from(*version).min(9) };
            let notes = "## What's changed\n\n* A made-up change, to have something to read\n* Another one that needs a few \
                         more words, so that it goes on in the next line of the window\n\n**Full Changelog**: nowhere";
            FakeRelease { notes: notes.into(), ..release(&format!("v0.{version}.0"), &date(days), files) }
        };
        fake.releases(id, versions.iter().rev().map(made).collect());
    };
    for (id, versions) in &versions {
        publish(id, versions);
    }
    // Without the real service, which nothing made up may contact, and with every game online.
    let real =
        |line: &&str| !(line.starts_with("[online]") || line.starts_with("server = ") || line.starts_with("online = "));
    let plain = launcher::catalog::EMBEDDED.lines().filter(real).collect::<Vec<_>>().join("\n");
    let list = plain.replace("\ntagline = ", "\nonline = true\ntagline = ");
    let list = format!("{list}\n[online]\nserver = \"{}\"\n", fake.online_server());
    let online = |status: &str| {
        let list = if status == "off" { plain.as_str() } else { list.as_str() };
        fake.put("/raw/PNRxA/lily-launcher/main/games.toml", list);
        let body = format!(r#"{{"service":"lilypad","status":"{status}","version":"0.1.0"}}"#);
        fake.online(if status == "ok" { 200 } else { 503 }, &body);
    };
    online("ok");
    fake.releases("lily-launcher", vec![]);

    let bases = fake.bases();
    println!(
        "LILY_API_URL={} LILY_RAW_URL={} LILY_DOWNLOAD_URL={} LILY_DATA_DIR=<somewhere>",
        bases.api, bases.raw, bases.download
    );
    for line in stdin().lines().map_while(Result::ok) {
        let mut words = line.split_whitespace();
        match (words.next().unwrap_or_default(), words.next()) {
            (kind @ ("new" | "empty" | "bad"), Some(id)) => {
                let Some((id, list)) =
                    GAMES.iter().find(|(i, _)| *i == id).map(|(i, _)| (i, versions.get_mut(i).unwrap()))
                else {
                    println!("no such game");
                    continue;
                };
                let kind = ["new", "empty", "bad"].into_iter().find(|k| *k == kind).unwrap();
                list.push((list.last().map_or(1, |(v, _)| v + 1), kind));
                publish(id, list);
            }
            ("limit", _) => {
                let wait = ("Retry-After".into(), Duration::from_secs(1500).as_secs().to_string());
                fake.refuse(Some(Reply { status: 403, headers: vec![wait], ..Reply::default() }));
            }
            ("ok", _) => fake.refuse(None),
            ("online", Some(status)) => online(status),
            ("launcher", Some(path)) => match std::fs::read(path) {
                Ok(bytes) => {
                    let name = path.rsplit('/').next().unwrap();
                    let version = name.split('-').nth(2).unwrap_or_default();
                    fake.releases(
                        "lily-launcher",
                        vec![release(&format!("v{version}"), &date(0), vec![file(name, bytes)])],
                    );
                }
                Err(e) => println!("{e}"),
            },
            _ => println!("new <id>, empty <id>, bad <id>, limit, ok, online <status>, launcher <file>"),
        }
        println!("done");
    }
    // Without a terminal there is nothing more to say.
    loop {
        std::thread::park();
    }
}
