//! The launcher's mind: one thread that owns all state. The window sends it `Command`s and shows the
//! latest `View`; checks and downloads run on threads of their own and report back.

use std::{
    collections::VecDeque,
    env, fs, io,
    path::{Path, PathBuf},
    process::Child,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    REPO, VERSION, archive,
    catalog::{self, Catalog, Game},
    github::{Bases, Cached, DownloadError, FetchError, GitHub, now},
    launch,
    online::{Answer, Service},
    releases::{self, Candidate, Platform, Release, Selection, display, order, same},
    store::{Installed, Settings, Staged, Store, remove},
};

/// The launcher's own entry, in the queue and in the cache. No game can be called this.
const LAUNCHER: &str = "_launcher";
/// Where a new .app is made ready: next to the old one, as things can only be moved within one disk.
const BESIDE_APP: &str = ".lily-launcher-update";
const TICK: Duration = Duration::from_millis(400);
/// A game that fails within this time failed to start.
const START_TIME: Duration = Duration::from_secs(10);

pub struct Config {
    pub data: PathBuf,
    pub bases: Bases,
    pub platform: Platform,
    /// The launcher's own program, or `None` where it cannot replace itself. In an .app, that is replaced as a whole.
    pub exe: Option<PathBuf>,
    /// Seconds between checks, and between them while a release is being built.
    pub check_every: u64,
    pub check_every_building: u64,
    /// Between questions to the online service, and the least there has to be, whoever asks.
    pub online_every: Duration,
    pub online_least: Duration,
    pub online_timeout: Duration,
    /// How old an answer may be, in seconds, for a check that nobody asked for.
    pub max_age: u64,
}

impl Config {
    pub fn new(data: PathBuf) -> Self {
        Self {
            data,
            bases: Bases::default(),
            platform: Platform::current(),
            exe: replaceable_exe(),
            check_every: 30 * 60,
            check_every_building: 10 * 60,
            online_every: Duration::from_secs(120),
            online_least: Duration::from_secs(30),
            online_timeout: Duration::from_secs(5),
            max_age: 9 * 60,
        }
    }
}

/// `None` if this user cannot replace it. A Mac runs a new download from a folder that cannot be written to, until
/// someone has moved it.
fn replaceable_exe() -> Option<PathBuf> {
    let mut exe = env::current_exe().ok()?;
    if cfg!(target_os = "macos") {
        exe = exe.canonicalize().ok()?; // it may have been started through a link
        bundle(&exe)?;
    }
    replaceable(&exe).then_some(exe)
}

fn replaceable(exe: &Path) -> bool {
    let probe = probe(exe);
    // To move a folder one has to be allowed to write to it, too.
    bundle(exe).is_none_or(writable)
        && fs::File::options().write(true).create_new(true).open(&probe).is_ok()
        && fs::remove_file(probe).is_ok()
}

/// A file to try whether there can be a new one next to it. Never inside an .app, which is sealed.
fn probe(exe: &Path) -> PathBuf {
    bundle(exe).unwrap_or(exe).with_file_name(format!(".write-probe-{}", std::process::id()))
}

#[cfg(unix)]
fn writable(dir: &Path) -> bool {
    rustix::fs::access(dir, rustix::fs::Access::WRITE_OK).is_ok()
}

/// There are no .apps.
#[cfg(not(unix))]
fn writable(_: &Path) -> bool {
    true
}

/// The .app around a Mac's program, whatever the player calls it.
fn bundle(exe: &Path) -> Option<&Path> {
    let folder = exe.parent().filter(|f| f.ends_with("Contents/MacOS"))?;
    folder.ancestors().nth(2).filter(|app| app.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Refresh,
    /// Installs a game, or updates it.
    Install(String),
    Cancel(String),
    Play(String),
    Uninstall(String),
    DismissError(String),
    SetAutoUpdate(bool),
    UpdateLauncher,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub games: Vec<GameView>,
    pub settings: Settings,
    pub checking: bool,
    /// How many checks there have been since the start.
    pub checks: u32,
    /// When all answers were last up to date.
    pub checked_at: Option<u64>,
    /// Why they are not.
    pub notice: Option<String>,
    pub launcher: LauncherView,
    /// `None` as long as there is no such service.
    pub online: Option<Online>,
}

/// Whether online play works, as far as anyone can tell from here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Online {
    Checking,
    Available,
    Unavailable,
    /// It is not the service: there is no network.
    Offline,
}

#[derive(Clone, Debug, Default)]
pub struct LauncherView {
    pub update: Option<String>,
    /// The tag of that version. A newer release may be waiting for its download, so "the latest" can be another one.
    pub tag: Option<String>,
    /// Without this, as where the player may not write, there is only the download page.
    pub can_install: bool,
    pub job: Option<JobView>,
    /// The new version is in place and needs a restart.
    pub installed: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct GameView {
    pub game: Game,
    pub installed: Option<String>,
    pub dir: Option<PathBuf>,
    /// The version that can be installed, or updated to.
    pub available: Option<String>,
    /// It is the installed version, but with other files than before.
    pub replaced: bool,
    pub size: u64,
    /// About a newer release without a download.
    pub hint: Option<String>,
    /// Whether anything is known about the game's releases.
    pub known: bool,
    pub job: Option<JobView>,
    pub running: bool,
    /// A few words, and the details from the second line on.
    pub error: Option<String>,
    pub notes: Vec<Note>,
    /// Whether it can be hosted and joined by code, were the service up. Without one it cannot.
    pub online_play: bool,
    pub cover: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Queued,
    Downloading,
    Installing,
    /// Everything is ready, but the game is being played.
    Waiting,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JobView {
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
    /// Bytes per second.
    pub speed: f64,
}

impl JobView {
    const fn new(phase: Phase) -> Self {
        Self { phase, done: 0, total: 0, speed: 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub version: String,
    pub date: String,
    pub text: String,
}

enum Message {
    Command(Command),
    Quit,
    Catalog(String),
    Releases(String, String),
    Refused(String, String),
    Cover,
    Checked(Result<(), FetchError>),
    /// With no answer, there was one that says nothing.
    Online(Service, Option<Online>),
    Progress(u64, JobView),
    Done(u64, Result<Outcome, DownloadError>),
}

enum Outcome {
    Game(Box<Staged>),
    Launcher(String),
}

/// The handle the window holds.
pub struct Engine {
    sender: Sender<Message>,
    view: Arc<Mutex<Arc<View>>>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// `wake` is called whenever there is a new view.
    pub fn start(config: Config, wake: impl Fn() + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::channel();
        let view = Arc::new(Mutex::new(Arc::default()));
        let mut mind = Mind::new(config, sender.clone(), view.clone(), Box::new(wake));
        mind.publish();
        let thread = Some(thread::spawn(move || mind.run(&receiver)));
        Self { sender, view, thread }
    }

    pub fn view(&self) -> Arc<View> {
        self.view.lock().unwrap().clone()
    }

    pub fn send(&self, command: Command) {
        let _ = self.sender.send(Message::Command(command));
    }
}

impl Drop for Engine {
    /// Lets it finish what must not be cut off, such as moving a new version into place.
    fn drop(&mut self) {
        let _ = self.sender.send(Message::Quit);
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

#[derive(Default)]
struct Entry {
    game: Game,
    installed: Option<Installed>,
    releases: Option<Vec<Release>>,
    selection: Selection,
    /// Started from here.
    child: Option<(Child, Instant)>,
    /// Started by someone else.
    foreign: bool,
    /// Ready to take its place once the game is closed.
    staged: Option<Box<Staged>>,
    error: Option<String>,
    /// What not to install without being asked again.
    skip: Option<Skip>,
}

struct Skip {
    candidate: Candidate,
    /// It went wrong, so the next check gives it another chance. Otherwise the player stopped it.
    failed: bool,
}

impl Entry {
    fn running(&self) -> bool {
        self.child.is_some() || self.foreign
    }

    /// What can be installed, if it is not what is installed already.
    fn update(&self) -> Option<&Candidate> {
        let candidate = self.selection.candidate.as_ref()?;
        let Some(installed) = &self.installed else { return Some(candidate) };
        let news = if same(&candidate.tag, &installed.tag) {
            // Only other files make a difference, whatever the date. What gets installed has this very
            // checksum, so each of them comes up once.
            candidate.sha256.as_ref().is_some_and(|s| *s != installed.sha256)
        } else {
            order(&candidate.tag, &candidate.published_at) > order(&installed.tag, &installed.published_at)
        };
        news.then_some(candidate)
    }
}

struct Active {
    id: String,
    candidate: Candidate,
    number: u64,
    cancel: Arc<AtomicBool>,
    view: JobView,
}

struct Mind {
    config: Config,
    store: Store,
    github: Arc<GitHub>,
    sender: Sender<Message>,
    view: Arc<Mutex<Arc<View>>>,
    wake: Box<dyn Fn() + Send>,

    entries: Vec<Entry>,
    settings: Settings,
    launcher: LauncherView,
    launcher_candidate: Option<Candidate>,
    queue: VecDeque<String>,
    active: Option<Active>,
    jobs: u64,
    checking: bool,
    checks: u32,
    /// By the player, that is, for the check that is under way.
    asked: bool,
    checked_at: Option<u64>,
    next_check: u64,
    limited_until: u64,
    notice: Option<String>,

    service: Option<Service>,
    online: Online,
    /// Bad answers in a row.
    online_failures: u32,
    online_checking: bool,
    next_online: Instant,
    last_online: Option<Instant>,
}

impl Mind {
    fn new(config: Config, sender: Sender<Message>, view: Arc<Mutex<Arc<View>>>, wake: Box<dyn Fn() + Send>) -> Self {
        let store = Store { root: config.data.clone() };
        let github = Arc::new(GitHub::new(config.bases.clone(), store.cache()));
        let mut mind = Self {
            settings: store.settings(),
            launcher: LauncherView { can_install: config.exe.is_some(), ..LauncherView::default() },
            launcher_candidate: None,
            entries: Vec::new(),
            queue: VecDeque::new(),
            active: None,
            jobs: 0,
            checking: false,
            checks: 0,
            asked: false,
            checked_at: None,
            next_check: 0,
            limited_until: 0,
            notice: None,
            service: None,
            online: Online::Checking,
            online_failures: 0,
            online_checking: false,
            next_online: Instant::now(),
            last_online: None,
            config,
            store,
            github,
            sender,
            view,
            wake,
        };
        let list = mind.github.cached("games", &mind.github.catalog_url());
        mind.set_catalog(list.and_then(|c| catalog::parse(&c.body)).unwrap_or_else(|| {
            let mut built_in = catalog::embedded();
            // With a made-up GitHub, as in the tests, the real service is left in peace.
            built_in.online.take_if(|_| mind.config.bases.raw != Bases::default().raw);
            built_in
        }));
        if let Some(cached) = mind.cached(LAUNCHER, REPO) {
            mind.set_releases(LAUNCHER, &cached.body);
            mind.checked_at = Some(cached.checked_at);
        }
        mind
    }

    fn cached(&self, key: &str, repo: &str) -> Option<Cached> {
        self.github.cached(key, &self.github.releases_url(repo))
    }

    fn run(&mut self, receiver: &Receiver<Message>) {
        loop {
            let message = match receiver.recv_timeout(TICK) {
                Ok(Message::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
            };
            let changed = message.is_some();
            if let Some(message) = message {
                self.handle(message);
            }
            if self.tick() || changed {
                self.publish();
            }
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Command(command) => self.obey(command),
            Message::Catalog(text) => {
                if let Some(catalog) = catalog::parse(&text) {
                    self.set_catalog(catalog);
                }
            }
            Message::Releases(id, body) => self.set_releases(&id, &body),
            Message::Refused(id, error) => {
                if let Some(entry) = self.entry(&id).filter(|e| e.releases.is_none()) {
                    entry.error = Some(error);
                }
            }
            Message::Cover | Message::Quit => {}
            Message::Checked(result) => self.checked(result),
            Message::Online(service, answer) => self.online_answer(&service, answer),
            Message::Progress(number, view) => {
                if let Some(active) = self.active.as_mut().filter(|a| a.number == number) {
                    active.view = view;
                }
            }
            Message::Done(number, result) => self.done(number, result),
        }
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Refresh => {
                self.asked = true;
                self.next_online = self.last_online.map_or_else(Instant::now, |last| last + self.config.online_least);
                self.check(0);
            }
            Command::Install(id) => {
                if let Some(entry) = self.entry(&id) {
                    entry.error = None;
                    entry.skip = None;
                    self.enqueue(&id);
                }
            }
            Command::Cancel(id) => self.cancel(&id),
            Command::Play(id) => self.play(&id),
            Command::Uninstall(id) => self.uninstall(&id),
            Command::DismissError(id) => {
                if id == LAUNCHER {
                    self.launcher.error = None;
                } else if let Some(entry) = self.entry(&id) {
                    entry.error = None;
                }
            }
            Command::SetAutoUpdate(on) => {
                self.settings.auto_update = on;
                if let Err(e) = self.store.save_settings(self.settings) {
                    self.notice = Some(format!("Could not save the settings: {e}"));
                }
            }
            Command::UpdateLauncher => {
                self.launcher.error = None;
                self.enqueue(LAUNCHER);
            }
        }
    }

    /// What happens without being asked. Returns whether anything did.
    fn tick(&mut self) -> bool {
        let mut changed = false;
        let games = self.store.games();
        let look = now().is_multiple_of(5);
        for entry in &mut self.entries {
            if let Some((child, since)) = &mut entry.child
                && let Ok(Some(status)) = child.try_wait()
            {
                if !status.success() && since.elapsed() < START_TIME {
                    let log = launch::tail(&games.join(&entry.game.id).join("last-run.log"));
                    entry.error = Some(format!(
                        "It closed right away\n{} closed right after it started ({status}).\n{log}",
                        entry.game.title
                    ));
                }
                entry.child = None;
                changed = true;
            }
            // Looking at all processes is not free, but this is rare.
            if entry.foreign && look {
                let dir = entry.installed.as_ref().map(|i| games.join(&entry.game.id).join(&i.dir));
                entry.foreign = dir.is_some_and(|d| launch::running_from(&d));
                changed |= !entry.foreign;
            }
        }
        changed |= self.finish_waiting();
        if self.settings.auto_update && !self.checking {
            changed |= self.update_games();
        }
        changed |= self.next_job();
        self.ask_online();
        if !self.checking && now() >= self.next_check.max(self.limited_until) {
            self.check(self.config.max_age);
            changed = true;
        }
        changed
    }

    fn publish(&self) {
        let games = self.entries.iter().map(|entry| self.show(entry)).collect();
        let view = View {
            games,
            settings: self.settings,
            checking: self.checking,
            checks: self.checks,
            checked_at: self.checked_at,
            notice: self.notice.clone(),
            online: self.service.as_ref().map(|_| self.online),
            launcher: LauncherView { job: self.job(LAUNCHER), ..self.launcher.clone() },
        };
        *self.view.lock().unwrap() = Arc::new(view);
        (self.wake)();
    }

    fn show(&self, entry: &Entry) -> GameView {
        let id = &entry.game.id;
        let update = entry.update();
        let platform = self.config.platform.name();
        let installed = entry.installed.as_ref().map_or("", |i| &i.tag);
        let pending = entry.selection.pending.as_ref();
        let pending = pending.filter(|(tag, _)| !same(tag, installed) && order(tag, "") >= order(installed, ""));
        let hint = pending.map(|(tag, building)| match building {
            true => format!("{} is being built", display(tag)),
            false => format!("{} has no {platform} download", display(tag)),
        });
        let note = |r: &Release| Note {
            version: display(&r.tag_name),
            date: r.published_at.as_deref().unwrap_or_default().chars().take(10).collect(),
            text: plain_text(r.body.as_deref().unwrap_or_default()),
        };
        GameView {
            game: entry.game.clone(),
            installed: entry.installed.as_ref().map(|i| display(&i.tag)),
            dir: entry.installed.as_ref().map(|i| self.store.dir(id, i)),
            available: update.map(|c| display(&c.tag)),
            replaced: update.is_some_and(|c| same(&c.tag, installed)),
            size: update.map_or(0, |c| c.size),
            hint,
            known: entry.releases.is_some(),
            job: self.job(id),
            running: entry.running(),
            error: entry.error.clone(),
            online_play: entry.game.online && self.service.is_some(),
            notes: entry.releases.iter().flatten().take(10).map(note).collect(),
            cover: Some(self.github.cover_path(id)).filter(|p| p.is_file()),
        }
    }

    fn job(&self, id: &str) -> Option<JobView> {
        if let Some(active) = self.active.as_ref().filter(|a| a.id == id) {
            Some(active.view)
        } else if self.queue.iter().any(|q| q == id) {
            Some(JobView::new(Phase::Queued))
        } else {
            let waiting = self.entries.iter().any(|e| e.game.id == id && e.staged.is_some());
            waiting.then_some(JobView::new(Phase::Waiting))
        }
    }

    fn entry(&mut self, id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.game.id == id)
    }

    // ---- What there is ----

    fn set_catalog(&mut self, catalog: Catalog) {
        if self.service != catalog.online {
            self.service = catalog.online;
            self.online = Online::Checking;
            self.online_failures = 0;
            self.next_online = Instant::now();
        }
        self.set_games(catalog.games);
    }

    fn set_games(&mut self, mut games: Vec<Game>) {
        // What is installed stays, even if it is gone from the list.
        for id in self.store.ids() {
            if !games.iter().any(|g| g.id == id) {
                let known = self.entries.iter().find(|e| e.game.id == id).map(|e| e.game.clone());
                let recorded = || self.store.load(&id).map(|i| Game::new(&id, &i.repo, &i.title));
                games.extend(known.or_else(recorded));
            }
        }
        let mut old = std::mem::take(&mut self.entries);
        for game in games {
            if let Some(at) = old.iter().position(|e| e.game.id == game.id) {
                let entry = old.swap_remove(at);
                self.entries.push(Entry { game, ..entry });
                continue;
            }
            let installed = self.store.load(&game.id);
            let foreign = installed.as_ref().is_some_and(|i| launch::running_from(&self.store.dir(&game.id, i)));
            if !foreign {
                self.store.tidy(&game.id, installed.as_ref());
            }
            let cached = self.cached(&game.id, &game.repo);
            let id = game.id.clone();
            self.entries.push(Entry { game, installed, foreign, ..Entry::default() });
            if let Some(cached) = cached {
                self.set_releases(&id, &cached.body);
            }
        }
    }

    fn set_releases(&mut self, id: &str, body: &str) {
        let platform = self.config.platform;
        let list = if body.is_empty() { Ok(Vec::new()) } else { serde_json::from_str(body) };
        let list = list.map(releases::published);
        if id == LAUNCHER {
            let found = releases::select(&list.unwrap_or_default(), platform, REPO, now()).candidate;
            self.launcher_candidate = found.filter(|c| order(&c.tag, "") > order(VERSION, ""));
            self.launcher.update = self.launcher_candidate.as_ref().map(|c| display(&c.tag));
            self.launcher.tag = self.launcher_candidate.as_ref().map(|c| c.tag.clone());
            return;
        }
        let Some(entry) = self.entry(id) else { return };
        match list {
            Ok(list) => {
                entry.selection = releases::select(&list, platform, &entry.game.repo, now());
                entry.releases = Some(list);
            }
            Err(e) => entry.error = Some(format!("Could not check for news\nCould not read GitHub's answer: {e}")),
        }
    }

    // ---- Checks ----

    fn check(&mut self, max_age: u64) {
        if self.checking {
            return;
        }
        if now() < self.limited_until {
            self.notice = Some(limit_notice(self.limited_until));
            return;
        }
        self.checking = true;
        let (github, sender) = (self.github.clone(), self.sender.clone());
        let mut games: Vec<Game> = self.entries.iter().map(|e| e.game.clone()).collect();
        thread::spawn(move || {
            let mut check = || -> Result<(), FetchError> {
                match github.fetch("games", &github.catalog_url(), max_age) {
                    Ok(cached) => {
                        for game in catalog::parse(&cached.body).map(|c| c.games).unwrap_or_default() {
                            match games.iter_mut().find(|g| g.id == game.id) {
                                Some(known) => *known = game,
                                None => games.push(game),
                            }
                        }
                        let _ = sender.send(Message::Catalog(cached.body));
                    }
                    Err(e @ FetchError::Offline(_)) => return Err(e),
                    Err(_) => {} // the list from before will do
                }
                for game in &games {
                    match github.fetch(&game.id, &github.releases_url(&game.repo), max_age) {
                        Ok(cached) => drop(sender.send(Message::Releases(game.id.clone(), cached.body))),
                        Err(FetchError::Status(status)) => {
                            let error = format!(
                                "Could not check for news\nGitHub answered {status} when asked for the releases."
                            );
                            let _ = sender.send(Message::Refused(game.id.clone(), error));
                        }
                        Err(e) => return Err(e),
                    }
                }
                match github.fetch(LAUNCHER, &github.releases_url(REPO), max_age) {
                    Ok(cached) => drop(sender.send(Message::Releases(LAUNCHER.into(), cached.body))),
                    Err(FetchError::Status(_)) => {}
                    Err(e) => return Err(e),
                }
                Ok(())
            };
            let _ = sender.send(Message::Checked(check()));
            let new =
                |g: &&Game| !catalog::COVERS.iter().any(|(id, _)| *id == g.id) && !github.cover_path(&g.id).exists();
            for game in games.iter().filter(new) {
                if github.fetch_cover(game).is_some() {
                    let _ = sender.send(Message::Cover);
                }
            }
        });
    }

    fn checked(&mut self, result: Result<(), FetchError>) {
        self.checking = false;
        self.checks += 1;
        let asked = std::mem::take(&mut self.asked);
        for entry in &mut self.entries {
            entry.skip.take_if(|skip| skip.failed || asked);
        }
        let now = now();
        let building = self.entries.iter().any(|e| e.selection.pending.as_ref().is_some_and(|(_, building)| *building));
        self.next_check = now + if building { self.config.check_every_building } else { self.config.check_every };
        self.notice = match result {
            Ok(()) => {
                self.checked_at = Some(now);
                None
            }
            Err(FetchError::Limited(until)) => {
                self.limited_until = until;
                Some(limit_notice(until))
            }
            Err(_) => {
                self.next_check = now + 60; // back as soon as the network is
                Some("GitHub is out of reach, so this may be out of date. Installed games work as always.".into())
            }
        };
    }

    fn ask_online(&mut self) {
        let Some(service) =
            self.service.clone().filter(|_| !self.online_checking && Instant::now() >= self.next_online)
        else {
            return;
        };
        self.online_checking = true;
        self.last_online = Some(Instant::now());
        let (github, sender, timeout) = (self.github.clone(), self.sender.clone(), self.config.online_timeout);
        thread::spawn(move || {
            let answer = match service.ask(timeout) {
                Answer::Available => Some(Online::Available),
                Answer::TooOften => None,
                Answer::Unavailable if github.reachable(timeout) => Some(Online::Unavailable),
                Answer::Unavailable => Some(Online::Offline),
            };
            let _ = sender.send(Message::Online(service, answer));
        });
    }

    fn online_answer(&mut self, service: &Service, answer: Option<Online>) {
        self.online_checking = false;
        if self.service.as_ref() != Some(service) {
            return; // it has moved meanwhile
        }
        self.next_online = Instant::now() + self.config.online_every;
        let Some(answer) = answer else { return };
        self.online_failures = if answer == Online::Available { 0 } else { self.online_failures + 1 };
        // One lost answer happens; it takes two to say that it is gone.
        if self.online == Online::Available && self.online_failures == 1 {
            self.next_online = Instant::now() + self.config.online_least;
        } else {
            self.online = answer;
        }
    }

    // ---- Installing ----

    fn enqueue(&mut self, id: &str) -> bool {
        let busy = self.job(id).is_some();
        let wanted = if id == LAUNCHER {
            self.launcher_candidate.is_some() && self.launcher.can_install && self.launcher.installed.is_none()
        } else {
            self.entry(id).is_some_and(|e| e.update().is_some())
        };
        if wanted && !busy {
            self.queue.push_back(id.into());
        }
        wanted && !busy
    }

    fn update_games(&mut self) -> bool {
        let due = |e: &&Entry| {
            let new = e.update().is_some_and(|c| e.skip.as_ref().is_none_or(|s| s.candidate != *c));
            e.installed.is_some() && !e.running() && new
        };
        let ids: Vec<String> = self.entries.iter().filter(due).map(|e| e.game.id.clone()).collect();
        ids.into_iter().filter(|id| self.enqueue(id)).count() > 0
    }

    fn next_job(&mut self) -> bool {
        if self.active.is_some() {
            return false;
        }
        let Some(id) = self.queue.pop_front() else { return false };
        self.jobs += 1;
        let number = self.jobs;
        let cancel = Arc::new(AtomicBool::new(false));
        let new = format!(".new-{number}");
        let app = self.config.exe.as_deref().and_then(bundle);
        let job = if id == LAUNCHER {
            let temp = app.map_or_else(|| self.store.cache().join(new), |app| app.with_file_name(BESIDE_APP));
            self.launcher_candidate.clone().map(|candidate| (candidate, temp, None))
        } else {
            let entry = self.entries.iter().find(|e| e.game.id == id);
            entry.and_then(|e| Some((e.update()?.clone(), self.store.game(&id).join(new), Some(e.game.clone()))))
        };
        let Some((candidate, temp, game)) = job else { return true };
        let (github, sender, platform) = (self.github.clone(), self.sender.clone(), self.config.platform);
        let (cancelled, exe) = (cancel.clone(), self.config.exe.clone());
        self.active =
            Some(Active { id, candidate: candidate.clone(), number, cancel, view: JobView::new(Phase::Downloading) });
        thread::spawn(move || {
            let job = Job {
                github: &github,
                sender: &sender,
                number,
                cancelled: &cancelled,
                candidate: &candidate,
                temp: &temp,
                exe: exe.as_deref(),
            };
            let result = job.run(game.as_ref(), platform);
            if !matches!(result, Ok(Outcome::Game(_))) {
                let _ = job.clear();
            }
            let _ = sender.send(Message::Done(number, result));
        });
        true
    }

    fn done(&mut self, number: u64, result: Result<Outcome, DownloadError>) {
        let Some(active) = self.active.take_if(|a| a.number == number) else {
            // Cancelled at the last moment.
            if let Ok(Outcome::Game(staged)) = result {
                let _ = remove(&staged.temp);
            }
            return;
        };
        match result {
            Ok(Outcome::Launcher(tag)) => self.launcher.installed = Some(display(&tag)),
            Ok(Outcome::Game(staged)) => {
                if let Some(entry) = self.entry(&active.id) {
                    entry.staged = Some(staged);
                    self.finish_waiting();
                }
            }
            Err(DownloadError::Cancelled) => {}
            Err(DownloadError::Failed(error)) if active.id == LAUNCHER => self.launcher.error = Some(error),
            Err(DownloadError::Failed(error)) => {
                if let Some(entry) = self.entry(&active.id) {
                    entry.skip = Some(Skip { candidate: active.candidate, failed: true });
                    entry.error = Some(error);
                }
            }
        }
    }

    /// Puts updates in place whose games are not being played.
    fn finish_waiting(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            if entry.running() {
                continue;
            }
            let Some(staged) = entry.staged.take() else { continue };
            let id = &entry.game.id;
            let old = entry.installed.as_ref().map(|i| self.store.dir(id, i));
            if old.is_some_and(|dir| launch::running_from(&dir)) {
                entry.foreign = true;
                entry.staged = Some(staged);
                continue;
            }
            let temp = staged.temp.clone();
            match self.store.commit(id, *staged) {
                Ok(installed) => {
                    entry.installed = Some(installed);
                    entry.error = None; // of an attempt before
                }
                Err(e) => {
                    entry.skip = entry.update().cloned().map(|candidate| Skip { candidate, failed: true });
                    entry.error = Some(format!("Could not install it\nCould not install {}: {e}", entry.game.title));
                    let _ = remove(&temp);
                }
            }
            self.store.tidy(id, entry.installed.as_ref());
            changed = true;
        }
        changed
    }

    fn cancel(&mut self, id: &str) {
        self.queue.retain(|q| q != id);
        // Its thread may take a moment to notice; nobody has to wait for that.
        if let Some(active) = self.active.take_if(|a| a.id == id) {
            active.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(entry) = self.entry(id) {
            entry.skip = entry.update().cloned().map(|candidate| Skip { candidate, failed: false });
            if let Some(staged) = entry.staged.take() {
                let _ = remove(&staged.temp);
            }
        }
    }

    // ---- Playing ----

    fn play(&mut self, id: &str) {
        let store = self.store.clone();
        let Some(entry) = self.entry(id).filter(|e| !e.running()) else { return };
        let Some(installed) = &entry.installed else { return };
        entry.error = None;
        let dir = store.dir(id, installed);
        if launch::running_from(&dir) {
            entry.foreign = true;
            return;
        }
        match launch::start(&dir, &installed.program, &store.game(id).join("last-run.log")) {
            Ok(child) => entry.child = Some((child, Instant::now())),
            Err(e) if !dir.join(&installed.program).exists() => {
                entry.installed = store.load(id);
                entry.error = Some(format!(
                    "The files are gone\nThe files of {} are gone; please install it again. ({e})",
                    entry.game.title
                ));
            }
            Err(e) => entry.error = Some(format!("Could not start\nCould not start {}: {e}", entry.game.title)),
        }
    }

    fn uninstall(&mut self, id: &str) {
        let store = self.store.clone();
        let Some(entry) = self.entry(id) else { return };
        let Some(installed) = &entry.installed else { return };
        if entry.running() || launch::running_from(&store.dir(id, installed)) {
            entry.error = Some(format!("The game is still running\nPlease close {} first.", entry.game.title));
            return;
        }
        entry.error = store
            .uninstall(id)
            .err()
            .map(|e| format!("Could not delete it all\nCould not delete everything of {}: {e}", entry.game.title));
        entry.installed = store.load(id);
        self.cancel(id);
    }
}

fn limit_notice(until: u64) -> String {
    let minutes = until.saturating_sub(now()).div_ceil(60).max(1);
    format!("GitHub allows no more checks for now. Next check in {minutes} min; installed games work as always.")
}

/// One download, on its own thread.
struct Job<'a> {
    github: &'a GitHub,
    sender: &'a Sender<Message>,
    number: u64,
    cancelled: &'a AtomicBool,
    candidate: &'a Candidate,
    temp: &'a Path,
    /// The launcher's own program.
    exe: Option<&'a Path>,
}

impl Job<'_> {
    fn run(&self, game: Option<&Game>, platform: Platform) -> Result<Outcome, DownloadError> {
        let unusable = |e: String| DownloadError::Failed(format!("The download is unusable\n{e}"));
        let disk = |e: io::Error| {
            DownloadError::Failed(format!("Could not save it\nCould not write to {}: {e}", self.temp.display()))
        };
        self.clear().map_err(disk)?;
        make_private(self.temp).map_err(disk)?;
        let archive = self.temp.join("download");
        let sha256 = self.download(&archive)?;
        self.stage(Phase::Installing)?;

        let unpacked = self.temp.join("unpacked");
        archive::unpack(&archive, &self.candidate.name, &unpacked).map_err(unusable)?;
        fs::remove_file(&archive).map_err(disk)?;
        let root = launch::content_root(&unpacked);
        let Some(game) = game else {
            self.replace_launcher(&root).map_err(unusable)?;
            return Ok(Outcome::Launcher(self.candidate.tag.clone()));
        };
        let program = launch::find_program(&root, platform, game.program(platform)).map_err(unusable)?;
        launch::make_runnable(&root, &program).map_err(disk)?;
        self.stage(Phase::Installing)?;
        let record = Installed {
            tag: self.candidate.tag.clone(),
            published_at: self.candidate.published_at.clone(),
            sha256,
            dir: String::new(),
            program,
            title: game.title.clone(),
            repo: game.repo.clone(),
        };
        Ok(Outcome::Game(Box::new(Staged { temp: self.temp.to_owned(), root, record })))
    }

    /// Where the old .app goes while the new one takes its place, if they cannot change places at once.
    fn old_app(&self) -> PathBuf {
        self.temp.join("old.app")
    }

    /// Deletes the job's folder, but never the only launcher there is.
    fn clear(&self) -> io::Result<()> {
        let old = self.old_app();
        if self.exe.and_then(bundle).is_some_and(|app| !app.exists()) && old.exists() {
            return Err(io::Error::other(format!("the launcher itself is in {}", old.display())));
        }
        remove(self.temp)
    }

    /// Puts the launcher from `root` in the place of the running one.
    fn replace_launcher(&self, root: &Path) -> Result<(), String> {
        let tag = &self.candidate.tag;
        let failed = |e: io::Error| format!("Could not replace the launcher: {e}");
        let Some((exe, app)) = self.exe.and_then(|exe| Some((exe, bundle(exe)?))) else {
            let name = format!("{REPO}{}", env::consts::EXE_SUFFIX);
            try_launcher(root, &name, tag)?;
            return self_replace::self_replace(root.join(name)).map_err(failed);
        };
        let new = launch::find_app(root).ok_or("The archive has no app.")?;
        // At the same place inside, as the restart looks for it there.
        let program = exe.strip_prefix(app).expect("inside the app").to_string_lossy();
        try_launcher(&new, &program, tag)?;
        swap(app, &new, &self.old_app()).map_err(failed)
    }

    /// Announces the next step, unless the player has had enough.
    fn stage(&self, phase: Phase) -> Result<(), DownloadError> {
        let _ = self.sender.send(Message::Progress(self.number, JobView::new(phase)));
        if self.cancelled.load(Ordering::Relaxed) { Err(DownloadError::Cancelled) } else { Ok(()) }
    }

    /// Downloads the archive and compares its checksum with the published one.
    fn download(&self, to: &Path) -> Result<String, DownloadError> {
        let c = self.candidate;
        let wanted = match (&c.sha256, &c.sums_url) {
            (Some(sum), _) => Some(sum.clone()),
            (None, Some(url)) => releases::from_sums(&self.github.text(url)?, &c.name),
            _ => None,
        };
        let wanted = wanted.ok_or_else(|| {
            DownloadError::Failed(format!(
                "No checksum yet\nThere is no checksum for {} yet, so it cannot be verified.",
                c.name
            ))
        })?;

        let mut view = JobView { total: c.size, ..JobView::new(Phase::Downloading) };
        let mut last = Instant::now();
        let sum = self.github.download(&c.url, c.size, to, |done| {
            let passed = last.elapsed().as_secs_f64();
            if passed > 0.15 {
                let speed = (done - view.done) as f64 / passed;
                view.speed = if view.speed == 0.0 { speed } else { view.speed * 0.85 + speed * 0.15 };
                view.done = done;
                last = Instant::now();
                let _ = self.sender.send(Message::Progress(self.number, view));
            }
            !self.cancelled.load(Ordering::Relaxed)
        })?;
        if sum == wanted {
            Ok(sum)
        } else {
            Err(DownloadError::Failed(
                "Download was damaged\nThe download does not match its checksum, so it was thrown away. Please try again later.".into(),
            ))
        }
    }
}

/// Makes a folder for this user alone, and never takes one, or a link, that somebody else put there.
fn make_private(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir.parent().expect("a folder"))?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(false); // that would take what is there
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Puts `new` in the place of `app`, which ends up in the place of `new`, or in `old`.
fn swap(app: &Path, new: &Path, old: &Path) -> io::Result<()> {
    match exchange(app, new) {
        Err(e) if e.kind() == io::ErrorKind::Unsupported => swap_in_steps(app, new, old),
        result => result,
    }
}

/// In one step, so that there is an app at any time. `Unsupported` if the disk cannot do that.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exchange(app: &Path, new: &Path) -> io::Result<()> {
    use rustix::{
        fs::{CWD, RenameFlags, renameat_with},
        io::Errno,
    };
    let unsupported = [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::INVAL, Errno::NOSYS];
    renameat_with(CWD, new, CWD, app, RenameFlags::EXCHANGE)
        .map_err(|e| if unsupported.contains(&e) { io::ErrorKind::Unsupported.into() } else { e.into() })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn exchange(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// If this fails, everything is as before.
fn swap_in_steps(app: &Path, new: &Path, old: &Path) -> io::Result<()> {
    fs::rename(app, old)?;
    fs::rename(new, app).map_err(|e| match fs::rename(old, app) {
        Ok(()) => e,
        Err(_) => io::Error::other(format!("{e}. The old one is now in {}", old.display())),
    })
}

/// Makes a new launcher show that it runs here, and that it is the right one.
fn try_launcher(root: &Path, program: &str, tag: &str) -> Result<(), String> {
    launch::make_runnable(root, program).map_err(|_| format!("The archive has no {program}."))?;
    let output = std::process::Command::new(root.join(program)).arg("--version").output();
    let output = output.map_err(|e| format!("The new version does not run on this computer: {e}"))?;
    let version = String::from_utf8_lossy(&output.stdout);
    if version.trim() != format!("{REPO} {}", tag.trim_start_matches(['v', 'V'])) {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(format!("The new version does not run on this computer. {}", error.trim()));
    }
    Ok(())
}

/// Release notes without the most common Markdown.
fn plain_text(markdown: &str) -> String {
    let mut text = String::new();
    for line in markdown.replace("**", "").replace('`', "").lines() {
        let line = line.trim_end();
        let line = line.trim_start_matches('#').trim_start_matches(|c| c == ' ' && line.starts_with('#'));
        let indent = line.len() - line.trim_start().len();
        match line.trim_start().strip_prefix("* ").or(line.trim_start().strip_prefix("- ")) {
            Some(item) => text.push_str(&format!("{}•  {item}", &line[..indent])),
            None => text.push_str(line),
        }
        text.push('\n');
    }
    // [words](address) becomes words.
    while let Some(middle) = text.find("](") {
        let (Some(start), Some(end)) = (text[..middle].rfind('['), text[middle..].find(')')) else { break };
        let words = text[start + 1..middle].to_owned();
        text.replace_range(start..=middle + end, &words);
    }
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_an_app_by_its_path() {
        let app = |exe: &str| bundle(Path::new(exe)).map(|p| p.to_str().unwrap().to_owned());
        assert_eq!(app("/Applications/My Lily.app/Contents/MacOS/x").as_deref(), Some("/Applications/My Lily.app"));
        for other in ["/usr/bin/x", "/a.app/x", "/a/Contents/MacOS/x", "/a.app/Contents/MacOS/b/x", "x"] {
            assert_eq!(app(other), None, "{other}");
        }
    }

    /// Runs a test in a folder of its own.
    fn with_folder(name: &str, test: impl FnOnce(&Path)) {
        let dir = env::temp_dir().join(format!("lily-engine-{}-{name}", std::process::id()));
        let _ = remove(&dir);
        fs::create_dir_all(&dir).unwrap();
        test(&dir);
        remove(&dir).unwrap();
    }

    #[test]
    fn swaps_apps_at_once_or_in_steps() {
        with_folder("swap", |dir| {
            let (app, new, old) = (dir.join("a.app"), dir.join("new"), dir.join("old"));
            fs::create_dir_all(app.join("before")).unwrap();
            for swap in [swap, swap_in_steps] {
                assert!(swap(&app, &new, &old).is_err()); // there is no new one
                assert!(app.join("before").is_dir() && !old.exists());
            }
            fs::create_dir_all(new.join("after")).unwrap();
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            {
                exchange(&app, &new).unwrap();
                assert!(app.join("after").is_dir() && new.join("before").is_dir());
                exchange(&app, &new).unwrap();
            }
            swap_in_steps(&app, &new, &old).unwrap();
            assert!(app.join("after").is_dir() && old.join("before").is_dir() && !new.exists());
        });
    }

    #[cfg(unix)]
    #[test]
    fn only_what_can_be_moved_is_replaceable() {
        use std::os::unix::fs::PermissionsExt;
        with_folder("rights", |dir| {
            let app = dir.join("Lily.app");
            let exe = app.join("Contents/MacOS/lily-launcher");
            fs::create_dir_all(exe.parent().unwrap()).unwrap();
            assert!(replaceable(&exe) && replaceable(&dir.join("lily-launcher")));
            let allow = |dir: &Path, mode| fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
            for dir in [dir, &app] {
                allow(dir, 0o555);
                let (can, everything) = (replaceable(&exe), fs::write(dir.join("root"), "").is_ok());
                allow(dir, 0o755);
                // Nothing stops root.
                assert_eq!(can, everything, "{}", dir.display());
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn planted_links_are_not_followed() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        with_folder("links", |dir| {
            let (file, folder, exe) = (dir.join("file"), dir.join("folder"), dir.join("lily-launcher"));
            fs::write(&file, "precious").unwrap();
            fs::create_dir(&folder).unwrap();

            symlink(&file, probe(&exe)).unwrap();
            assert!(!replaceable(&exe));
            assert_eq!(fs::read(&file).unwrap(), b"precious");

            let temp = dir.join("temp");
            symlink(&folder, &temp).unwrap();
            assert!(make_private(&temp).is_err() && make_private(&folder).is_err());
            fs::remove_file(&temp).unwrap();
            make_private(&temp).unwrap();
            assert_eq!(temp.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        });
    }

    #[test]
    fn notes_are_readable() {
        let notes = "## What's **new**\r\n* A [map](https://x.org/a) and `code`\n  - deeper\n\nplain\n";
        assert_eq!(plain_text(notes), "What's new\n•  A map and code\n  •  deeper\n\nplain");
        assert_eq!(plain_text("odd ]( one"), "odd ]( one");
        assert_eq!(plain_text(""), "");
    }
}
