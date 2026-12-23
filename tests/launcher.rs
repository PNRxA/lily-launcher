//! The whole launcher but its window, against a stand-in for GitHub.

mod fake;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use fake::{Entry, Fake, File, Reply, file, release, tar_gz, zip};
use launcher::{
    archive,
    engine::{Command, Config, Engine, GameView, Online, Phase, View},
    releases::Platform,
    store::Store,
};

const LIST: &str = "[[game]]\nid = \"pond\"\ntitle = \"Pond\"\n[[game]]\nid = \"reed\"\ntitle = \"Reed\"\n";

/// A folder that goes away with the test.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lily-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct World {
    fake: Fake,
    temp: Temp,
}

impl World {
    fn new(name: &str) -> Self {
        let fake = Fake::start(0);
        fake.put("/raw/PNRxA/lily-launcher/main/games.toml", LIST);
        fake.releases("lily-launcher", vec![]);
        fake.releases("reed", vec![]);
        Self { fake, temp: Temp::new(name) }
    }

    fn start(&self) -> Player {
        self.start_with(|_| {})
    }

    fn start_with(&self, change: impl FnOnce(&mut Config)) -> Player {
        let mut config = Config::new(self.temp.0.clone());
        config.bases = self.fake.bases();
        // Only when asked, and then for real.
        (config.check_every, config.check_every_building, config.max_age) = (3600, 3600, 0);
        (config.online_least, config.online_timeout) = (Duration::ZERO, Duration::from_millis(500));
        config.exe = None;
        change(&mut config);
        let player = Player { engine: Engine::start(config, || {}) };
        player.wait("the first check", |v| v.checks > 0);
        player
    }

    fn store(&self) -> Store {
        Store { root: self.temp.0.clone() }
    }

    fn folders(&self) -> Vec<String> {
        let entries = fs::read_dir(self.store().game("pond")).into_iter().flatten().flatten();
        let mut names: Vec<_> =
            entries.filter(|e| e.path().is_dir()).map(|e| e.file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

struct Player {
    engine: Engine,
}

impl Player {
    fn send(&self, command: Command) {
        self.engine.send(command);
    }

    fn wait(&self, what: &str, done: impl Fn(&View) -> bool) -> Arc<View> {
        let start = Instant::now();
        loop {
            let view = self.engine.view();
            if done(&view) {
                return view;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "waited in vain for {what}: {view:#?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn pond(&self, what: &str, done: impl Fn(&GameView) -> bool) -> GameView {
        self.wait(what, |v| done(&v.games[0])).games[0].clone()
    }

    fn installed(&self, version: &str) -> GameView {
        self.pond(version, |g| g.installed.as_deref() == Some(version) && g.job.is_none())
    }

    fn refresh(&self) {
        let before = self.engine.view().checks;
        self.send(Command::Refresh);
        self.wait("a check", |v| v.checks > before);
    }
}

/// Where the program of a game is, and an archive with it for this system.
fn program(top: &str) -> String {
    match Platform::current() {
        Platform::Linux => format!("{top}pond.x86_64"),
        Platform::Windows => format!("{top}pond.exe"),
        Platform::Mac => format!("{top}Pond.app/Contents/MacOS/Pond"),
    }
}

fn pond(version: &str, script: &str) -> File {
    let token = match Platform::current() {
        Platform::Linux => "linux-x86_64",
        Platform::Windows => "windows-x86_64",
        Platform::Mac => "macos-universal",
    };
    let top = format!("pond-{version}-{token}/");
    let data = format!("{top}pond.pck");
    file(
        &format!("pond-{version}-{token}.zip"),
        zip(&[(&program(&top), script.as_bytes(), 0o644), (&data, version.as_bytes(), 0o644)]),
    )
}

fn date(day: u32) -> String {
    format!("2026-01-{day:02}T10:00:00Z")
}

#[test]
fn installs_updates_and_uninstalls() {
    let world = World::new("cycle");
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", "")])]);
    let player = world.start();
    player.send(Command::SetAutoUpdate(false));

    let game = player.pond("an offer", |g| g.available.is_some());
    assert_eq!((game.available.as_deref(), &game.installed), (Some("v0.1.0"), &None));
    assert_eq!(game.notes[0].text, "Notes of v0.1.0");
    player.send(Command::Install("pond".into()));
    let game = player.installed("v0.1.0");
    let dir = game.dir.unwrap();
    assert_eq!((dir.clone(), game.available), (world.store().game("pond").join("0.1.0"), None));
    assert_eq!(fs::read(dir.join("pond.pck")).unwrap(), b"0.1.0");
    #[cfg(unix)]
    {
        // The archive did not say that it can run.
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(dir.join(program("")).metadata().unwrap().permissions().mode() & 0o111, 0o111);
        let usual = world.store().game("pond").metadata().unwrap().permissions();
        assert_eq!(dir.metadata().unwrap().permissions(), usual);
    }

    // Without the automatic updates a new release is only offered.
    world.fake.releases(
        "pond",
        vec![
            release("v0.2.0", &date(2), vec![pond("0.2.0", "")]),
            release("v0.1.0", &date(1), vec![pond("0.1.0", "")]),
        ],
    );
    player.refresh();
    let game = player.pond("an update", |g| g.available.as_deref() == Some("v0.2.0"));
    assert_eq!((game.installed.as_deref(), game.job), (Some("v0.1.0"), None));
    player.send(Command::Install("pond".into()));
    player.installed("v0.2.0");
    assert_eq!(world.folders(), ["0.2.0"]);

    // With them it is installed, even if the same release got new files.
    let mut rebuilt = pond("0.2.0", "# better");
    rebuilt.name = rebuilt.name.replace("0.2.0-", "");
    world.fake.releases("pond", vec![release("v0.2.0", &date(2), vec![rebuilt])]);
    player.send(Command::SetAutoUpdate(true));
    player.refresh();
    player.pond("the rebuilt release", |g| g.dir.as_ref().is_some_and(|d| d.ends_with("0.2.0-2")));
    assert_eq!(world.folders(), ["0.2.0-2"]);

    fs::write(world.temp.0.join("not-ours"), "").unwrap();
    player.send(Command::Uninstall("pond".into()));
    player.pond("the uninstallation", |g| g.installed.is_none());
    assert!(!world.store().game("pond").exists() && world.temp.0.join("not-ours").exists());
    assert!(player.engine.view().settings.auto_update);
}

#[test]
fn a_release_without_downloads_is_no_error() {
    let world = World::new("empty");
    world.fake.releases("pond", vec![release("v0.1.0", "2099-01-01T00:00:00Z", vec![])]);
    let player = world.start();
    let view = player.engine.view();
    assert_eq!(view.games[0].hint.as_deref(), Some("v0.1.0 is being built"));
    assert!(view.games.iter().all(|g| g.error.is_none() && g.available.is_none() && g.known));

    // The older one stays installable meanwhile.
    let old = release("v0.1.0", &date(1), vec![pond("0.1.0", "")]);
    world.fake.releases("pond", vec![release("v0.2.0", "2099-01-01T00:00:00Z", vec![]), old]);
    player.refresh();
    let game = player.pond("the old one", |g| g.available.is_some());
    assert_eq!((game.available.as_deref(), game.hint.as_deref()), (Some("v0.1.0"), Some("v0.2.0 is being built")));
}

/// macOS is often the last to be built, by hours.
#[test]
fn a_download_that_comes_later_is_picked_up() {
    let world = World::new("later");
    let old = || release("v0.1.0", &date(1), vec![pond("0.1.0", "")]);
    world.fake.releases("pond", vec![old()]);
    let player = world.start_with(|c| (c.check_every, c.check_every_building) = (3600, 1));
    player.send(Command::Install("pond".into()));
    player.installed("v0.1.0");

    // What the others got, with the list of checksums as it is by then.
    let own = File { digest: None, ..pond("0.2.0", "") };
    let line = |f: &File| format!("{}  {}\n", fake::sha256(&f.bytes), f.name);
    let other = file("pond-0.2.0-other.zip", b"x".to_vec());
    let sums = |text: String| file("SHA256SUMS", text.into_bytes());
    let new = |date: &str, files: Vec<File>| {
        let first = vec![other.clone(), sums(line(&other))];
        world.fake.releases("pond", vec![release("v0.2.0", date, if files.is_empty() { first } else { files }), old()]);
    };
    let downloads = || world.fake.count("/storage", 200);
    let before = downloads();
    let waits = |hint: &str| {
        let game = player.pond(hint, |g| g.hint.as_deref() == Some(hint));
        assert_eq!((game.installed.as_deref(), game.available, game.error), (Some("v0.1.0"), None, None));
        assert_eq!((game.job, downloads()), (None, before));
    };

    // While it is young, the launcher looks again soon. Later it takes its time.
    new("2099-01-01T00:00:00Z", vec![]);
    player.refresh();
    waits("v0.2.0 is being built");
    let checks = player.engine.view().checks;
    player.wait("checks at the faster pace", |v| v.checks > checks + 1);
    new(&date(2), vec![]);
    waits(&format!("v0.2.0 has no {} download", Platform::current().name()));
    player.wait("the end of the check", |v| !v.checking);
    let checks = player.engine.view().checks;
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(player.engine.view().checks, checks);

    // Not in the checksums yet, against the rules: no harm, and the next check reads them again.
    new(&date(2), vec![other.clone(), sums(line(&other)), own.clone()]);
    player.refresh();
    let game = player.pond("no checksum", |g| g.error.is_some());
    assert!(game.error.unwrap().starts_with("No checksum yet"));
    assert_eq!(game.installed.as_deref(), Some("v0.1.0"));
    new(&date(2), vec![other.clone(), sums(line(&other) + &line(&own)), own.clone()]);
    player.refresh();
    let game = player.installed("v0.2.0");
    assert_eq!((game.hint, game.available, game.error), (None, None, None));
}

#[test]
fn bad_downloads_leave_the_old_version_alone() {
    let world = World::new("bad");
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", "")])]);
    let player = world.start();
    player.send(Command::Install("pond".into()));
    player.installed("v0.1.0");

    let wrong = File { digest: Some(format!("sha256:{}", "0".repeat(64))), ..pond("0.2.0", "") };
    let none = File { digest: None, ..pond("0.2.0", "") };
    let cut = File { cut: Some(100), ..pond("0.2.0", "") };
    let evil = File { name: pond("0.2.0", "").name, ..file("", zip(&[("../../../evil", b"x", 0o755)])) };
    let empty = File { name: pond("0.2.0", "").name, ..file("", zip(&[("README.txt", b"x", 0o644)])) };
    let cases = [
        (wrong, "does not match"),
        (none, "no checksum"),
        (cut, "interrupted"),
        (evil, "Unsafe path"),
        (empty, "no program"),
    ];
    for (bad, message) in cases {
        world.fake.releases("pond", vec![release("v0.2.0", &date(2), vec![bad])]);
        player.refresh(); // which also starts the update
        let game = player.pond(message, |g| g.error.as_ref().is_some_and(|e| e.contains(message)));
        assert_eq!((game.installed.as_deref(), game.job), (Some("v0.1.0"), None));
        let error = game.error.unwrap();
        assert!(error.lines().next().unwrap().len() < 26 && error.lines().count() > 1, "{error}");
        assert_eq!(fs::read(game.dir.unwrap().join("pond.pck")).unwrap(), b"0.1.0");
        assert_eq!(world.folders(), ["0.1.0"], "{message}");
        // It does not try the same again and again.
        let asked = world.fake.count("/storage", 200);
        std::thread::sleep(Duration::from_millis(900));
        assert_eq!(world.fake.count("/storage", 200), asked);
        player.send(Command::DismissError("pond".into()));
        player.pond("silence", |g| g.error.is_none());
    }
    assert!(!world.temp.0.join("evil").exists());

    // A list of checksums does as well as GitHub's own.
    let good = File { digest: None, ..pond("0.2.0", "") };
    let sums = file("SHA256SUMS", format!("{}  {}\n", fake::sha256(&good.bytes), good.name).into_bytes());
    world.fake.releases("pond", vec![release("v0.2.0", &date(2), vec![good, sums])]);
    player.refresh();
    player.installed("v0.2.0");
}

#[test]
fn only_real_news_is_an_update() {
    let world = World::new("news");
    let old = || release("v0.1.0", &date(1), vec![pond("0.1.0", "")]);
    world.fake.releases("pond", vec![old()]);
    let player = world.start();
    player.send(Command::Install("pond".into()));
    player.installed("v0.1.0");
    let downloads = || world.fake.count("/storage", 200);
    let quiet = |hint: Option<&str>, what: &str| {
        let before = downloads();
        for _ in 0..3 {
            player.refresh();
            std::thread::sleep(Duration::from_millis(100)); // for an update that should not start
        }
        let game = player.engine.view().games[0].clone();
        assert_eq!((game.available, game.replaced, game.job), (None, false, None), "{what}");
        assert_eq!(game.hint.as_deref(), hint, "{what}");
        assert_eq!(downloads(), before, "{what}");
        game.installed.unwrap()
    };

    quiet(None, "the same release");
    world.fake.releases("pond", vec![release("v0.1.0", &date(9), vec![pond("0.1.0", "")])]);
    quiet(None, "the same release, published again");
    world.fake.releases("pond", vec![release("0.1", &date(9), vec![File { digest: None, ..pond("0.1.0", "") }])]);
    quiet(None, "the same version by another tag, without a digest");
    world.fake.releases("pond", vec![release("v0.2.0", &date(2), vec![]), old()]);
    let hint = format!("v0.2.0 has no {} download", Platform::current().name());
    quiet(Some(&hint), "a newer release with nothing to download");

    // Another file under the same version is news, once.
    let fixed = || release("v0.1.0", &date(1), vec![pond("0.1.0", "# fixed")]);
    world.fake.releases("pond", vec![fixed()]);
    player.send(Command::SetAutoUpdate(false));
    player.refresh();
    let game = player.pond("the replaced file", |g| g.available.is_some());
    assert_eq!((game.available.as_deref(), game.replaced), (Some("v0.1.0"), true));
    let before = downloads();
    player.send(Command::SetAutoUpdate(true));
    player.pond("the replaced version", |g| g.available.is_none() && g.job.is_none());
    assert_eq!(downloads(), before + 1);
    quiet(None, "the replaced file, installed");

    // A release that is taken back stays with those who have it.
    world.fake.releases("pond", vec![release("v0.2.0", &date(2), vec![pond("0.2.0", "")]), fixed()]);
    player.refresh();
    player.installed("v0.2.0");
    world.fake.releases("pond", vec![fixed()]);
    assert_eq!(quiet(None, "a withdrawn release"), "v0.2.0");
    world.fake.releases("pond", vec![release("v0.2.0", &date(2), vec![]), fixed()]);
    assert_eq!(quiet(None, "a release that lost its files"), "v0.2.0");
    world.fake.releases("pond", vec![]);
    assert_eq!(quiet(None, "no releases at all"), "v0.2.0");
    drop(player);
    assert_eq!(world.start().installed("v0.2.0").available, None);
}

#[test]
fn downloads_can_be_cancelled() {
    let world = World::new("cancel");
    let mut slow = pond("0.1.0", &"x".repeat(2_000_000));
    slow.speed = 200_000;
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![slow])]);
    let player = world.start();
    player.send(Command::Install("pond".into()));
    let progress = player.pond("progress", |g| g.job.is_some_and(|j| j.done > 0 && j.speed > 0.0)).job.unwrap();
    assert_eq!(progress.phase, Phase::Downloading);
    assert!(progress.done < progress.total);
    player.send(Command::Cancel("pond".into()));
    let game = player.pond("the end of it", |g| g.job.is_none());
    assert_eq!((game.installed, game.error), (None, None));
    player.wait("a clean folder", |_| world.folders().is_empty());
    // And again.
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", "")])]);
    player.refresh();
    player.send(Command::Install("pond".into()));
    player.installed("v0.1.0");
}

#[test]
fn asks_politely_and_copes_with_no_answer() {
    let world = World::new("polite");
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", "")])]);
    let player = world.start();
    player.send(Command::Install("pond".into()));
    player.installed("v0.1.0");
    player.refresh();
    // Unchanged answers come as 304 and keep what is known.
    assert_eq!(world.fake.count("/api/repos/PNRxA/pond/releases", 200), 1);
    assert_eq!(world.fake.count("/api/repos/PNRxA/pond/releases", 304), 1);
    assert_eq!(player.engine.view().games[0].notes.len(), 1);

    let wait = ("Retry-After".into(), "600".into());
    world.fake.refuse(Some(Reply { status: 403, headers: vec![wait], ..Reply::default() }));
    player.refresh();
    let view = player.engine.view();
    assert!(view.notice.as_ref().unwrap().contains("Next check in 10 min"), "{:?}", view.notice);
    assert_eq!(view.games[0].installed.as_deref(), Some("v0.1.0"));
    // It keeps to that, even when asked.
    let asked = world.fake.count("/api", 403);
    player.send(Command::Refresh);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!((world.fake.count("/api", 403), player.engine.view().checking), (asked, false));

    // Another start soon afterwards has fresh enough answers.
    drop(player);
    let all = world.fake.count("/api", 200) + world.fake.count("/api", 304);
    let player = world.start_with(|c| c.max_age = 600);
    assert_eq!(player.engine.view().notice, None);
    assert_eq!(world.fake.count("/api", 200) + world.fake.count("/api", 304), all);
    assert_eq!(world.fake.count("/api", 403), asked);

    // Without any network there is what there was.
    drop(player);
    world.fake.refuse(None);
    let player = world.start_with(|c| c.bases.raw = "http://127.0.0.1:9".into());
    let view = player.engine.view();
    assert!(view.notice.as_ref().unwrap().contains("out of reach"));
    let game = view.games.iter().find(|g| g.game.id == "pond").unwrap();
    assert_eq!((game.installed.as_deref(), game.known), (Some("v0.1.0"), true));
}

#[test]
fn the_list_of_games_can_grow_and_shrink() {
    let world = World::new("list");
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", "")])]);
    let player = world.start();
    player.send(Command::Install("pond".into()));
    player.installed("v0.1.0");
    drop(player);

    let cover = [b"\x89PNG".as_slice(), &[0; 40]].concat();
    world.fake.put("/raw/PNRxA/lily-launcher/main/assets/covers/new-one.png", cover);
    let list = "[[game]]\nid = \"new-one\"\ntitle = \"New\"\n[[game]]\nid = \"../../bad\"\ntitle = \"Bad\"\n";
    world.fake.put("/raw/PNRxA/lily-launcher/main/games.toml", list);
    let player = world.start();
    let view = player.wait("the cover", |v| v.games.iter().any(|g| g.cover.is_some()));
    let titles: Vec<_> = view.games.iter().map(|g| (g.game.title.as_str(), g.installed.is_some())).collect();
    assert_eq!(titles, [("New", false), ("Pond", true)]);
}

#[test]
fn interruptions_and_lost_records_are_survived() {
    let world = World::new("recovery");
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", "")])]);
    let player = world.start();
    player.send(Command::Install("pond".into()));
    player.installed("v0.1.0");
    drop(player);

    let store = world.store();
    let home = store.game("pond");
    let first = store.load("pond").unwrap();
    // Killed while unpacking a new version, and with a half-written record.
    fs::create_dir_all(home.join(".new-7/unpacked")).unwrap();
    fs::create_dir_all(home.join("0.2.0")).unwrap();
    fs::write(home.join("0.2.0").join("pond.pck"), "half").unwrap();
    for broken in ["", "{\"tag\": ", "{}"] {
        fs::write(home.join("installed.json"), broken).unwrap();
        assert_eq!(store.load("pond").as_ref(), Some(&first));
    }
    fs::remove_file(home.join("installed.json")).unwrap();
    // A record cannot point outside.
    let mut outside = first.clone();
    outside.dir = "../..".into();
    fs::write(home.join("installed.json"), serde_json::to_vec(&outside).unwrap()).unwrap();
    assert_eq!(store.load("pond").as_ref(), Some(&first));

    let player = world.start();
    player.installed("v0.1.0");
    assert_eq!(world.folders(), ["0.1.0"]);

    // Files that are gone mean that it is not installed.
    drop(player);
    fs::remove_file(home.join("0.1.0").join(program(""))).unwrap();
    assert_eq!(store.load("pond"), None);
}

#[test]
fn offers_only_newer_launchers() {
    let world = World::new("self");
    world.fake.releases("pond", vec![]);
    let launcher = |version: &str| {
        let mut asset = pond(version, "");
        asset.name = asset.name.replace("pond", "lily-launcher");
        release(&format!("v{version}"), &date(1), vec![asset])
    };
    world.fake.releases("lily-launcher", vec![release("v99.1.0", &date(2), vec![]), launcher("99.0.0")]);
    let player = world.start();
    let view = player.engine.view();
    assert_eq!((view.launcher.update.as_deref(), view.launcher.can_install), (Some("v99.0.0"), false));
    // The download page is that of the version with a download, not of the newest.
    assert_eq!(view.launcher.tag.as_deref(), Some("v99.0.0"));
    world.fake.releases("lily-launcher", vec![launcher(launcher::VERSION), launcher("0.0.1")]);
    player.refresh();
    player.wait("no offer", |v| v.launcher.update.is_none() && v.launcher.tag.is_none());
}

/// A made-up launcher on a Mac, in an .app that the player has given another name.
#[cfg(unix)]
struct MacLauncher {
    world: World,
    exe: PathBuf,
}

#[cfg(unix)]
impl MacLauncher {
    const PROGRAM: &str = "Contents/MacOS/lily-launcher";

    fn new(name: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let world = World::new(name);
        let app = world.temp.0.join("Applications/My Lily.app");
        let exe = app.join(Self::PROGRAM);
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, says("0.0.1")).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(app.join("Contents/old"), "").unwrap();
        Self { world, exe }
    }

    /// Updates it to a release with these files, and returns what came of it.
    fn update(&self, files: &[Entry]) -> Arc<View> {
        let archive = file("lily-launcher-99.0.0-macos-universal.zip", zip(files));
        self.world.fake.releases("lily-launcher", vec![release("v99.0.0", &date(1), vec![archive])]);
        let exe = Some(self.exe.clone());
        let player = self.world.start_with(|c| (c.platform, c.exe) = (Platform::Mac, exe));
        assert!(player.engine.view().launcher.can_install);
        player.send(Command::UpdateLauncher);
        player.wait("the end of it", |v| v.launcher.installed.is_some() || v.launcher.error.is_some())
    }

    /// What the program says, started from where it always was.
    fn version(&self) -> String {
        let output = std::process::Command::new(&self.exe).arg("--version").output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    /// Everything next to the .app, and in its `Contents`.
    fn files(&self) -> (Vec<String>, Vec<String>) {
        let contents = self.exe.ancestors().nth(2).unwrap();
        let names = |dir: &Path| {
            let mut names: Vec<_> =
                fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        (names(contents.ancestors().nth(2).unwrap()), names(contents))
    }
}

#[cfg(unix)]
fn says(version: &str) -> String {
    format!("#!/bin/sh\necho lily-launcher {version}\n")
}

#[cfg(unix)]
#[test]
fn a_launcher_in_an_app_is_replaced_as_a_whole() {
    let mac = MacLauncher::new("mac");
    // An update before this one was cut off.
    let leftover = mac.world.temp.0.join("Applications/.lily-launcher-update/unpacked");
    fs::create_dir_all(&leftover).unwrap();
    fs::write(leftover.join("junk"), "").unwrap();

    let program = format!("Lily Launcher.app/{}", MacLauncher::PROGRAM);
    let view =
        mac.update(&[("Lily Launcher.app/Contents/new", b"", 0o644), (&program, says("99.0.0").as_bytes(), 0o755)]);
    assert_eq!((view.launcher.installed.as_deref(), &view.launcher.error), (Some("v99.0.0"), &None));
    assert_eq!(mac.files(), (vec!["My Lily.app".into()], vec!["MacOS".into(), "new".into()]));
    assert_eq!(mac.version(), "lily-launcher 99.0.0");
    // The folder it was made in was for one user alone; it is not.
    let mode = |dir: PathBuf| dir.metadata().unwrap().permissions();
    let folder = mac.world.temp.0.join("Applications");
    assert_eq!(mode(folder.join("My Lily.app")), mode(folder));
}

#[cfg(unix)]
#[test]
fn a_bad_app_leaves_the_old_one_alone() {
    let mac = MacLauncher::new("bad-mac");
    let program = format!("Lily Launcher.app/{}", MacLauncher::PROGRAM);
    let (wrong, right) = (says("98.0.0"), says("99.0.0"));
    let archives: [(&[Entry], &str); 3] = [
        (&[(&program, wrong.as_bytes(), 0o755)], "does not run on this computer"),
        (&[("lily-launcher", right.as_bytes(), 0o755)], "The archive has no app."),
        (&[("Lily Launcher.app/Contents/MacOS/other", right.as_bytes(), 0o755)], "The archive has no Contents/MacOS/"),
    ];
    for (files, reason) in archives {
        let view = mac.update(files);
        let error = view.launcher.error.as_deref().unwrap_or_default();
        assert!(error.contains(reason) && view.launcher.installed.is_none(), "{reason}: {:?}", view.launcher);
        assert_eq!(mac.files(), (vec!["My Lily.app".into()], vec!["MacOS".into(), "old".into()]));
        assert_eq!(mac.version(), "lily-launcher 0.0.1");
    }
}

/// The program was killed, or the disk failed, between moving the old one away and the new one in.
#[cfg(unix)]
#[test]
fn the_only_launcher_is_never_deleted() {
    let mac = MacLauncher::new("only-mac");
    let folder = mac.world.temp.0.join("Applications");
    let old = folder.join(".lily-launcher-update/old.app");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::rename(folder.join("My Lily.app"), &old).unwrap();
    let program = format!("Lily Launcher.app/{}", MacLauncher::PROGRAM);
    let view = mac.update(&[(&program, says("99.0.0").as_bytes(), 0o755)]);
    assert!(view.launcher.error.as_ref().is_some_and(|e| e.contains("the launcher itself is in")), "{view:?}");
    assert!(old.join(MacLauncher::PROGRAM).is_file());
}

const OK: (u16, &str) = (200, r#"{"service":"lilypad","status":"ok","version":"1.2.3","rooms":[1]}"#);
const DRAINING: (u16, &str) = (503, r#"{"service":"lilypad","status":"draining","version":"1.2.3"}"#);

/// The state of the online service after each of these answers, all but the first asked for by hand.
fn online_after(world: &World, answers: &[(u16, &str)]) -> Vec<Online> {
    let asked = || world.fake.state.lock().unwrap().log.iter().filter(|(path, _)| path == "/status").count();
    let before = asked();
    world.fake.online(answers[0].0, answers[0].1);
    // Long enough for the next answer to be there before the next question.
    let player = world.start_with(|c| c.online_least = Duration::from_millis(500));
    let mut states = Vec::new();
    for (i, (status, body)) in answers.iter().enumerate() {
        if i > 0 {
            world.fake.online(*status, body);
            player.refresh();
        }
        player.wait("the question", |_| asked() > before + i);
        std::thread::sleep(Duration::from_millis(100)); // for the answer to arrive
        states.push(player.engine.view().online.unwrap());
    }
    states
}

fn list_with_service(server: &str) -> String {
    format!("{LIST}online = true\n[online]\nserver = \"{server}\"\n")
}

#[test]
fn shows_whether_online_play_is_available() {
    use Online::{Available, Checking, Unavailable};
    let world = World::new("online");
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", "")])]);
    // Without a service there is nothing to say, not even about games made for it.
    world.fake.put("/raw/PNRxA/lily-launcher/main/games.toml", format!("{LIST}online = true\n"));
    let player = world.start();
    assert!(player.engine.view().games.iter().all(|g| !g.online_play));
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(player.engine.view().online, None);
    assert_eq!(world.fake.count("/status", 404), 0);
    drop(player);

    world.fake.put("/raw/PNRxA/lily-launcher/main/games.toml", list_with_service(&world.fake.online_server()));
    world.fake.put("/elsewhere", OK.1);
    let busy = (429, "");
    for bad in [
        DRAINING,
        (503, r#"{"service":"lilypad","status":"degraded"}"#),
        (200, DRAINING.1),
        (503, OK.1),
        (200, r#"{"service":"other","status":"ok"}"#),
        (200, "<html>ok</html>"),
        (200, &format!("{}{}", OK.1, " ".repeat(5000))),
        (302, "/elsewhere"),
        (404, ""),
    ] {
        assert_eq!(online_after(&world, &[bad]), [Unavailable], "{bad:?}");
    }
    assert_eq!(world.fake.count("/elsewhere", 200), 0);
    assert_eq!(online_after(&world, &[busy, OK]), [Checking, Available]);
}

#[test]
fn one_bad_answer_of_the_online_service_is_forgiven() {
    use Online::{Available, Unavailable};
    let world = World::new("forgiven");
    world.fake.put("/raw/PNRxA/lily-launcher/main/games.toml", list_with_service(&world.fake.online_server()));
    let busy = (429, "");
    let table = [
        (OK, Available),
        (DRAINING, Available),
        (busy, Available), // which does not count
        (busy, Available),
        (DRAINING, Unavailable),
        (busy, Unavailable),
        (OK, Available), // a good one counts at once
        (DRAINING, Available),
        (OK, Available),
        (DRAINING, Available),
    ];
    assert_eq!(online_after(&world, &table.map(|t| t.0)), table.map(|t| t.1));
}

#[test]
fn the_online_service_is_not_pestered_and_blocks_nothing() {
    let world = World::new("pester");
    world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", "")])]);
    world.fake.put("/raw/PNRxA/lily-launcher/main/games.toml", list_with_service(&world.fake.online_server()));
    world.fake.online(DRAINING.0, DRAINING.1);
    let normal = Config::new(PathBuf::new());
    assert!(normal.online_least >= Duration::from_secs(30) && normal.online_every >= normal.online_least);
    let player = world.start_with(|c| c.online_least = normal.online_least);
    player.wait("the bad news", |v| v.online == Some(Online::Unavailable));
    player.refresh();
    player.refresh();
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(world.fake.count("/status", 503), 1);

    player.send(Command::Install("pond".into()));
    // The tag is about the game, not about how the service is.
    assert!(!player.installed("v0.1.0").online_play);
    assert!(player.engine.view().games[1].online_play);
}

#[test]
fn a_silent_service_is_told_from_a_missing_network() {
    let world = World::new("silent");
    // Accepts connections and never says anything.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("{}/{}", silent.local_addr().unwrap(), "a".repeat(52));
    world.fake.put("/raw/PNRxA/lily-launcher/main/games.toml", list_with_service(&server));
    let player = world.start();
    player.wait("the timeout", |v| v.online == Some(Online::Unavailable));
    drop(player);

    world.fake.state.lock().unwrap().dead = true;
    let view = world.start().wait("the lack of a network", |v| v.online.is_some_and(|o| o != Online::Checking));
    assert_eq!(view.online, Some(Online::Offline));
    assert!(view.notice.as_ref().unwrap().contains("out of reach"));
}

#[test]
fn malicious_archives_stay_inside() {
    let temp = Temp::new("archives");
    let link = 0o120_777;
    let evil: &[(&str, &[Entry])] = &[
        ("parent", &[("ok", b"1", 0o644), ("../out", b"x", 0o644)]),
        ("hidden parent", &[("a/b/../../../out", b"x", 0o644)]),
        ("absolute", &[("/tmp/lily-out", b"x", 0o644)]),
        ("backslashes", &[("..\\out", b"x", 0o644)]),
        ("drive", &[("C:\\out", b"x", 0o644)]),
        ("link up", &[("l", b"../out", link)]),
        ("absolute link", &[("l", b"/etc", link)]),
        ("through a link", &[("l", b"..", link), ("l/out", b"x", 0o644)]),
        // Each of the two looks fine by itself.
        ("two links", &[("d/e/up", b"../..", link), ("l", b"d/e/up/../out", link)]),
        ("dangling link", &[("l", b"nowhere", link)]),
    ];
    for (i, (what, entries)) in evil.iter().enumerate() {
        for (name, bytes) in [("x.zip", zip(entries)), ("x.tar.gz", tar_gz(entries))] {
            let base = temp.0.join(format!("{i}-{name}"));
            fs::create_dir_all(&base).unwrap();
            fs::write(base.join(name), bytes).unwrap();
            fs::write(base.join("out"), "untouched").unwrap();
            let result = archive::unpack(&base.join(name), name, &base.join("in"));
            assert!(result.is_err(), "{what} in {name}");
            assert_eq!(fs::read(base.join("out")).unwrap(), b"untouched", "{what} in {name}");
        }
    }
    assert!(!Path::new("/tmp/lily-out").exists());
    for garbage in ["x.zip", "x.tar.gz"] {
        fs::write(temp.0.join(garbage), "not an archive").unwrap();
        assert!(archive::unpack(&temp.0.join(garbage), garbage, &temp.0.join("in")).is_err());
    }
}

/// Needs programs that a test can write.
#[cfg(unix)]
mod playing {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A game that runs until there is a file called "stop" next to it.
    const UNTIL_STOPPED: &str = "#!/bin/sh\npwd > cwd\nwhile [ ! -e stop ]; do sleep 0.05; done\n";

    #[test]
    fn keeps_permissions_and_links() {
        let temp = Temp::new("links");
        let entries: &[Entry] = &[
            ("G.app/Contents/MacOS/G", b"#!", 0o755),
            ("G.app/Contents/Frameworks/L/A/lib", b"lib", 0o644),
            ("G.app/Contents/Frameworks/L/Current", b"A", 0o120_777),
            ("G.app/Contents/Frameworks/lib", b"L/Current/lib", 0o120_777),
        ];
        for (name, bytes) in [("x.zip", zip(entries)), ("x.tar.gz", tar_gz(entries))] {
            fs::write(temp.0.join(name), bytes).unwrap();
            let into = temp.0.join(format!("in-{name}"));
            archive::unpack(&temp.0.join(name), name, &into).unwrap();
            assert_eq!(fs::read(into.join("G.app/Contents/Frameworks/lib")).unwrap(), b"lib");
            assert!(into.join("G.app/Contents/Frameworks/L/Current").is_symlink());
            let mode = |p: &str| into.join(p).metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!((mode("G.app/Contents/MacOS/G"), mode("G.app/Contents/Frameworks/lib")), (0o755, 0o644));
        }
    }

    #[test]
    fn updates_wait_until_the_game_is_closed() {
        let world = World::new("running");
        world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", UNTIL_STOPPED)])]);
        let player = world.start();
        player.send(Command::Install("pond".into()));
        let dir = player.installed("v0.1.0").dir.unwrap();
        player.send(Command::Play("pond".into()));
        player.pond("the game", |g| g.running);
        player.wait("its folder", |_| fs::read_to_string(dir.join("cwd")).is_ok_and(|s| s.ends_with('\n')));
        assert_eq!(Path::new(fs::read_to_string(dir.join("cwd")).unwrap().trim()), dir.canonicalize().unwrap());

        // By itself the update does not even start.
        world.fake.releases("pond", vec![release("v0.2.0", &date(2), vec![pond("0.2.0", UNTIL_STOPPED)])]);
        player.refresh();
        std::thread::sleep(Duration::from_millis(900));
        let game = player.pond("the offer", |g| g.available.is_some());
        assert_eq!((game.installed.as_deref(), game.job), (Some("v0.1.0"), None));
        // On request it is prepared, and then waits.
        player.send(Command::Install("pond".into()));
        player.pond("patience", |g| g.job.is_some_and(|j| j.phase == Phase::Waiting));
        player.send(Command::Uninstall("pond".into()));
        player.pond("a refusal", |g| g.error.as_ref().is_some_and(|e| e.contains("close Pond first")));
        assert!(dir.join("pond.pck").exists());

        fs::write(dir.join("stop"), "").unwrap();
        let game = player.installed("v0.2.0");
        assert!(!game.running && !dir.exists());
    }

    #[test]
    fn games_outlive_the_launcher_and_are_recognised() {
        let world = World::new("outlive");
        // A script would show up as its shell, so this one is a real program.
        let sleep = fs::read("/bin/sleep").unwrap();
        let archive = |version: &str| {
            let name = pond(version, "").name;
            file(&name, zip(&[(&program(""), &sleep, 0o755)]))
        };
        if Platform::current() == Platform::Mac {
            return; // Apple's own programs do not run from elsewhere.
        }
        world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![archive("0.1.0")])]);
        let player = world.start();
        player.send(Command::Install("pond".into()));
        let dir = player.installed("v0.1.0").dir.unwrap();
        drop(player);

        let mut game = std::process::Command::new(dir.join(program(""))).arg("60").spawn().unwrap();
        world.fake.releases("pond", vec![release("v0.2.0", &date(2), vec![archive("0.2.0")])]);
        let player = world.start();
        let view = player.pond("the running game", |g| g.running);
        assert_eq!((view.installed.as_deref(), view.job), (Some("v0.1.0"), None));
        game.kill().unwrap();
        game.wait().unwrap();
        player.installed("v0.2.0");
    }

    #[test]
    fn failed_starts_are_explained() {
        let world = World::new("fail");
        let script = "#!/bin/sh\necho 'libpond.so: cannot open' >&2\nexit 3\n";
        world.fake.releases("pond", vec![release("v0.1.0", &date(1), vec![pond("0.1.0", script)])]);
        let player = world.start();
        player.send(Command::Install("pond".into()));
        let dir = player.installed("v0.1.0").dir.unwrap();
        player.send(Command::Play("pond".into()));
        let error = player.pond("an explanation", |g| g.error.is_some()).error.unwrap();
        assert!(error.contains("exit status: 3") && error.contains("libpond.so: cannot open"), "{error}");

        fs::remove_file(dir.join(program(""))).unwrap();
        player.send(Command::Play("pond".into()));
        let game = player.pond("the loss", |g| g.installed.is_none());
        assert!(game.error.unwrap().contains("install it again"));
        assert!(game.available.is_some());
    }
}
