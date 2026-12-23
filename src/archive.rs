//! Unpacks downloads without trusting them: nothing gets outside the target folder.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

use flate2::read::GzDecoder;

/// No game comes close. Stops archives that unpack to more than anyone has room for.
const MAX_SIZE: u64 = 30 << 30;

/// Checks a path from an archive or a list: relative, straight down, and possible on every system.
pub fn safe_path(name: &str) -> Result<PathBuf, String> {
    let bad = || format!("Unsafe path in the archive: {name:?}");
    let path = name.replace('\\', "/"); // some Windows tools write these into zips
    if path.starts_with('/') || path.contains([':', '\0']) {
        return Err(bad());
    }
    let mut safe = PathBuf::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(bad()),
            _ if cfg!(windows) && (crate::catalog::reserved(part) || part.ends_with([' ', '.'])) => return Err(bad()),
            _ => safe.push(part),
        }
    }
    if safe.as_os_str().is_empty() { Err(bad()) } else { Ok(safe) }
}

struct Unpacker<'a> {
    root: &'a Path,
    left: u64,
    /// Made last, so that nothing can be written through them.
    links: Vec<(PathBuf, String)>,
}

impl Unpacker<'_> {
    fn dir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(self.root.join(path))
    }

    fn file(&mut self, path: &Path, mode: Option<u32>, from: &mut dyn Read) -> Result<(), String> {
        let target = self.root.join(path);
        let mut write = || -> io::Result<u64> {
            fs::create_dir_all(target.parent().expect("a folder"))?;
            let mut file = File::create(&target)?;
            let n = io::copy(&mut from.take(self.left + 1), &mut file)?;
            #[cfg(unix)]
            if let Some(mode) = mode {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(mode & 0o755 | 0o600))?;
            }
            #[cfg(not(unix))]
            let _ = mode;
            // The old version is deleted afterwards, so this one has to be on the disk for certain.
            file.sync_all()?;
            Ok(n)
        };
        let n = write().map_err(|e| format!("Could not unpack {}: {e}", path.display()))?;
        self.left = self.left.checked_sub(n).ok_or("The archive is too big.")?;
        Ok(())
    }

    fn finish(self) -> Result<(), String> {
        let bad = |path: &Path| format!("Unsafe link in the archive: {}", path.display());
        for (path, target) in &self.links {
            // By its text first, then, with all links in place, by where it really leads.
            let mut at: Vec<_> = path.parent().into_iter().flat_map(Path::components).collect();
            for part in Path::new(target).components() {
                match part {
                    Component::Normal(_) => at.push(part),
                    Component::CurDir => {}
                    Component::ParentDir if at.pop().is_some() => {}
                    _ => return Err(bad(path)),
                }
            }
            let place = self.root.join(path);
            fs::create_dir_all(place.parent().expect("a folder"))
                .and_then(|()| symlink(target, &place))
                .map_err(|e| format!("Could not unpack {}: {e}", path.display()))?;
        }
        let root = self.root.canonicalize().map_err(|e| e.to_string())?;
        for (path, _) in &self.links {
            if !self.root.join(path).canonicalize().is_ok_and(|real| real.starts_with(&root)) {
                return Err(bad(path));
            }
        }
        Ok(())
    }
}

/// Unpacks a .zip or .tar.gz into an empty folder.
pub fn unpack(archive: &Path, name: &str, into: &Path) -> Result<(), String> {
    let file = File::open(archive).map_err(|e| e.to_string())?;
    let mut out = Unpacker { root: into, left: MAX_SIZE, links: Vec::new() };
    out.dir(Path::new("")).map_err(|e| e.to_string())?;
    if name.to_ascii_lowercase().ends_with(".zip") { unzip(file, &mut out) } else { untar(file, &mut out) }?;
    out.finish()
}

fn unzip(file: File, out: &mut Unpacker) -> Result<(), String> {
    let broken = |e: zip::result::ZipError| format!("The archive is damaged: {e}");
    let mut zip = zip::ZipArchive::new(file).map_err(broken)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(broken)?;
        let path = safe_path(&entry.name().map_err(broken)?)?;
        if entry.is_dir() {
            out.dir(&path).map_err(|e| e.to_string())?;
        } else if entry.is_symlink() {
            out.links.push((path, read_link(&mut entry)?));
        } else {
            out.file(&path, entry.unix_mode(), &mut entry)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
use std::os::unix::fs::symlink;

/// Downloads for Windows have no links, and making some takes special rights there.
#[cfg(not(unix))]
fn symlink(_: &str, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

fn read_link(entry: &mut dyn Read) -> Result<String, String> {
    let mut target = String::new();
    entry.take(4096).read_to_string(&mut target).map_err(|e| format!("The archive is damaged: {e}"))?;
    Ok(target)
}

fn untar(file: File, out: &mut Unpacker) -> Result<(), String> {
    use tar::EntryType;
    let broken = |e: io::Error| format!("The archive is damaged: {e}");
    let mut tar = tar::Archive::new(GzDecoder::new(io::BufReader::new(file)));
    for entry in tar.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let kind = entry.header().entry_type();
        if kind == EntryType::XGlobalHeader {
            continue;
        }
        let name = String::from_utf8(entry.path_bytes().into_owned()).map_err(|_| "Unreadable name in the archive.")?;
        if kind == EntryType::Directory && Path::new(&name).components().all(|c| c == Component::CurDir) {
            continue; // `tar -C folder .`
        }
        let path = safe_path(&name)?;
        match kind {
            EntryType::Directory => out.dir(&path).map_err(|e| e.to_string())?,
            EntryType::Symlink => {
                let target = entry.link_name_bytes().and_then(|t| String::from_utf8(t.into_owned()).ok());
                out.links.push((path, target.ok_or("Unreadable link in the archive.")?));
            }
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => {
                let mode = entry.header().mode().ok();
                out.file(&path, mode, &mut entry)?;
            }
            _ => return Err(format!("Unsupported entry in the archive: {name}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_that_stay_inside() {
        for bad in
            ["", ".", "/", "/etc/passwd", "..", "a/../../b", "a/..", "..\\b", "\\\\host\\share", "C:\\x", "c:x", "a\0b"]
        {
            assert!(safe_path(bad).is_err(), "{bad:?}");
        }
        assert_eq!(safe_path("./a//b/").unwrap(), Path::new("a").join("b"));
        assert_eq!(safe_path("a\\b..c").unwrap(), Path::new("a").join("b..c"));
    }
}
