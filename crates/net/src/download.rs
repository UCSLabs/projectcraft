//! Downloading a new version, and making sure that it is the project's own. Nothing is installed here.
//!
//! A release is believed only by its signature: `SHA256SUMS.txt.sig` is an ed25519 signature over
//! `SHA256SUMS.txt` by one of [`RELEASE_KEYS`]. This copy's file is taken only when its SHA-256 is the one that
//! list gives for its name, and its name says a version newer than the one running. The list and the signature
//! are kept beside it, so that all of it is checked again from the disk just before it is installed ([`signed`]).
//! Everything else is refused, and what came of it deleted.
//!
//! Every address on the way, redirects too, must be HTTPS to one of GitHub's hosts for releases.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use projectcraft_model::base64;
use projectcraft_model::update::{Asset, Release, Version, is_file_name};
use ring::signature::{ED25519, UnparsedPublicKey};

use crate::NetError;
use crate::http::{self, Head, Patience, Request, Url};

/// The public keys of the release signature: the one in use, and the spare, whose private half is offline until
/// the first is lost or stolen (docs/releasing.md).
pub const RELEASE_KEYS: [&str; 2] = ["le4qVEV5uKXoot38WZV4+s3gGlcgPIC/s4bbfFqJh5Q=", "EOlG8CKXyY3JGKY1A9RADIvxwz3AZoQ4jgoFuFCOMP0="];
const SUMS: &str = "SHA256SUMS.txt";
const SIGNATURE: &str = "SHA256SUMS.txt.sig";
const HOSTS: [&str; 3] = ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
const MAX_DOWNLOAD: u64 = 400 * 1024 * 1024;
const MAX_SMALL: u64 = 64 * 1024;
const MAX_LINES: usize = 1_000;
const MAX_REDIRECTS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DownloadError {
    /// It isn't the project's, or not what the signed list says.
    #[error("it isn't a file the project signed")]
    Refused,
    /// What came is kept, and carried on from the next time.
    #[error("{0}")]
    Failed(#[from] NetError),
}
use DownloadError::Refused;

/// A file whose signature, checksum and name hold, open since it was checked.
#[derive(Debug)]
pub struct Signed {
    pub version: Version,
    pub path: PathBuf,
    pub sha256: [u8; 32],
    /// On Windows nobody can change or replace the file while this is open.
    pub file: File,
}

/// Where and how files may be downloaded from, and by whom they must be signed.
struct Reach<'a> {
    allowed: &'a dyn Fn(&Url) -> bool,
    keys: &'a [&'a str],
    large: Patience,
    small: Patience,
}

fn github() -> Reach<'static> {
    let small = Patience { connect: Duration::from_secs(10), idle: Duration::from_secs(10), total: Duration::from_secs(20) };
    let large = Patience { idle: Duration::from_secs(30), total: Duration::from_secs(3_600), ..small };
    Reach { allowed: &|url| url.is_on(&HOSTS), keys: &RELEASE_KEYS, large, small }
}

/// Downloads `release`'s file whose name ends in `ending` into `dir`, a folder for that alone, carried on where an
/// earlier try stopped. Blocks for as long as it takes.
pub fn download(release: &Release, ending: &str, dir: &Path) -> Result<(), DownloadError> {
    download_with(release, ending, dir, &github())
}

fn download_with(release: &Release, ending: &str, dir: &Path, reach: &Reach<'_>) -> Result<(), DownloadError> {
    let name = release.version.file_name(ending);
    let file_of = |wanted: &str| release.assets.iter().find(|a| a.name == wanted).ok_or(Refused);
    let (asset, sums, signature) = (file_of(&name)?, file_of(SUMS)?, file_of(SIGNATURE)?);
    if asset.size == 0 || asset.size > MAX_DOWNLOAD {
        return Err(Refused);
    }
    let (sums, signature) = (small(sums, reach)?, small(signature, reach)?);
    let expected = digest(&sums, &signature, reach.keys, &name).ok_or(Refused)?;
    let disk = |_| DownloadError::Failed(NetError::Disk);
    let (done, part) = (dir.join(&name), dir.join(format!("{name}.part")));
    tidy(dir, &[&done, &part]);
    if !(is_plain(&done) && open(&done).ok().and_then(|mut f| sha256(&mut f)) == Some(expected)) {
        if let Err(e) = large(asset, &part, reach) {
            if e == Refused {
                let _ = fs::remove_file(&part);
            }
            return Err(e);
        }
        if open(&part).ok().and_then(|mut f| sha256(&mut f)) != Some(expected) {
            let _ = fs::remove_file(&part);
            return Err(Refused);
        }
        fs::rename(&part, &done).map_err(disk)?;
    }
    // Last: without them there is nothing to install.
    fs::write(dir.join(SUMS), &sums).map_err(disk)?;
    fs::write(dir.join(SIGNATURE), &signature).map_err(disk)
}

/// The newest file in `dir` for a copy whose files end in `ending` that the project signed, checked now.
pub fn signed(dir: &Path, ending: &str) -> Option<Signed> {
    signed_by(dir, ending, &RELEASE_KEYS)
}

fn signed_by(dir: &Path, ending: &str, keys: &[&str]) -> Option<Signed> {
    let small = |name: &str| {
        let mut bytes = Vec::new();
        open(&dir.join(name)).ok()?.take(MAX_SMALL).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    };
    let (sums, signature) = (small(SUMS)?, small(SIGNATURE)?);
    let mut found: Option<Signed> = None;
    for entry in fs::read_dir(dir).ok()?.flatten().take(MAX_LINES) {
        let (name, path) = (entry.file_name(), entry.path());
        let Some((name, version)) = name.to_str().and_then(|n| Some((n, Version::of_file(n, ending)?))) else { continue };
        if !is_plain(&path) || found.as_ref().is_some_and(|f| !version.is_newer_than(&f.version)) {
            continue;
        }
        let (Some(expected), Ok(mut file)) = (digest(&sums, &signature, keys, name), open(&path)) else { continue };
        if sha256(&mut file) == Some(expected) {
            found = Some(Signed { version, path, sha256: expected, file });
        }
    }
    found
}

/// What the list gives for `name`, if one of `keys` signed it.
fn digest(sums: &[u8], signature: &[u8], keys: &[&str], name: &str) -> Option<[u8; 32]> {
    let signature = base64::decode(std::str::from_utf8(signature).ok()?.trim())?;
    let by = |key: &&str| base64::decode(key).is_some_and(|k| k.len() == 32 && UnparsedPublicKey::new(&ED25519, k).verify(sums, &signature).is_ok());
    if !keys.iter().any(by) {
        return None;
    }
    // As `sha256sum` writes it. A name that comes twice has none.
    let mut of_name = std::str::from_utf8(sums).ok()?.lines().take(MAX_LINES).filter_map(|l| {
        let (hex, rest) = l.split_once(' ')?;
        (rest.strip_prefix([' ', '*'])? == name).then(|| unhex(hex))
    });
    let (first, second) = (of_name.next(), of_name.next());
    first.flatten().filter(|_| second.is_none() && is_file_name(name))
}

/// 64 hex digits as 32 bytes.
fn unhex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..32).map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    bytes?.try_into().ok()
}

/// The SHA-256 of what is left to read.
pub fn sha256(from: &mut dyn Read) -> Option<[u8; 32]> {
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    let mut some = vec![0; 64 * 1024];
    loop {
        match from.read(&mut some) {
            Ok(0) => return context.finish().as_ref().try_into().ok(),
            Ok(n) => context.update(some.get(..n)?),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// For reading; on Windows nobody else may change or remove it meanwhile.
fn open(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.share_mode(1); // FILE_SHARE_READ
    }
    options.open(path)
}

/// A file, and not a link to one.
fn is_plain(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// Deletes the files of other downloads.
fn tidy(dir: &Path, keep: &[&PathBuf]) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten().take(MAX_LINES) {
        let (name, path) = (entry.file_name(), entry.path());
        if !keep.contains(&&path) && name.to_str().is_some_and(|n| n.starts_with("projectcraft-") || n == SUMS || n == SIGNATURE) {
            let _ = fs::remove_file(path);
        }
    }
}

fn allowed(text: &str, reach: &Reach<'_>) -> Result<Url, DownloadError> {
    Url::parse(text).ok().filter(|u| (reach.allowed)(u)).ok_or(Refused)
}

/// A GET that follows redirects, to allowed addresses alone.
fn get(asset: &Asset, from: u64, patience: Patience, most: u64, reach: &Reach<'_>, sink: &mut dyn Write) -> Result<Head, DownloadError> {
    let mut url = allowed(&asset.url, reach)?;
    let range = format!("bytes={from}-");
    let mut headers = vec![("Accept", "application/octet-stream")];
    if from > 0 {
        headers.push(("Range", &range));
    }
    let request = Request { method: "GET", headers: &headers, body: None, patience, max_body: most };
    for _ in 0..=MAX_REDIRECTS {
        let head =
            http::stream(&url, &request, &|h| carries_on(h, from), sink).map_err(|e| if e == NetError::TooLong { Refused } else { e.into() })?;
        match (head.status, &head.location) {
            (301 | 302 | 303 | 307 | 308, Some(to)) => url = allowed(to, reach)?,
            _ => return Ok(head),
        }
    }
    Err(NetError::Garbled.into())
}

/// Whether the body is what was asked for: the whole file, or the rest of it from `from`.
fn carries_on(head: &Head, from: u64) -> bool {
    match head.status {
        200 => from == 0,
        206 => {
            from > 0 && head.content_range.as_deref().is_some_and(|r| r.strip_prefix("bytes ").is_some_and(|r| r.starts_with(&format!("{from}-"))))
        }
        _ => false,
    }
}

fn small(asset: &Asset, reach: &Reach<'_>) -> Result<Vec<u8>, DownloadError> {
    let mut bytes = Vec::new();
    let head = get(asset, 0, reach.small, MAX_SMALL, reach, &mut bytes)?;
    if carries_on(&head, 0) { Ok(bytes) } else { Err(NetError::Garbled.into()) }
}

/// The file into `part`: what is missing of it, or all of it where the server won't carry on.
fn large(asset: &Asset, part: &Path, reach: &Reach<'_>) -> Result<(), DownloadError> {
    let disk = |_| DownloadError::Failed(NetError::Disk);
    let mut have = fs::symlink_metadata(part).map_or(0, |m| if m.is_file() { m.len() } else { u64::MAX });
    for _ in 0..2 {
        if have == asset.size {
            return Ok(());
        }
        // Too long, or a link: never written through.
        if have > asset.size {
            fs::remove_file(part).map_err(disk)?;
            have = 0;
        }
        let mut sink = BufWriter::new(OpenOptions::new().create(true).append(true).open(part).map_err(disk)?);
        let got = get(asset, have, reach.large, asset.size - have, reach, &mut sink);
        sink.flush().map_err(disk)?;
        drop(sink);
        let head = got?;
        if carries_on(&head, have) {
            return Ok(());
        }
        // Only where it won't go on from there: from the start.
        if have == 0 || !matches!(head.status, 200 | 206 | 416) {
            break;
        }
        have = u64::MAX;
    }
    Err(NetError::Garbled.into())
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
