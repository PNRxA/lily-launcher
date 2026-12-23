//! A stand-in for GitHub on localhost, for the tests and for `cargo run --example fake-github`.
#![allow(dead_code)]

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Cursor, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use flate2::{Compression, write::GzEncoder};
use launcher::github::Bases;
use sha2::{Digest, Sha256};

#[derive(Clone, Default)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Arc<Vec<u8>>,
    /// Hang up after this many bytes.
    pub cut: Option<usize>,
    /// Bytes per second; 0 is as fast as it goes.
    pub speed: usize,
}

#[derive(Default)]
pub struct State {
    pub replies: HashMap<String, Reply>,
    /// Path and answered status of every request.
    pub log: Vec<(String, u16)>,
    /// Answers everything on the API with this.
    pub refuse: Option<Reply>,
    /// Hangs up on everyone, like no network at all.
    pub dead: bool,
}

#[derive(Clone)]
pub struct Fake {
    pub url: String,
    pub state: Arc<Mutex<State>>,
}

#[derive(Clone)]
pub struct File {
    pub name: String,
    pub bytes: Vec<u8>,
    /// What the release says; `None` leaves it out.
    pub digest: Option<String>,
    pub cut: Option<usize>,
    pub speed: usize,
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn file(name: &str, bytes: Vec<u8>) -> File {
    File { name: name.into(), digest: Some(format!("sha256:{}", sha256(&bytes))), bytes, cut: None, speed: 0 }
}

pub struct FakeRelease {
    pub tag: String,
    pub date: String,
    pub notes: String,
    pub files: Vec<File>,
}

pub fn release(tag: &str, date: &str, files: Vec<File>) -> FakeRelease {
    FakeRelease { tag: tag.into(), date: date.into(), notes: format!("Notes of {tag}"), files }
}

impl Fake {
    pub fn start(port: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let fake = Self { url, state: Arc::default() };
        let state = fake.state.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = state.clone();
                thread::spawn(move || serve(stream, &state));
            }
        });
        fake
    }

    pub fn bases(&self) -> Bases {
        Bases { api: format!("{}/api", self.url), raw: format!("{}/raw", self.url), download: self.url.clone() }
    }

    pub fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
        let body: Vec<u8> = body.into();
        let etag = ("ETag".into(), format!("\"{}\"", &sha256(&body)[..16]));
        let reply = Reply { status: 200, headers: vec![etag], body: Arc::new(body), ..Reply::default() };
        self.state.lock().unwrap().replies.insert(path.into(), reply);
    }

    /// The answer of the online service.
    pub fn online(&self, status: u16, body: &str) {
        let mut reply = Reply { status, body: Arc::new(body.into()), ..Reply::default() };
        if status == 302 {
            reply.headers.push(("Location".into(), format!("{}{body}", self.url)));
        }
        self.state.lock().unwrap().replies.insert("/status".into(), reply);
    }

    /// Its address, for games.toml. With a pin, as that goes without a certificate.
    pub fn online_server(&self) -> String {
        format!("{}/{}", self.url.trim_start_matches("http://"), "a".repeat(52))
    }

    /// Replaces all releases of a repository.
    pub fn releases(&self, repo: &str, releases: Vec<FakeRelease>) {
        let mut json = Vec::new();
        for release in releases {
            let base = format!("/PNRxA/{repo}/releases/download/{}", release.tag);
            let mut assets = Vec::new();
            for file in release.files {
                let path = format!("{base}/{}", file.name);
                assets.push(serde_json::json!({
                    "name": file.name, "size": file.bytes.len(), "state": "uploaded", "digest": file.digest,
                    "browser_download_url": format!("{}{path}", self.url),
                }));
                // GitHub sends downloads on to another address.
                let storage = format!("/storage{path}");
                let to = ("Location".into(), format!("{}{storage}", self.url));
                let mut state = self.state.lock().unwrap();
                state.replies.insert(path, Reply { status: 302, headers: vec![to], ..Reply::default() });
                let bytes = Reply {
                    status: 200,
                    body: Arc::new(file.bytes),
                    cut: file.cut,
                    speed: file.speed,
                    ..Reply::default()
                };
                state.replies.insert(storage, bytes);
            }
            json.push(serde_json::json!({
                "tag_name": release.tag, "draft": false, "prerelease": false, "published_at": release.date,
                "body": release.notes, "assets": assets,
            }));
        }
        self.put(&format!("/api/repos/PNRxA/{repo}/releases"), serde_json::to_vec(&json).unwrap());
    }

    pub fn refuse(&self, reply: Option<Reply>) {
        self.state.lock().unwrap().refuse = reply;
    }

    /// How often a path was asked for, by status.
    pub fn count(&self, path: &str, status: u16) -> usize {
        self.state.lock().unwrap().log.iter().filter(|(p, s)| p.contains(path) && *s == status).count()
    }
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
    let Some(path) = lines.next().and_then(|l| Some(l.split(' ').nth(1)?.split('?').next()?.to_owned())) else {
        return;
    };
    if state.lock().unwrap().dead {
        return;
    }
    let headers: Vec<String> = lines.take_while(|l| !l.is_empty()).collect();
    let known = headers.iter().find_map(|h| h.to_ascii_lowercase().strip_prefix("if-none-match: ").map(str::to_owned));

    let mut reply = {
        let state = state.lock().unwrap();
        let refused = state.refuse.clone().filter(|_| path.starts_with("/api"));
        refused.or_else(|| state.replies.get(&path).cloned()).unwrap_or(Reply { status: 404, ..Reply::default() })
    };
    if reply.status == 200
        && known.is_some()
        && reply.headers.iter().any(|(n, v)| n == "ETag" && Some(v) == known.as_ref())
    {
        reply = Reply { status: 304, ..Reply::default() };
    }
    state.lock().unwrap().log.push((path, reply.status));
    let mut head =
        format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n", reply.status, reply.body.len());
    for (name, value) in &reply.headers {
        head += &format!("{name}: {value}\r\n");
    }
    let _ = stream.write_all(format!("{head}\r\n").as_bytes());
    let body = &reply.body[..reply.cut.unwrap_or(reply.body.len())];
    for chunk in body.chunks(if reply.speed == 0 { 1 << 20 } else { reply.speed / 50 }) {
        if stream.write_all(chunk).is_err() {
            return;
        }
        if reply.speed > 0 {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// A file or link for an archive: path, content or target, permissions (of the type of a link: 0o120777).
pub type Entry<'a> = (&'a str, &'a [u8], u32);

pub fn tar_gz(entries: &[Entry]) -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (path, content, mode) in entries {
        let mut header = tar::Header::new_ustar();
        // Not through set_path, which refuses the bad ones.
        header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_mode(mode & 0o777);
        if mode & 0o170_000 == 0o120_000 {
            header.set_entry_type(tar::EntryType::Symlink);
            header.as_old_mut().linkname[..content.len()].copy_from_slice(content);
            header.set_size(0);
            header.set_cksum();
            tar.append(&header, Cursor::new([])).unwrap();
        } else {
            header.set_size(content.len() as u64);
            header.set_cksum();
            tar.append(&header, *content).unwrap();
        }
    }
    tar.into_inner().unwrap().finish().unwrap()
}

/// Written by hand, as the `zip` crate refuses to make the bad ones. Nothing is compressed.
pub fn zip(entries: &[Entry]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (path, content, mode) in entries {
        let mut crc = flate2::Crc::new();
        crc.update(content);
        let (offset, size) = (out.len() as u32, content.len() as u32);
        let mut common = Vec::new();
        common.extend(20_u16.to_le_bytes()); // version needed
        common.extend([0; 8]); // flags, method, time, date
        common.extend(crc.sum().to_le_bytes());
        common.extend(size.to_le_bytes());
        common.extend(size.to_le_bytes());
        common.extend((path.len() as u16).to_le_bytes());
        common.extend([0; 2]); // extra field
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(path.as_bytes());
        out.extend(*content);
        directory.extend(b"PK\x01\x02");
        directory.extend((3_u16 << 8 | 20).to_le_bytes()); // made on Unix
        directory.extend(&common);
        directory.extend([0; 6]); // comment, disk, internal attributes
        let mode = if mode & 0o170_000 == 0 { mode | 0o100_000 } else { *mode };
        directory.extend((mode << 16).to_le_bytes());
        directory.extend(offset.to_le_bytes());
        directory.extend(path.as_bytes());
    }
    let (start, size, count) = (out.len() as u32, directory.len() as u32, entries.len() as u16);
    out.extend(directory);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}
