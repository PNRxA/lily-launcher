//! What is on the disk.
//!
//! ```text
//! <data>/settings.json
//! <data>/launcher.lock
//! <data>/cache/                    answers of GitHub
//! <data>/games/<id>/installed.json what is installed, and where
//! <data>/games/<id>/<version>/     the game, with a copy of that record inside
//! <data>/games/<id>/.new-<n>/      an installation that is under way
//! ```

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::releases::order;

/// The record's name inside a game's folder.
const MARKER: &str = ".lily.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub tag: String,
    pub published_at: String,
    pub sha256: String,
    /// The folder below games/<id>.
    pub dir: String,
    /// The program below that folder.
    pub program: String,
    // For a game that is gone from the list.
    pub title: String,
    pub repo: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { auto_update: true }
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
}

/// A game that is unpacked and checked, waiting to take its place.
#[derive(Debug)]
pub struct Staged {
    /// The temporary folder that holds everything.
    pub temp: PathBuf,
    /// The game's own folder in it.
    pub root: PathBuf,
    pub record: Installed,
}

impl Store {
    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn games(&self) -> PathBuf {
        self.root.join("games")
    }

    pub fn game(&self, id: &str) -> PathBuf {
        self.games().join(id)
    }

    pub fn dir(&self, id: &str, installed: &Installed) -> PathBuf {
        self.game(id).join(&installed.dir)
    }

    pub fn settings(&self) -> Settings {
        read(&self.root.join("settings.json")).unwrap_or_default()
    }

    pub fn save_settings(&self, settings: Settings) -> io::Result<()> {
        write_json(&self.root.join("settings.json"), &settings)
    }

    /// Everything that has a folder.
    pub fn ids(&self) -> Vec<String> {
        let entries = fs::read_dir(self.games()).into_iter().flatten().flatten();
        entries.filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok()).collect()
    }

    /// What is installed of a game. If the record is lost or wrong, the folders tell.
    pub fn load(&self, id: &str) -> Option<Installed> {
        let home = self.game(id);
        let usable = |i: &Installed| {
            plain(&i.dir)
                && crate::archive::safe_path(&i.program).is_ok()
                && home.join(&i.dir).join(&i.program).is_file()
        };
        if let Some(installed) = read::<Installed>(&home.join("installed.json")).filter(usable) {
            return Some(installed);
        }
        let found = folders(&home)
            .into_iter()
            .filter_map(|dir| {
                let mut installed: Installed = read(&home.join(&dir).join(MARKER))?;
                installed.dir = dir;
                usable(&installed).then_some(installed)
            })
            .max_by_key(|i| order(&i.tag, &i.published_at))?;
        let _ = write_json(&home.join("installed.json"), &found);
        Some(found)
    }

    /// Deletes what an interruption or an update has left behind.
    pub fn tidy(&self, id: &str, installed: Option<&Installed>) {
        let home = self.game(id);
        for dir in folders(&home) {
            if installed.is_none_or(|i| i.dir != dir) {
                let _ = remove(&home.join(dir));
            }
        }
        if installed.is_none() {
            let _ = fs::remove_dir(&home); // only if there is nothing else in it
        }
    }

    /// Puts a game in its place. The previous version stays usable until the very last step, and is
    /// left for `tidy`.
    pub fn commit(&self, id: &str, mut staged: Staged) -> io::Result<Installed> {
        let home = self.game(id);
        let name: String = staged.record.tag.trim_start_matches(['v', 'V']).chars().take(60).collect();
        let name = name.replace(|c: char| !(c.is_ascii_alphanumeric() || "-_+.".contains(c)), "_");
        let name = if plain(&name) { name } else { format!("version-{name}").replace('.', "_") };
        let dir = (1..)
            .map(|n| if n == 1 { name.clone() } else { format!("{name}-{n}") })
            .find(|dir| !home.join(dir).exists())
            .expect("a free name");
        staged.record.dir.clone_from(&dir);
        write_json(&staged.root.join(MARKER), &staged.record)?;
        patiently(|| fs::rename(&staged.root, home.join(&dir)))?;
        sync_dir(&home);
        write_json(&home.join("installed.json"), &staged.record)?;
        let _ = remove(&staged.temp);
        Ok(staged.record)
    }

    /// Deletes a game. Saved games are elsewhere, in a folder of the game's own.
    pub fn uninstall(&self, id: &str) -> io::Result<()> {
        let home = self.game(id);
        // The records first, so that half a game never counts as one.
        for dir in folders(&home) {
            gone(fs::remove_file(home.join(dir).join(MARKER)))?;
        }
        gone(fs::remove_file(home.join("installed.json")))?;
        gone(remove(&home))
    }
}

/// A name for one folder, right here.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':', '\0'])
}

fn folders(home: &Path) -> Vec<String> {
    let entries = fs::read_dir(home).into_iter().flatten().flatten();
    entries
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

fn gone(result: io::Result<()>) -> io::Result<()> {
    result.or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
}

/// Deletes a folder; links in it are deleted, not followed.
pub fn remove(dir: &Path) -> io::Result<()> {
    gone(patiently(|| fs::remove_dir_all(dir)))
}

/// Virus scanners on Windows hold on to new files for a moment.
fn patiently(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let tries = if cfg!(windows) { 15 } else { 1 };
    for _ in 1..tries {
        match action() {
            Err(e) if e.kind() != io::ErrorKind::NotFound => thread::sleep(Duration::from_millis(200)),
            result => return result,
        }
    }
    action()
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(value)?)
}

/// Replaces a file in one step, so that there is always a whole one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().expect("a folder");
    fs::create_dir_all(dir)?;
    let mut name = path.file_name().expect("a name").to_owned();
    name.push(".tmp");
    let temp = dir.join(name);
    let mut file = File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    patiently(|| fs::rename(&temp, path))?;
    sync_dir(dir);
    Ok(())
}

/// Makes a renaming last through a power cut, where the system has a way to ask for that.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    let _ = File::open(dir).and_then(|d| d.sync_all());
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        for bad in ["", ".", "..", ".new-1", "a/b", "a\\b", "c:"] {
            assert!(!plain(bad), "{bad:?}");
        }
        assert!(plain("0.1.0-beta+2"));
    }
}
