//! Whether a new version is out: one question to GitHub about the newest stable release of the project.
//!
//! The request says nothing of the owner, the computer, a plan or the version that asks. The answer is
//! hostile: at most 512 KB in ten seconds, no redirects. Of a release only its version, its files and
//! whether its notes name a published security advisory are kept; no text of it is handed on.

use std::time::Duration;

use projectcraft_model::update::{Asset, Release, Version, is_file_name};
use serde_json::Value;

use crate::NetError;
use crate::http::{self, Request, Url};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const API: &str = "https://api.github.com";
/// How long connecting may take, and so may the answer.
const PATIENCE: Duration = Duration::from_secs(5);
/// The answer lists every file of the release, and its notes.
const MAX_ANSWER: u64 = 512 * 1024;
const MAX_ASSETS: usize = 200;

/// The newest stable release, or `None` when there is none. Blocks for ten seconds at most.
pub fn latest() -> Result<Option<Release>, NetError> {
    latest_at(API, REPOSITORY)
}

pub(crate) fn latest_at(api: &str, repository: &str) -> Result<Option<Release>, NetError> {
    let name = repository.strip_prefix("https://github.com/").ok_or(NetError::Address)?;
    let url = Url::parse(&format!("{api}/repos/{name}/releases/latest"))?;
    let headers = [("Accept", "application/vnd.github+json")];
    let reply = http::request(&url, &Request { method: "GET", headers: &headers, body: None, patience: PATIENCE.into(), max_body: MAX_ANSWER })?;
    match reply.status {
        200 => release(&reply.body, repository).map(Some).ok_or(NetError::Garbled),
        404 => Ok(None),
        _ => Err(NetError::Garbled),
    }
}

/// The release in the answer, if it is a stable one of `repository`.
fn release(body: &[u8], repository: &str) -> Option<Release> {
    let json: Value = serde_json::from_slice(body).ok()?;
    let tag = json.get("tag_name")?.as_str()?;
    let version = Version::parse(tag)?;
    if version.is_pre_release() || json.get("prerelease").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    // The tag was read as a version: it holds nothing that could lead elsewhere.
    let page = format!("{repository}/releases/tag/{tag}");
    let security = json.get("body").and_then(Value::as_str).is_some_and(names_an_advisory);
    let list = json.get("assets").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let mut assets: Vec<Asset> = Vec::new();
    for a in list.iter().take(MAX_ASSETS) {
        let text = |key: &str| a.get(key).and_then(Value::as_str);
        let (Some(name), Some(size)) = (text("name").filter(|n| is_file_name(n)), a.get("size").and_then(Value::as_u64)) else { continue };
        // Its own address in this release, and nowhere else.
        let url = format!("{repository}/releases/download/{tag}/{name}");
        if text("browser_download_url") == Some(&url) && assets.iter().all(|a| a.name != name) {
            assets.push(Asset { name: name.to_owned(), size, url });
        }
    }
    Some(Release { version, page, security, assets })
}

/// Whether `notes` name a published advisory: `GHSA-xxxx-xxxx-xxxx` or `RUSTSEC-nnnn-nnnn`.
fn names_an_advisory(notes: &str) -> bool {
    notes.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').any(|word| {
        let parts: Vec<&str> = word.split('-').collect();
        let fours = |rest: &[&str], fine: fn(u8) -> bool| rest.iter().all(|p| p.len() == 4 && p.bytes().all(fine));
        match parts.as_slice() {
            ["GHSA", rest @ ..] => rest.len() == 3 && fours(rest, |b| b.is_ascii_digit() || b.is_ascii_lowercase()),
            ["RUSTSEC", rest @ ..] => rest.len() == 2 && fours(rest, |b| b.is_ascii_digit()),
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeHttp, json_answer};
    use proptest::prelude::*;
    use serde_json::json;

    const REPO: &str = "https://github.com/a/b";

    fn answer(tag: &str) -> Value {
        let file = |name: &str| json!({"name": name, "size": 7, "browser_download_url": format!("{REPO}/releases/download/{tag}/{name}")});
        json!({"tag_name": tag, "prerelease": false, "body": "Fixes GHSA-ab12-cd34-ef56.", "html_url": "https://evil.example/",
            "assets": [file("one.msi"), file("one.msi"), file("../two"), {"name": "three", "size": 1, "browser_download_url": "https://evil.example/three"}]})
    }

    fn ask(status: &str, body: &str) -> (FakeHttp, Result<Option<Release>, NetError>) {
        let fake = FakeHttp::answering(json_answer(status, body));
        let found = latest_at(&fake.url(""), REPO);
        (fake, found)
    }

    #[test]
    fn a_stable_release_is_found_by_a_request_that_says_nothing() {
        let (fake, found) = ask("200 OK", &answer("v0.4.0").to_string());
        let found = found.unwrap().unwrap();
        assert_eq!((found.version.to_string().as_str(), found.security), ("0.4.0", true));
        assert_eq!(found.page, "https://github.com/a/b/releases/tag/v0.4.0");
        assert_eq!(found.assets, [Asset { name: "one.msi".into(), size: 7, url: format!("{REPO}/releases/download/v0.4.0/one.msi") }]);
        let asked = fake.request(0);
        let names: Vec<&str> = asked.lines().skip(1).filter_map(|l| l.split_once(':')).map(|(n, _)| n).collect();
        assert!(asked.starts_with("GET /repos/a/b/releases/latest HTTP/1.1\r\n") && asked.contains("User-Agent: ProjectCraft\r\n"), "{asked}");
        assert_eq!(names, ["Host", "User-Agent", "Connection", "Accept"]);
    }

    #[test]
    fn what_isnt_a_stable_release_is_none() {
        let mut marked = answer("v0.4.0");
        marked["prerelease"] = json!(true);
        let long = json!({"tag_name": "v0.4.0", "prerelease": false, "body": "x".repeat(600_000)}).to_string();
        for body in [&answer("v0.4.0-rc.1").to_string(), &marked.to_string(), &answer("latest").to_string(), "{}", "[", ""] {
            assert!(matches!(ask("200 OK", body).1, Err(NetError::Garbled)), "{body}");
        }
        assert!(matches!(ask("200 OK", &long).1, Err(NetError::TooLong)));
        assert!(matches!(ask("404 Not Found", "{}").1, Ok(None)));
        for status in ["403 Forbidden", "500 Oops", "301 Moved"] {
            assert!(ask(status, &answer("v0.4.0").to_string()).1.is_err());
        }
    }

    #[test]
    fn only_a_published_advisory_makes_it_a_security_fix() {
        for yes in ["GHSA-ab12-cd34-ef56", "see (RUSTSEC-2026-0001)."] {
            assert!(names_an_advisory(yes), "{yes}");
        }
        for no in
            ["", "GHSA", "GHSA-ab12-cd34", "XGHSA-ab12-cd34-ef56", "GHSA-AB12-cd34-ef56", "RUSTSEC-2026-001", "GHSA-ab12-cd34-ef56-x", "security"]
        {
            assert!(!names_an_advisory(no), "{no}");
        }
    }

    /// By hand: `cargo test -p projectcraft-net -- --ignored github`.
    #[test]
    #[ignore = "asks the real GitHub"]
    fn github_has_a_release() {
        let found = latest().unwrap().unwrap();
        assert!(found.version.is_newer_than(&Version::parse("0.1.9").unwrap()) && found.assets.len() > 10, "{found:?}");
    }

    proptest! {
        #[test]
        fn any_answer_is_read_without_a_panic(bytes in proptest::collection::vec(any::<u8>(), 0..200), tag in ".{0,20}", notes in ".{0,60}") {
            let _ = release(&bytes, REPO);
            let _ = release(json!({"tag_name": tag, "prerelease": false, "body": notes, "assets": [1, {"name": tag}]}).to_string().as_bytes(), REPO);
        }
    }
}
