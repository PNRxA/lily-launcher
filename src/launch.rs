//! Finds a game's program, starts it, and knows whether it is running.

use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};

use crate::{archive::safe_path, releases::Platform};

/// Archives have one folder at the top, or none. Returns the folder with the game in it.
pub fn content_root(unpacked: &Path) -> PathBuf {
    let mut entries = list(unpacked);
    entries.retain(|p| !name(p).starts_with('.') && name(p) != "__MACOSX");
    match entries.as_slice() {
        [only] if only.is_dir() && !is_app(only) => only.clone(),
        _ => unpacked.to_owned(),
    }
}

/// Finds the program to start below `root`, and returns its path relative to that.
pub fn find_program(root: &Path, platform: Platform, wanted: Option<&str>) -> Result<String, String> {
    let found = match wanted {
        Some(path) => root.join(safe_path(path)?),
        None => {
            let nested = || list(root).into_iter().filter(|p| p.is_dir()).flat_map(|p| list(&p));
            let pick = |paths: Vec<PathBuf>| match platform {
                Platform::Mac => pick_app(&paths),
                _ => pick_program(paths, platform),
            };
            pick(list(root)).or_else(|| pick(nested().collect())).ok_or("There is no program in the archive.")?
        }
    };
    if !found.is_file() {
        return Err(format!("The archive has no {}.", found.strip_prefix(root).unwrap_or(&found).display()));
    }
    let relative = found.strip_prefix(root).expect("below the root").components();
    Ok(relative.map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
}

fn pick_program(mut paths: Vec<PathBuf>, platform: Platform) -> Option<PathBuf> {
    paths.retain(|p| p.is_file());
    let extension = if platform == Platform::Windows { "exe" } else { "x86_64" };
    let programs = paths.iter().filter(|p| {
        let name = name(p).to_ascii_lowercase();
        let helper = name.ends_with("console.exe") || name.contains("crash") || name.contains("server");
        p.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension)) && !helper
    });
    // Godot puts the game's data next to its program, under the same name.
    let size = |p: &Path| p.metadata().map_or(0, |m| m.len());
    let best = programs.max_by_key(|p| (p.with_extension("pck").is_file(), size(p))).cloned();
    best.or_else(|| {
        // Not made by Godot, perhaps: a lone Linux program without an extension.
        let elf = |p: &Path| {
            let mut magic = [0; 4];
            File::open(p).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && magic == *b"\x7fELF"
        };
        paths.into_iter().find(|p| platform == Platform::Linux && p.extension().is_none() && elf(p))
    })
}

fn pick_app(paths: &[PathBuf]) -> Option<PathBuf> {
    let app = paths.iter().find(|p| is_app(p))?;
    let programs = list(&app.join("Contents/MacOS"));
    let stem = app.file_stem()?;
    programs.iter().find(|p| p.file_name() == Some(stem)).or(programs.first()).cloned()
}

/// The .app at the top of an archive.
pub fn find_app(root: &Path) -> Option<PathBuf> {
    list(root).into_iter().find(|p| is_app(p))
}

fn is_app(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "app") && path.is_dir()
}

fn name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

fn list(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    paths.sort();
    paths
}

/// Archives made on Windows lose the permission to run. And macOS refuses unsigned programs that
/// carry the mark of a browser's download; ours do not get one, but it is cheap to be certain.
pub fn make_runnable(root: &Path, program: &str) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join(program);
        let mode = path.metadata()?.permissions().mode();
        if mode & 0o100 == 0 {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode | 0o755))?;
        }
    }
    if cfg!(target_os = "macos") {
        let _ = Command::new("/usr/bin/xattr")
            .args(["-dr", "com.apple.quarantine"])
            .arg(root)
            .stderr(Stdio::null())
            .status();
    }
    let _ = (root, program);
    Ok(())
}

/// Starts a game on its own feet: it outlives the launcher. Its complaints go to `log`.
pub fn start(dir: &Path, program: &str, log: &Path) -> io::Result<Child> {
    // On a Mac that is the folder of the .app, as when it is started from the Finder's window.
    let mut command = Command::new(dir.join(program));
    command.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null());
    command.stderr(File::create(log).map_or_else(|_| Stdio::null(), Stdio::from));
    #[cfg(unix)]
    {
        // Ctrl-C in the terminal that started the launcher is not meant for the game.
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    #[cfg(windows)]
    {
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW,
        );
    }
    command.spawn()
}

/// The end of a log, for an error message.
pub fn tail(log: &Path) -> String {
    let read = || -> io::Result<String> {
        let mut file = File::open(log)?;
        let length = file.metadata()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(2000)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
    };
    read().unwrap_or_default()
}

/// Whether a program from this folder is running, whoever started it: an earlier launcher, or the
/// player directly.
pub fn running_from(dir: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else { return false };
    let exe = ProcessRefreshKind::nothing().with_exe(UpdateKind::Always);
    let Ok(mut system) = System::new_with_specifics(RefreshKind::nothing()) else { return false };
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, exe);
    // Windows writes canonical paths with a prefix that process lists do not have.
    let inside = |exe: &Path| exe.starts_with(&dir) || exe.canonicalize().is_ok_and(|exe| exe.starts_with(&dir));
    system.processes().values().filter_map(|p| p.exe()).any(inside)
}
