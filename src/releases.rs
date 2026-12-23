//! Which release, and which of its files, is the right one for this computer.

use semver::Version;
use serde::Deserialize;

/// How long after its publication a release without downloads counts as "being built".
const BUILD_TIME: u64 = 3 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Windows,
    Mac,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Linux
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Linux => "Linux",
            Self::Windows => "Windows",
            Self::Mac => "macOS",
        }
    }
}

/// A release as GitHub's API describes it.
#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    pub published_at: Option<String>,
    pub body: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    /// "uploaded", or something else while it is on its way.
    #[serde(default)]
    pub state: String,
    /// "sha256:…"
    pub digest: Option<String>,
    pub browser_download_url: String,
}

/// Something to download.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub tag: String,
    pub published_at: String,
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: Option<String>,
    /// The release's own list of checksums, for want of a digest from GitHub.
    pub sums_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub candidate: Option<Candidate>,
    /// A newer release that has nothing for this platform, and whether it still may get it.
    pub pending: Option<(String, bool)>,
}

/// Sorts releases: by version, or by date where a tag is not a version. Versions win over other tags.
pub fn order(tag: &str, published_at: &str) -> (Option<Version>, String) {
    (version(tag), published_at.to_owned())
}

fn version(tag: &str) -> Option<Version> {
    let text = tag.trim_start_matches(['v', 'V']);
    let end = text.find(['-', '+']).unwrap_or(text.len());
    let (numbers, rest) = text.split_at(end);
    let zeros = match numbers.split('.').count() {
        1 => ".0.0",
        2 => ".0",
        _ => "",
    };
    Version::parse(&format!("{numbers}{zeros}{rest}")).ok()
}

/// "v1.2.0" whether the tag has the v or not; other tags as they are.
pub fn display(tag: &str) -> String {
    if version(tag).is_some() { format!("v{}", tag.trim_start_matches(['v', 'V'])) } else { tag.to_owned() }
}

/// Whether two tags mean the same version, as "v1.0" and "1.0.0" do.
pub fn same(a: &str, b: &str) -> bool {
    a == b || version(a).is_some_and(|v| Some(v) == version(b))
}

/// Published releases, the newest first.
pub fn published(mut releases: Vec<Release>) -> Vec<Release> {
    releases.retain(|r| !r.draft && !r.prerelease && r.published_at.is_some());
    releases
        .sort_by_cached_key(|r| std::cmp::Reverse(order(&r.tag_name, r.published_at.as_deref().unwrap_or_default())));
    releases
}

/// Picks from `published` releases: the newest that has a download for the platform.
pub fn select(releases: &[Release], platform: Platform, repo: &str, now: u64) -> Selection {
    let mut selection = Selection::default();
    for release in releases {
        let published_at = release.published_at.clone().unwrap_or_default();
        let ready = || release.assets.iter().filter(|a| a.state == "uploaded" || a.state.is_empty());
        let best = ready().filter_map(|a| Some((rank(&a.name, platform, repo)?, a))).max_by_key(|(rank, _)| *rank);
        if let Some((_, asset)) = best {
            selection.candidate = Some(Candidate {
                tag: release.tag_name.clone(),
                published_at,
                name: asset.name.clone(),
                url: asset.browser_download_url.clone(),
                size: asset.size,
                sha256: asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).and_then(sha256),
                sums_url: ready()
                    .find(|a| matches!(a.name.to_ascii_lowercase().as_str(), "sha256sums" | "sha256sums.txt"))
                    .map(|a| a.browser_download_url.clone()),
            });
            break;
        }
        if selection.pending.is_none() {
            let building = epoch(&published_at).is_none_or(|t| now < t + BUILD_TIME);
            selection.pending = Some((release.tag_name.clone(), building));
        }
    }
    selection
}

/// How well a file fits, or `None` if it is for something else.
fn rank(name: &str, platform: Platform, repo: &str) -> Option<u8> {
    let name = name.to_ascii_lowercase();
    let stem = [".zip", ".tar.gz", ".tgz"].iter().find_map(|e| name.strip_suffix(e))?;
    let has = |tokens: &[&str]| stem.split(['-', '_', '.', ' ']).any(|part| tokens.contains(&part));
    if has(&["server", "debug", "symbols", "source", "src"]) {
        return None;
    }
    let ours = match platform {
        Platform::Linux => has(&["linux"]),
        Platform::Windows => has(&["windows", "win", "win64"]),
        Platform::Mac => has(&["macos", "osx", "mac", "darwin"]),
    };
    let intel = stem.contains("x86_64") || has(&["amd64", "x64"]);
    let arm = has(&["arm64", "aarch64", "armv7", "arm"]);
    let old = stem.contains("x86_32") || has(&["i686", "i386"]);
    let runs = match platform {
        Platform::Mac if has(&["universal"]) || !(intel || arm) => true,
        Platform::Mac => {
            if cfg!(target_arch = "aarch64") {
                arm
            } else {
                intel
            }
        }
        _ => !arm && !old,
    };
    (ours && runs)
        .then(|| 2 * u8::from(name.starts_with(&repo.to_ascii_lowercase())) + u8::from(intel || has(&["universal"])))
}

/// A checksum in the form it is compared in.
fn sha256(text: &str) -> Option<String> {
    (text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())).then(|| text.to_ascii_lowercase())
}

/// Finds a file in the output of `sha256sum`.
pub fn from_sums(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*').trim_start_matches("./");
        if file == name { sha256(sum) } else { None }
    })
}

/// Seconds since 1970 of "2026-12-23T01:36:06Z".
fn epoch(iso: &str) -> Option<u64> {
    let n = |range: std::ops::Range<usize>| iso.get(range)?.parse::<u64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    if y < 1970 || !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) }; // years that start in March
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some(days * 86400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?)
}

#[cfg(test)]
mod tests {
    use super::{Platform::*, *};

    const NOW: u64 = 1_800_000_000; // 2027-01-15

    fn release(tag: &str, date: &str, names: &[&str]) -> Release {
        let asset = |name: &&str| Asset {
            name: (*name).into(),
            size: 1,
            state: "uploaded".into(),
            digest: None,
            browser_download_url: format!("https://example.org/{tag}/{name}"),
        };
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            published_at: Some(date.into()),
            body: None,
            assets: names.iter().map(asset).collect(),
        }
    }

    fn pick(releases: Vec<Release>, platform: Platform, repo: &str) -> Selection {
        select(&published(releases), platform, repo, NOW)
    }

    #[test]
    fn picks_the_right_file_of_every_game() {
        const NONE: &str = "";
        // repo, all files of the release, then the expected ones for Linux, Windows and macOS
        let table: &[(&str, &[&str], [&str; 3])] = &[
            (
                "coop-action-rpg",
                &[
                    "SHA256SUMS.txt",
                    "coop-server-linux-x86_64.zip",
                    "coop-server-windows-x86_64.zip",
                    "coop-server-macos-universal.zip",
                    "coop-action-rpg-linux-x86_64.zip",
                    "coop-action-rpg-windows-x86_64.zip",
                    "coop-action-rpg-macos-universal.zip",
                ],
                [
                    "coop-action-rpg-linux-x86_64.zip",
                    "coop-action-rpg-windows-x86_64.zip",
                    "coop-action-rpg-macos-universal.zip",
                ],
            ),
            (
                "tumblefire",
                &[
                    "SHA256SUMS.txt",
                    "tumblefire-server-0.1.0-linux-x86_64.tar.gz",
                    "tumblefire-server-0.1.0-windows-x86_64.zip",
                    "tumblefire-server-0.1.0-macos-universal.tar.gz",
                    "tumblefire-0.1.0-linux-x86_64.zip",
                    "tumblefire-0.1.0-windows-x86_64.zip",
                    "tumblefire-0.1.0-macos-universal.zip",
                ],
                [
                    "tumblefire-0.1.0-linux-x86_64.zip",
                    "tumblefire-0.1.0-windows-x86_64.zip",
                    "tumblefire-0.1.0-macos-universal.zip",
                ],
            ),
            (
                "hearthmoor",
                &[
                    "hearthmoor-0.1.0-linux-x86_64.tar.gz",
                    "hearthmoor-0.1.0-macos-universal.zip",
                    "hearthmoor-0.1.0-windows-x86_64.zip",
                    "hearthmoor-server-0.1.0-linux-x86_64.tar.gz",
                    "hearthmoor-server-0.1.0-windows-x86_64.zip",
                    "SHA256SUMS",
                ],
                [
                    "hearthmoor-0.1.0-linux-x86_64.tar.gz",
                    "hearthmoor-0.1.0-windows-x86_64.zip",
                    "hearthmoor-0.1.0-macos-universal.zip",
                ],
            ),
            (
                "dassie-bay",
                &[
                    "dassie-server-0.1.0-linux-x86_64.tar.gz",
                    "dassie-server-0.1.0-macos-universal.tar.gz",
                    "dassie-server-0.1.0-windows-x86_64.zip",
                    "dassie-bay-0.1.0-linux-x86_64.tar.gz",
                    "dassie-bay-0.1.0-macos.zip",
                    "dassie-bay-0.1.0-windows-x86_64.zip",
                    "SHA256SUMS",
                ],
                [
                    "dassie-bay-0.1.0-linux-x86_64.tar.gz",
                    "dassie-bay-0.1.0-windows-x86_64.zip",
                    "dassie-bay-0.1.0-macos.zip",
                ],
            ),
            (
                "tusk-and-tide",
                &[
                    "tt-server-linux.tar.gz",
                    "tt-server-windows.zip",
                    "tusk-and-tide-linux.tar.gz",
                    "tusk-and-tide-windows.zip",
                ],
                ["tusk-and-tide-linux.tar.gz", "tusk-and-tide-windows.zip", NONE],
            ),
            (
                "tusk-and-tide",
                &["TuskAndTide_1.0_Linux.tgz", "TuskAndTide-win64.zip", "TuskAndTide-osx.zip", "tt-server-macos.zip"],
                ["TuskAndTide_1.0_Linux.tgz", "TuskAndTide-win64.zip", "TuskAndTide-osx.zip"],
            ),
            // Only servers, other processors, or other kinds of file.
            (
                "x",
                &[
                    "x-server-linux-x86_64.zip",
                    "x-linux-arm64.zip",
                    "x-windows-x86_32.zip",
                    "x-linux-x86_64.deb",
                    "x-darwin.txt",
                ],
                [NONE; 3],
            ),
            // The game's own name wins over a stranger, and a known processor over none.
            (
                "x",
                &["editor-linux-x86_64.zip", "x-linux.zip", "x-linux-x86_64.zip"],
                ["x-linux-x86_64.zip", NONE, NONE],
            ),
        ];
        for (repo, names, expected) in table {
            for (platform, expected) in [Linux, Windows, Mac].into_iter().zip(expected) {
                let mut names = names.to_vec();
                for _ in 0..names.len() {
                    names.rotate_left(1); // the order must not matter
                    let found = pick(vec![release("v0.1.0", "2026-01-01T00:00:00Z", &names)], platform, repo);
                    assert_eq!(found.candidate.map_or(String::new(), |c| c.name), *expected, "{repo} on {platform:?}");
                }
            }
        }
    }

    #[test]
    fn falls_back_to_an_older_release_and_says_so() {
        let old = release("v0.1.0", "2026-01-01T00:00:00Z", &["x-linux.zip", "SHA256SUMS"]);
        let new = |date: &str, names: &[&str]| release("v0.2.0", date, names);

        let s = pick(vec![new("2027-01-15T07:30:00Z", &[]), old.clone()], Linux, "x");
        assert_eq!(s.candidate.as_ref().unwrap().tag, "v0.1.0");
        assert!(s.candidate.unwrap().sums_url.unwrap().ends_with("v0.1.0/SHA256SUMS"));
        assert_eq!(s.pending, Some(("v0.2.0".into(), true)));

        let s = pick(vec![new("2027-01-10T07:30:00Z", &["x-windows.zip"]), old.clone()], Linux, "x");
        assert_eq!(s.pending, Some(("v0.2.0".into(), false)));

        // Still on its way up.
        let mut uploading = new("2027-01-15T07:30:00Z", &["x-linux.zip"]);
        uploading.assets[0].state = "starter".into();
        assert_eq!(pick(vec![uploading, old.clone()], Linux, "x").candidate.unwrap().tag, "v0.1.0");

        assert_eq!(pick(vec![], Linux, "x"), Selection::default());
        assert_eq!(pick(vec![old, new("2026-02-01T00:00:00Z", &["x-linux.zip"])], Linux, "x").pending, None);
    }

    #[test]
    fn ignores_drafts_and_prereleases_and_orders_by_version() {
        let mut draft = release("v3.0.0", "2026-03-01T00:00:00Z", &["x-linux.zip"]);
        draft.draft = true;
        let mut pre = release("v2.0.0", "2026-03-01T00:00:00Z", &["x-linux.zip"]);
        pre.prerelease = true;
        let old_line = release("v1.9.1", "2026-04-01T00:00:00Z", &["x-linux.zip"]); // a late fix
        let newest = release("1.10", "2026-02-01T00:00:00Z", &["x-linux.zip"]);
        let odd = release("nightly", "2026-05-01T00:00:00Z", &["x-linux.zip"]);
        assert_eq!(pick(vec![draft, pre, odd, old_line, newest], Linux, "x").candidate.unwrap().tag, "1.10");
        assert_eq!(
            (display("1.10"), display("v0.1.0"), display("nightly")),
            ("v1.10".into(), "v0.1.0".into(), "nightly".into())
        );
    }

    #[test]
    fn reads_checksums_and_dates() {
        let sum = "AB".repeat(32);
        let sums = format!("{}  other.zip\n{sum} *x.zip\r\nshort  y.zip\n", "0".repeat(64));
        assert_eq!(from_sums(&sums, "x.zip"), Some("ab".repeat(32)));
        assert_eq!(from_sums(&sums, "y.zip"), None);
        assert_eq!(from_sums(&sums, "z.zip"), None);
        assert_eq!(epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch("2027-01-15T08:00:00Z"), Some(NOW));
        assert_eq!(epoch("2024-02-29T00:00:01Z"), Some(1_709_164_801));
        assert_eq!(epoch("soon"), None);
    }
}
