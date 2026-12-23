//! Talks to GitHub: small answers through a cache on disk, big files to disk.

use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ureq::{
    Agent, Body,
    http::{Response, StatusCode},
    tls::{RootCerts, TlsConfig},
};

use crate::{OWNER, REPO, VERSION, catalog::Game, store::write_atomic};

/// Where things are. Only tests and development change these.
#[derive(Clone, Debug)]
pub struct Bases {
    pub api: String,
    pub raw: String,
    pub download: String,
}

impl Default for Bases {
    fn default() -> Self {
        Self {
            api: "https://api.github.com".into(),
            raw: "https://raw.githubusercontent.com".into(),
            download: "https://github.com".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FetchError {
    Offline(String),
    /// Too many requests; the time when more are allowed.
    Limited(u64),
    Status(u16),
}

#[derive(Debug, PartialEq)]
pub enum DownloadError {
    Cancelled,
    Failed(String),
}

/// An answer as it lies in the cache.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cached {
    url: String,
    etag: Option<String>,
    pub checked_at: u64,
    pub body: String,
}

pub struct GitHub {
    agent: Agent,
    bases: Bases,
    cache: PathBuf,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl GitHub {
    pub fn new(bases: Bases, cache: PathBuf) -> Self {
        let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            .https_only(bases.api.starts_with("https:") && bases.download.starts_with("https:"))
            .http_status_as_error(false)
            .user_agent(format!("{REPO}/{VERSION}"))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .build()
            .into();
        Self { agent, bases, cache }
    }

    pub fn releases_url(&self, repo: &str) -> String {
        format!("{}/repos/{OWNER}/{repo}/releases?per_page=30", self.bases.api)
    }

    pub fn catalog_url(&self) -> String {
        format!("{}/{OWNER}/{REPO}/main/games.toml", self.bases.raw)
    }

    /// Whether the network is there at all. Costs nothing of the API's allowance.
    pub fn reachable(&self, timeout: Duration) -> bool {
        let request = self.agent.head(self.catalog_url()).config().timeout_global(Some(timeout)).build();
        request.call().is_ok()
    }

    /// What the cache has, however old.
    pub fn cached(&self, key: &str, url: &str) -> Option<Cached> {
        let text = fs::read_to_string(self.cache.join(format!("{key}.json"))).ok()?;
        serde_json::from_str(&text).ok().filter(|c: &Cached| c.url == url)
    }

    /// Asks again unless the cached answer is younger than `max_age` seconds. A repository without
    /// releases, or one that is not public, is an empty answer.
    pub fn fetch(&self, key: &str, url: &str, max_age: u64) -> Result<Cached, FetchError> {
        let mut cached = self.cached(key, url);
        let now = now();
        if let Some(c) = &cached
            && c.checked_at <= now
            && now - c.checked_at < max_age
        {
            return Ok(c.clone());
        }
        let mut request = self.agent.get(url);
        if url.starts_with(&self.bases.api) {
            request =
                request.header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28");
        }
        if let Some(etag) = cached.as_ref().and_then(|c| c.etag.as_ref()) {
            request = request.header("If-None-Match", etag);
        }
        let mut response = request.call().map_err(|e| FetchError::Offline(e.to_string()))?;
        let fresh = match (response.status(), &mut cached) {
            (StatusCode::NOT_MODIFIED, Some(c)) => {
                c.checked_at = now;
                c.clone()
            }
            (StatusCode::OK, _) => {
                let etag = header(&response, "etag").map(str::to_owned);
                let body = response.body_mut().with_config().limit(20 << 20).read_to_string();
                Cached {
                    url: url.into(),
                    etag,
                    checked_at: now,
                    body: body.map_err(|e| FetchError::Offline(e.to_string()))?,
                }
            }
            (StatusCode::NOT_FOUND, _) => Cached { url: url.into(), etag: None, checked_at: now, body: String::new() },
            (status, _) => return Err(refusal(status, &response, now)),
        };
        // A cache that cannot be written only means asking again next time.
        let _ = serde_json::to_vec(&fresh).map(|json| write_atomic(&self.cache.join(format!("{key}.json")), &json));
        Ok(fresh)
    }

    pub fn cover_path(&self, id: &str) -> PathBuf {
        self.cache.join("covers").join(id)
    }

    /// Fetches the picture of a game that is newer than this launcher.
    pub fn fetch_cover(&self, game: &Game) -> Option<()> {
        ["png", "jpg"].iter().find_map(|ext| {
            let url = format!("{}/{OWNER}/{REPO}/main/assets/covers/{}.{ext}", self.bases.raw, game.id);
            let mut response = self.agent.get(url).call().ok().filter(|r| r.status() == StatusCode::OK)?;
            let bytes = response.body_mut().with_config().limit(5 << 20).read_to_vec().ok()?;
            write_atomic(&self.cover_path(&game.id), &bytes).ok()
        })
    }

    /// Downloads belong to the owner's releases, whatever an answer says.
    fn check_download(&self, url: &str) -> Result<(), DownloadError> {
        let ours = url.strip_prefix(&format!("{}/{OWNER}/", self.bases.download));
        if ours.is_some_and(|rest| rest.contains("/releases/download/") && !rest.contains("..")) {
            Ok(())
        } else {
            Err(DownloadError::Failed(format!("Download failed\nUnexpected download address: {url}")))
        }
    }

    pub fn text(&self, url: &str) -> Result<String, DownloadError> {
        self.check_download(url)?;
        let mut response = self.agent.get(url).call().map_err(|e| failed(&e))?;
        expect_ok(response.status())?;
        response.body_mut().with_config().limit(1 << 20).read_to_string().map_err(|e| failed(&e))
    }

    /// Downloads a file and returns its SHA-256. `progress` hears how much there is so far, and
    /// stops the download by returning false.
    pub fn download(
        &self,
        url: &str,
        size: u64,
        to: &Path,
        mut progress: impl FnMut(u64) -> bool,
    ) -> Result<String, DownloadError> {
        self.check_download(url)?;
        let mut response = self.agent.get(url).call().map_err(|e| failed(&e))?;
        expect_ok(response.status())?;
        let mut file = File::create(to).map_err(|e| failed(&e))?;
        let mut reader = response.body_mut().as_reader();
        let (mut sha, mut done, mut buffer) = (Sha256::new(), 0, vec![0; 128 << 10]);
        loop {
            if !progress(done) {
                return Err(DownloadError::Cancelled);
            }
            let n = reader.read(&mut buffer).map_err(|e| {
                DownloadError::Failed(format!("Download was cut off\nThe download was interrupted: {e}"))
            })?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > size {
                break;
            }
            sha.update(&buffer[..n]);
            file.write_all(&buffer[..n])
                .map_err(|e| DownloadError::Failed(format!("Could not save it\nCould not save the download: {e}")))?;
        }
        if done != size {
            return Err(DownloadError::Failed(
                "Download was cut off\nThe download is incomplete. Please try again.".into(),
            ));
        }
        Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }
}

fn header<'a>(response: &'a Response<Body>, name: &str) -> Option<&'a str> {
    response.headers().get(name)?.to_str().ok()
}

/// GitHub says 403 or 429 when it has had enough, and in one of two ways for how long.
fn refusal(status: StatusCode, response: &Response<Body>, now: u64) -> FetchError {
    let number = |name| header(response, name).and_then(|v| v.parse::<u64>().ok());
    if matches!(status.as_u16(), 403 | 429) {
        if let Some(seconds) = number("retry-after") {
            return FetchError::Limited(now + seconds.min(6 * 3600));
        }
        if number("x-ratelimit-remaining") == Some(0) {
            return FetchError::Limited(number("x-ratelimit-reset").unwrap_or(0).clamp(now + 60, now + 6 * 3600));
        }
    }
    FetchError::Status(status.as_u16())
}

fn expect_ok(status: StatusCode) -> Result<(), DownloadError> {
    if status == StatusCode::OK {
        Ok(())
    } else {
        Err(DownloadError::Failed(format!("Download failed\nGitHub answered {status}.")))
    }
}

fn failed(error: &dyn std::fmt::Display) -> DownloadError {
    DownloadError::Failed(format!("Download failed\nCould not download: {error}"))
}
