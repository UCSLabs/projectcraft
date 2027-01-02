//! `cargo xtask release-key new <folder>` and `cargo xtask release-key check <file>`: the keys of
//! the release signature, which tells a copy of ProjectCraft that an update is the project's own.
//!
//! - `new` makes two ed25519 key pairs (the one in use and the spare), writes each private key as
//!   base64 PKCS#8 into the folder, and prints the two public keys. It never writes over a key,
//!   and on Unix the folder and the files are their owner's only.
//! - `check` reads a private key back, from an offline copy say, and prints its public key.
//!
//! A private key is never printed or put into an error. As MailCraft's.

use std::io::{Read as _, Write as _};
use std::path::Path;

use projectcraft_model::base64;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair as _};

const IN_USE: &str = "projectcraft-release-key-in-use.pkcs8.b64";
const SPARE: &str = "projectcraft-release-key-spare.pkcs8.b64";
/// Most bytes read of a key's file (an ed25519 key is 85 bytes, 116 in base64).
const MAX_KEY_TEXT: u64 = 1024;

pub fn run(args: &[&str]) -> Result<(), String> {
    match args {
        ["new", dir] => {
            let (in_use, spare) = new(Path::new(dir))?;
            println!("Two private keys are in {dir}: {IN_USE} (in use) and {SPARE} (the spare).");
            println!("Keep both offline, in two places, and never share them (docs/releasing.md).");
            println!();
            println!("The public keys, which are not secret:");
            println!("  in use: {in_use}");
            println!("  spare:  {spare}");
            Ok(())
        }
        ["check", file] => {
            println!("{file} is a release key. Its public key: {}", check(Path::new(file))?);
            Ok(())
        }
        _ => Err("usage: cargo xtask release-key new <folder> | check <file>".into()),
    }
}

/// Make the two key pairs, write the private keys into `dir`, and give the public keys in base64.
fn new(dir: &Path) -> Result<(String, String), String> {
    let (a, b) = (dir.join(IN_USE), dir.join(SPARE));
    if a.exists() || b.exists() {
        return Err(format!("{} already has release keys: nothing was written over", dir.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let rng = SystemRandom::new();
    let mut public = Vec::new();
    for path in [&a, &b] {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| "no random bytes for a key".to_string())?;
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| "the new key doesn't read back".to_string())?;
        write_private(path, &base64::encode(pkcs8.as_ref()))?;
        public.push(base64::encode(pair.public_key().as_ref()));
    }
    let spare = public.pop().unwrap_or_default();
    let in_use = public.pop().unwrap_or_default();
    Ok((in_use, spare))
}

/// A private key into a new file that only its owner may read.
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(format!("{text}\n").as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The public key, in base64, of the private key in `file`.
fn check(file: &Path) -> Result<String, String> {
    let said = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut text = String::new();
    std::fs::File::open(file).map_err(said)?.take(MAX_KEY_TEXT).read_to_string(&mut text).map_err(said)?;
    let pair = base64::decode(text.trim()).and_then(|der| Ed25519KeyPair::from_pkcs8(&der).ok());
    let pair = pair.ok_or_else(|| format!("{} isn't a release key as `cargo xtask release-key new` writes it", file.display()))?;
    Ok(base64::encode(pair.public_key().as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("projectcraft-release-key-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn new_keys_read_back_are_never_written_over_and_are_the_owners_only() {
        let dir = scratch("new");
        let (in_use, spare) = new(&dir).unwrap();
        assert_ne!(in_use, spare);
        for (name, public) in [(IN_USE, &in_use), (SPARE, &spare)] {
            assert_eq!(base64::decode(public).unwrap().len(), 32);
            assert_eq!(&check(&dir.join(name)).unwrap(), public);
        }
        // With either one there, nothing is written.
        std::fs::remove_file(dir.join(IN_USE)).unwrap();
        let before = std::fs::read(dir.join(SPARE)).unwrap();
        assert!(new(&dir).unwrap_err().contains("already has release keys"));
        assert!(!dir.join(IN_USE).exists());
        assert_eq!(std::fs::read(dir.join(SPARE)).unwrap(), before);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(dir.join(SPARE)).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_is_no_key_is_refused_without_saying_what_it_holds() {
        let dir = scratch("bad");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("key");
        for bad in ["", "not base64 !!", "c2VjcmV0LXRleHQ=", &"A".repeat(5000)] {
            std::fs::write(&file, bad).unwrap();
            let why = check(&file).unwrap_err();
            assert!(why.contains("isn't a release key") && (bad.is_empty() || !why.contains(bad)), "{why}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
