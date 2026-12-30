//! "Is there a newer version?" — asks this app's own release feed, set when it was built, and
//! compares release numbers. Custom build: the project it is based on is never asked.
//!
//! The feed is one small file: `payload`, the JSON of the newest release, and `signature`, its
//! Ed25519 signature. Only the holder of the private key can put a release on offer, whoever can
//! write to the place the file is served from. The payload names the archive's SHA-256, which the
//! download is checked against, so the signature covers what is installed.
//! Read-only: it never downloads an app or installs anything.

use crate::i18n::{tr, tr_c};
use crate::model::changelog::{Published, ReleaseNotes, Stability, Version};
use crate::service::update::download::{self, DownloadError};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

/// Where the feed is and the key it is signed with (64 hex digits). A build made without them has
/// no updates of its own.
const FEED_URL: Option<&str> = option_env!("DEGENVIEW_UPDATE_FEED");
const FEED_KEY: Option<&str> = option_env!("DEGENVIEW_UPDATE_KEY");
/// This build's release number, which only grows (the UTC time it was made: 202612231310).
const RELEASE_NUMBER: Option<&str> = option_env!("DEGENVIEW_RELEASE_NUMBER");
const MAX_FEED_BYTES: u64 = 64 * 1024;
const FEED_TIMEOUT: Duration = Duration::from_secs(20);

/// Which releases the updater offers. This app has one line of releases: the choice is kept only for
/// the setting saved before.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Channel {
    #[default]
    Stable,
    ReleaseCandidate,
}

impl Channel {
    pub const ALL: [Self; 2] = [Self::Stable, Self::ReleaseCandidate];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => tr_c!("update channel", "Stable"),
            Self::ReleaseCandidate => tr_c!("update channel", "Release Candidate"),
        }
    }

    /// The value saved in the `update.channel` setting.
    pub fn key(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::ReleaseCandidate => "rc",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|channel| channel.key() == key)
    }

    /// The channel a build of `version` came from.
    pub fn of_version(version: &str) -> Self {
        match Version::parse(version).map(|version| version.stability()) {
            Some(Stability::ReleaseCandidate) => Self::ReleaseCandidate,
            _ => Self::Stable,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateOutcome {
    UpToDate,
    Available(Release),
    Failed(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Release {
    /// The release number, as text.
    pub tag: String,
    /// What people read: "2026.12.23".
    pub version: String,
    /// The page of the releases.
    pub url: String,
    /// This platform's download, when the release has one `service::update::install` can install.
    pub asset: Option<ReleaseAsset>,
    /// Why the release is only offered for manual download, when it is not installable.
    pub manual_only: Option<&'static str>,
    /// The notes file this release carries. This app's releases have none.
    pub notes_asset: Option<Box<ReleaseAsset>>,
    /// What changed, when it is known.
    pub notes: Option<Arc<ReleaseNotes>>,
}

impl Release {
    /// The release has notes this check could not get, so a later check should try again.
    pub fn notes_missing(&self) -> bool {
        self.notes_asset.is_some() && self.notes.is_none()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lowercase hex SHA-256.
    pub sha256: String,
}

/// The largest download the updater will accept.
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;

/// The file as served.
#[derive(Deserialize)]
struct Signed {
    payload: String,
    signature: String,
}

/// What `payload` says.
#[derive(Deserialize)]
struct Payload {
    number: u64,
    version: String,
    page: String,
    #[serde(default)]
    windows_x64: Option<ReleaseAsset>,
    /// One app for both kinds of Mac, Apple silicon and Intel. The name is from when it was only for
    /// the first: the apps already installed look for it.
    #[serde(default)]
    macos_arm64: Option<ReleaseAsset>,
    /// What this release and the ones before it brought.
    #[serde(default)]
    notes: Vec<Published>,
}

/// What this build and the ones before it brought: the release tool writes the file before it
/// compiles, so a build that is no release has nothing to tell.
const OWN_NEWS: &str = include_str!("../../../assets/ombra-novita.json");

/// What this build's release and those before it brought.
pub fn own_news() -> Option<ReleaseNotes> {
    news_since(OWN_NEWS, 0, running_number()?)
}

/// What is new to someone who last ran the release `seen`; only this release's when that is not
/// known. `None` when this build is no release or was run before.
pub fn unseen_news(seen: Option<u64>) -> Option<ReleaseNotes> {
    let running = running_number()?;
    news_since(OWN_NEWS, seen.unwrap_or(running.saturating_sub(1)), running)
}

fn news_since(file: &str, after: u64, running: u64) -> Option<ReleaseNotes> {
    let releases: Vec<Published> = serde_json::from_str(file).ok()?;
    ReleaseNotes::of_releases(&releases, after, running)
}

/// The computers this app is released for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Platform {
    Windows,
    Mac,
    Other,
}

const PLATFORM: Platform = if cfg!(all(windows, target_arch = "x86_64")) {
    Platform::Windows
} else if cfg!(target_os = "macos") {
    Platform::Mac
} else {
    Platform::Other
};

/// Whether this build has a feed to ask. Without one nothing is ever checked.
pub fn has_feed() -> bool {
    FEED_URL.is_some_and(|url| !url.is_empty()) && FEED_KEY.is_some() && running_number().is_some()
}

/// Read through `black_box`, so that the number stays in the program as text: the release tool looks
/// for it there before it signs a release that promises it.
pub fn running_number() -> Option<u64> {
    std::hint::black_box(RELEASE_NUMBER)?.parse().ok()
}

/// Blocking: one small GET. Call it from a worker thread.
pub fn check() -> UpdateOutcome {
    let (true, Some(url), Some(key), Some(running)) =
        (has_feed(), FEED_URL, FEED_KEY, running_number())
    else {
        return UpdateOutcome::UpToDate;
    };
    match download::get_within(url, MAX_FEED_BYTES, FEED_TIMEOUT, &|_| {}) {
        Ok(bytes) => read(&bytes, key, running, PLATFORM),
        Err(DownloadError::Status(404)) => {
            UpdateOutcome::Failed(tr!("No release was found.").to_owned())
        }
        Err(error) => UpdateOutcome::Failed(error.to_string()),
    }
}

/// What the feed in `bytes` means for the build numbered `running`.
fn read(bytes: &[u8], key: &str, running: u64, platform: Platform) -> UpdateOutcome {
    let Some(payload) = verified(bytes, key) else {
        return UpdateOutcome::Failed(tr!("The release signature is not valid.").to_owned());
    };
    let Ok(release) = serde_json::from_str::<Payload>(&payload) else {
        return UpdateOutcome::Failed(tr!("The release information is unreadable.").to_owned());
    };
    if release.number <= running {
        return UpdateOutcome::UpToDate;
    }
    let asset = match platform {
        Platform::Windows => release.windows_x64,
        Platform::Mac => release.macos_arm64,
        Platform::Other => None,
    };
    let Some(asset) = asset.filter(usable) else {
        // A release with nothing for this computer is not an update of it.
        return UpdateOutcome::UpToDate;
    };
    let notes = ReleaseNotes::of_releases(&release.notes, running, release.number);
    UpdateOutcome::Available(Release {
        tag: release.number.to_string(),
        version: release.version,
        url: release.page,
        asset: Some(asset),
        manual_only: None,
        notes_asset: None,
        notes: notes.map(Arc::new),
    })
}

fn usable(asset: &ReleaseAsset) -> bool {
    asset.sha256.len() == 64
        && asset
            .sha256
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        && (1..=MAX_ASSET_BYTES).contains(&asset.size)
}

/// The payload, when `key` signed it.
fn verified(bytes: &[u8], key: &str) -> Option<String> {
    let signed: Signed = serde_json::from_slice(bytes).ok()?;
    let key = ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, unhex(key)?);
    key.verify(signed.payload.as_bytes(), &unhex(&signed.signature)?)
        .ok()?;
    Some(signed.payload)
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim().as_bytes();
    if digits.len() % 2 != 0 || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    digits
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::encoding::hex;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn pair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    fn feed(signer: &Ed25519KeyPair, payload: &str) -> Vec<u8> {
        let signature = hex(signer.sign(payload.as_bytes()).as_ref());
        serde_json::to_vec(&serde_json::json!({ "payload": payload, "signature": signature }))
            .unwrap()
    }

    fn payload(number: u64, sha256: &str) -> String {
        serde_json::json!({
            "number": number,
            "version": "2026.12.24",
            "page": "https://github.com/someone/app/releases",
            "windows_x64": {
                "name": "app.zip",
                "url": "https://github.com/someone/app/releases/download/r2/app.zip",
                "size": 10,
                "sha256": sha256,
            },
        })
        .to_string()
    }

    #[test]
    fn a_newer_signed_release_is_offered_and_an_old_or_same_one_is_not() {
        let signer = pair(1);
        let key = hex(signer.public_key().as_ref());
        let good = "ab".repeat(32);
        let newer = feed(&signer, &payload(2, &good));
        let UpdateOutcome::Available(release) = read(&newer, &key, 1, Platform::Windows) else {
            panic!("no update offered");
        };
        assert_eq!((release.tag.as_str(), release.version.as_str()), ("2", "2026.12.24"));
        assert_eq!(release.asset.unwrap().sha256, good);
        for running in [2, 3] {
            assert_eq!(read(&newer, &key, running, Platform::Windows), UpdateOutcome::UpToDate);
        }
        assert_eq!(read(&newer, &key, 1, Platform::Other), UpdateOutcome::UpToDate);
        // Nothing for a Mac in this one; the next has its own file for each.
        assert_eq!(read(&newer, &key, 1, Platform::Mac), UpdateOutcome::UpToDate);
        let both = payload(2, &good).replace("}}", "},\"macos_arm64\":{\"name\":\"mac.zip\",\"url\":\"https://github.com/someone/app/mac.zip\",\"size\":9,\"sha256\":\"SHA\"}}").replace("SHA", &"cd".repeat(32));
        for (platform, name) in [(Platform::Mac, "mac.zip"), (Platform::Windows, "app.zip")] {
            let UpdateOutcome::Available(release) = read(&feed(&signer, &both), &key, 1, platform)
            else {
                panic!("no update offered");
            };
            assert_eq!(release.asset.unwrap().name, name);
        }
        let odd = feed(&signer, &payload(2, "short"));
        assert_eq!(read(&odd, &key, 1, Platform::Windows), UpdateOutcome::UpToDate);
    }

    #[test]
    fn a_release_tells_what_it_brings_since_the_running_one() {
        let signer = pair(1);
        let key = hex(signer.public_key().as_ref());
        let mut told: serde_json::Value =
            serde_json::from_str(&payload(5, &"ab".repeat(32))).unwrap();
        told["notes"] = serde_json::json!([
            { "number": 3, "version": "2026.12.23", "date": "2026-12-23", "fixed": ["Old."] },
            { "number": 5, "version": "2026.12.24", "date": "2026-12-24", "new": ["Newest.", " "] },
            { "number": 4, "version": "2026.12.23-2", "new": ["Middle."] },
        ]);
        let versions = |running| {
            let bytes = feed(&signer, &told.to_string());
            let UpdateOutcome::Available(release) = read(&bytes, &key, running, Platform::Windows)
            else {
                panic!("no update offered");
            };
            let notes = release.notes.expect("notes");
            let groups = notes.groups.iter();
            groups.map(|group| group.version.clone()).collect::<Vec<_>>()
        };
        assert_eq!(versions(3), ["2026.12.24", "2026.12.23-2"]);
        assert_eq!(versions(4), ["2026.12.24"]);

        let file = told["notes"].to_string();
        let news = news_since(&file, 4, 5).expect("news");
        assert_eq!(news.groups.len(), 1);
        assert_eq!(news.groups[0].new.len(), 1, "an empty line is no news");
        assert_eq!(news.groups[0].date, Some((2026, 12, 24)));
        assert_eq!(news_since(&file, 5, 5), None, "seen already");
        assert_eq!(news_since("[]", 0, 5), None);
    }

    #[test]
    fn another_key_or_a_changed_payload_is_refused() {
        let key = hex(pair(1).public_key().as_ref());
        let text = payload(2, &"ab".repeat(32));
        let forged = feed(&pair(2), &text);
        let mut changed: serde_json::Value =
            serde_json::from_slice(&feed(&pair(1), &text)).unwrap();
        changed["payload"] = payload(9, &"cd".repeat(32)).into();
        for bytes in [
            forged,
            serde_json::to_vec(&changed).unwrap(),
            b"<html>".to_vec(),
            br#"{"payload":"{}","signature":"zz"}"#.to_vec(),
        ] {
            assert!(matches!(read(&bytes, &key, 1, Platform::Windows), UpdateOutcome::Failed(_)));
        }
    }

    #[test]
    fn a_build_without_a_feed_asks_nobody() {
        if FEED_URL.is_none() {
            assert!(!has_feed());
            assert_eq!(check(), UpdateOutcome::UpToDate);
        }
    }
}
