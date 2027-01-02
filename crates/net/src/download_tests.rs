//! Against a stand-in for GitHub on this machine, with keys made here.

use super::*;
use crate::fake::FakeHttp;
use proptest::prelude::*;
use ring::signature::{Ed25519KeyPair, KeyPair as _};

const ENDING: &str = "linux-x86_64.AppImage";
const NAME: &str = "projectcraft-9.0.0-linux-x86_64.AppImage";

fn key() -> Ed25519KeyPair {
    let random = ring::rand::SystemRandom::new();
    Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&random).unwrap().as_ref()).unwrap()
}

fn public(key: &Ed25519KeyPair) -> String {
    base64::encode(key.public_key().as_ref())
}

fn sums_of(name: &str, file: &[u8]) -> Vec<u8> {
    let hex: String = sha256(&mut &file[..]).unwrap().iter().map(|b| format!("{b:02x}")).collect();
    format!("{}  other.zip\n{hex}  {name}\n", "0".repeat(64)).into_bytes()
}

fn sign(key: &Ed25519KeyPair, sums: &[u8]) -> Vec<u8> {
    format!("{}\n", base64::encode(key.sign(sums).as_ref())).into_bytes()
}

fn answer(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

/// A release whose files are `file`, and that list and signature.
fn serve(file: Vec<u8>, sums: Vec<u8>, signature: Vec<u8>) -> (FakeHttp, Release) {
    let size = file.len() as u64;
    let fake = FakeHttp::start(move |_, asked| {
        let path = asked.split(' ').nth(1).unwrap();
        let from = asked.lines().find_map(|l| l.strip_prefix("Range: bytes=")?.strip_suffix('-')?.parse::<usize>().ok());
        match (path, from) {
            ("/SHA256SUMS.txt", _) => answer("200 OK", "", &sums),
            ("/SHA256SUMS.txt.sig", _) => answer("200 OK", "", &signature),
            // As GitHub: elsewhere first.
            (p, _) if p == format!("/{NAME}") => {
                let host = asked.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap();
                answer("302 Found", &format!("Location: http://{host}/there\r\n"), b"")
            }
            ("/there", None) => answer("200 OK", "", &file),
            ("/there", Some(n)) => {
                answer("206 Partial Content", &format!("Content-Range: bytes {n}-{}/{}\r\n", file.len() - 1, file.len()), &file[n..])
            }
            _ => answer("404 Not Found", "", b""),
        }
    });
    let asset = |name: &str, size| Asset { name: name.into(), size, url: fake.url(&format!("/{name}")) };
    let assets = vec![asset(NAME, size), asset(SUMS, 1), asset(SIGNATURE, 1)];
    let release = Release { version: Version::parse("9.0.0").unwrap(), page: String::new(), security: false, assets };
    (fake, release)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("projectcraft-download-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// From this machine, by whoever holds `key`.
fn get_it(release: &Release, dir: &Path, key: &str) -> Result<(), DownloadError> {
    let quick = Duration::from_secs(5).into();
    download_with(release, ENDING, dir, &Reach { allowed: &|u| !u.is_on(&HOSTS), keys: &[key], large: quick, small: quick })
}

#[test]
fn a_signed_file_is_kept_and_holds_when_it_is_read_again() {
    let (key, file, dir) = (key(), b"the next version".repeat(9_000), scratch("signed"));
    let public = public(&key);
    let sums = sums_of(NAME, &file);
    let (fake, release) = serve(file.clone(), sums.clone(), sign(&key, &sums));
    // What an older download left goes; what isn't ours stays.
    fs::write(dir.join("projectcraft-8.0.0-linux-x86_64.AppImage"), "old").unwrap();
    fs::write(dir.join("mine.txt"), "mine").unwrap();
    get_it(&release, &dir, &public).unwrap();
    let held = signed_by(&dir, ENDING, &["", "AAAA", &public]).unwrap();
    assert_eq!((held.version.to_string().as_str(), &held.path, fs::read(&held.path).unwrap() == file), ("9.0.0", &dir.join(NAME), true));
    assert!(!dir.join("projectcraft-8.0.0-linux-x86_64.AppImage").exists() && dir.join("mine.txt").exists());
    drop(held);
    // Not downloaded twice.
    let asked = fake.asked();
    get_it(&release, &dir, &public).unwrap();
    assert_eq!(fake.asked(), asked + 2);
    // Another key, another kind of copy, a file renamed to another version, or one changed since: nothing.
    assert!(signed_by(&dir, ENDING, &RELEASE_KEYS).is_none() && signed_by(&dir, "windows-x64.msi", &[&public]).is_none());
    let renamed = dir.join("projectcraft-9.9.9-linux-x86_64.AppImage");
    fs::copy(dir.join(NAME), &renamed).unwrap();
    assert_eq!(signed_by(&dir, ENDING, &[&public]).unwrap().version.to_string(), "9.0.0");
    fs::write(dir.join(NAME), "changed").unwrap();
    assert!(signed_by(&dir, ENDING, &[&public]).is_none());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_the_project_didnt_sign_is_refused_and_nothing_of_it_is_kept() {
    let (key, file) = (key(), b"not ours".to_vec());
    let public_key = public(&key);
    let sums = sums_of(NAME, &file);
    let twice = [&sums[..], &sums[..]].concat();
    let other = sums_of(NAME, b"another file");
    for (what, sums, signature) in [
        ("a stranger's key", sums.clone(), sign(&super::tests::key(), &sums)),
        ("a list changed since", [&sums[..], b"\n"].concat(), sign(&key, &sums)),
        ("another checksum", other.clone(), sign(&key, &other)),
        ("no checksum for it", sums_of("x.zip", &file), sign(&key, &sums_of("x.zip", &file))),
        ("its name twice", twice.clone(), sign(&key, &twice)),
        ("no signature", sums.clone(), b"hello".to_vec()),
        ("a list too long", vec![b'x'; 100_000], sign(&key, &sums)),
    ] {
        let dir = scratch("refused");
        let (_fake, release) = serve(file.clone(), sums, signature);
        assert_eq!(get_it(&release, &dir, &public_key), Err(Refused), "{what}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "{what}");
        fs::remove_dir_all(dir).unwrap();
    }
    let dir = scratch("refused");
    let (_fake, mut release) = serve(file, sums.clone(), sign(&key, &sums));
    // Larger than the release says, no such file, no signature in the release, and too large.
    for (size, drop_from) in [(3, 3), (8, 0), (8, 2), (MAX_DOWNLOAD + 1, 3)] {
        let mut r = release.clone();
        r.assets[0].size = size;
        r.assets.truncate(drop_from);
        assert_eq!(get_it(&r, &dir, &public_key), Err(Refused), "{size} {drop_from}");
    }
    // No other host: here, none but GitHub's are let through.
    release.assets[1].url = "https://github.com.evil.example/SHA256SUMS.txt".into();
    assert_eq!(download(&release, ENDING, &dir), Err(Refused));
    let on = |url: &str| Url::parse(url).unwrap().is_on(&HOSTS);
    assert!(on("https://github.com/a") && on("https://release-assets.githubusercontent.com/a"));
    assert!(!on("https://github.com:444/a") && !on("https://xgithub.com/a") && !on("http://localhost/a"));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_download_cut_off_goes_on_where_it_stopped() {
    let (key, file, dir) = (key(), (0..200_000u32).map(|i| i as u8).collect::<Vec<u8>>(), scratch("range"));
    let sums = sums_of(NAME, &file);
    let (fake, release) = serve(file.clone(), sums.clone(), sign(&key, &sums));
    let part = dir.join(format!("{NAME}.part"));
    fs::write(&part, &file[..150_000]).unwrap();
    get_it(&release, &dir, &public(&key)).unwrap();
    assert!(fake.request(3).contains("Range: bytes=150000-\r\n") && fs::read(dir.join(NAME)).unwrap() == file && !part.exists());
    // What was there is of another file: refused, and the next try starts over.
    fs::remove_file(dir.join(NAME)).unwrap();
    fs::write(&part, vec![7; 1_000]).unwrap();
    assert_eq!(get_it(&release, &dir, &public(&key)), Err(Refused));
    get_it(&release, &dir, &public(&key)).unwrap();
    // A server that sends the whole file again is asked from the start.
    fs::remove_file(dir.join(NAME)).unwrap();
    fs::write(&part, &file[..10]).unwrap();
    let whole = file.clone();
    let plain = FakeHttp::answering(answer("200 OK", "", &whole));
    let asset = Asset { url: plain.url("/"), ..release.assets[0].clone() };
    let quick = Duration::from_secs(5).into();
    large(&asset, &part, &Reach { allowed: &|_| true, keys: &[], large: quick, small: quick }).unwrap();
    assert!(fs::read(&part).unwrap() == file && plain.asked() == 2);
    // One that is down leaves what came.
    fs::write(&part, &file[..10]).unwrap();
    let down = FakeHttp::answering(answer("503 Busy", "", b"wait"));
    let asset = Asset { url: down.url("/"), ..asset };
    assert!(large(&asset, &part, &Reach { allowed: &|_| true, keys: &[], large: quick, small: quick }).is_err());
    assert_eq!(fs::read(&part).unwrap(), &file[..10]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_build_carries_two_different_keys() {
    let keys: Vec<Vec<u8>> = RELEASE_KEYS.iter().map(|k| base64::decode(k).unwrap()).collect();
    assert!(keys.iter().all(|k| k.len() == 32) && keys[0] != keys[1]);
}

proptest! {
    #[test]
    fn any_list_and_signature_are_read_without_a_panic(sums in proptest::collection::vec(any::<u8>(), 0..300), signature in ".{0,100}", hex in ".{60,66}") {
        prop_assert!(digest(&sums, signature.as_bytes(), &RELEASE_KEYS, NAME).is_none());
        let _ = unhex(&hex);
    }
}
