//! The control channel: an assistant works on the plan open in a window. The window, started with
//! `--control=PORT`, listens on this computer only ([`listen`]); `projectcraft-cli mcp --connect
//! PORT` ([`connect`]) carries the assistant's messages to it. The window answers them itself, with
//! what its owner allowed it.
//!
//! Before anything else each side proves that it has the key the window wrote to a file only its
//! owner can read. The key itself is never sent: each sends a new random challenge, and answers the
//! other's with an HMAC of both, so neither another program on the port nor another user learns
//! anything of use.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ring::rand::SecureRandom;
use ring::{hmac, rand};

use crate::server::{MAX_LINE, skip_line};

const HELLO: &str = "projectcraft-control 1";
/// Bytes of the key, and of a challenge.
const LEN: usize = 32;
/// How long the other side has to prove itself.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long a bridge let in may stop in the middle of a message, or not take an answer, before it is
/// let go for the next.
const STALLED: Duration = Duration::from_secs(30);

type Bytes = [u8; LEN];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Bytes> {
    let text = text.trim();
    if text.len() != 2 * LEN || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; LEN];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

fn random() -> Result<Bytes, String> {
    let mut out = [0; LEN];
    rand::SystemRandom::new().fill(&mut out).map_err(|_| "the system gave no random numbers")?;
    Ok(out)
}

/// The file with the key of the window on `port`.
pub fn key_file(settings: &Path, port: u16) -> PathBuf {
    settings.join(format!("control-key-{port}"))
}

/// What a side signs: which it is, so that one's proof is no use as the other's, and both challenges.
fn words(side: &str, theirs: &Bytes, ours: &Bytes) -> Vec<u8> {
    [side.as_bytes(), theirs, ours].concat()
}

fn say(mut to: &TcpStream, line: &str) -> Result<(), String> {
    writeln!(to, "{line}").map_err(|e| e.to_string())
}

/// A short line of the opening, all of it by `until`, however slowly it comes.
fn hear(from: &mut BufReader<TcpStream>, until: Instant) -> Result<String, String> {
    let mut line = Vec::new();
    while line.last() != Some(&b'\n') && line.len() < 200 {
        let left = until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or("no answer in time")?;
        from.get_ref().set_read_timeout(Some(left)).map_err(|e| e.to_string())?;
        if from.by_ref().take(1).read_to_end(&mut line).map_err(|_| "no answer")? == 0 {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&line).trim_end().to_owned())
}

/// Writes the key where only the owner can read it, or not at all.
fn keep_key(file: &Path, key: &Bytes) -> Result<(), String> {
    let said = |e: std::io::Error| format!("{}: {e}", file.display());
    // Written anew: a file someone else put there would lend it their permissions.
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(said(e)),
        _ => {}
    }
    projectcraft_engine::write_private(file, hex(key).as_bytes()).map_err(said)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(file).map_err(said)?.permissions().mode() & 0o077 != 0 {
            let _ = std::fs::remove_file(file);
            return Err(format!("{}: others can read it, so no key is kept there", file.display()));
        }
    }
    Ok(())
}

/// The window's side. `bridge` is who connects, `window` the one listening.
fn admit(stream: &TcpStream, key: &hmac::Key) -> Result<BufReader<TcpStream>, String> {
    let until = Instant::now() + PATIENCE;
    let mut from = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let first = hear(&mut from, until)?;
    let theirs = first.strip_prefix(HELLO).and_then(from_hex).ok_or("not a bridge")?;
    let ours = random()?;
    say(stream, &format!("{} {}", hex(&ours), hex(hmac::sign(key, &words("window", &theirs, &ours)).as_ref())))?;
    let proof = from_hex(&hear(&mut from, until)?).ok_or("no proof")?;
    hmac::verify(key, &words("bridge", &theirs, &ours), &proof).map_err(|_| "the wrong key")?;
    stream.set_read_timeout(None).map_err(|e| e.to_string())?;
    Ok(from)
}

/// A message of an assistant, waiting for the window.
pub struct Asked {
    pub line: Vec<u8>,
    /// Where the answer goes; an empty one says there is none.
    pub answer: Sender<String>,
}

/// Listens on this computer's own `port` (0: any free one) for as long as the program runs, one
/// assistant at a time, with a new key in `settings`. `wake` is called when a message waits.
pub fn listen(port: u16, settings: &Path, wake: impl Fn() + Send + 'static) -> Result<(u16, Receiver<Asked>), String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|e| format!("port {port}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let key = random()?;
    projectcraft_engine::create_private_dir_all(settings).map_err(|e| e.to_string())?;
    let file = key_file(settings, port);
    keep_key(&file, &key)?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, &key);
    let (to, asked) = channel();
    let work = move || {
        for stream in listener.incoming().flatten() {
            // One that isn't a bridge, or goes away, is let go; the next is served.
            let _ = admit(&stream, &key).and_then(|from| carry(&stream, from, &to, &wake));
        }
    };
    std::thread::Builder::new().name("control".into()).spawn(work).map_err(|e| e.to_string())?;
    Ok((port, asked))
}

fn carry(stream: &TcpStream, mut from: BufReader<TcpStream>, to: &Sender<Asked>, wake: &impl Fn()) -> Result<(), String> {
    let most = u64::try_from(MAX_LINE).unwrap_or(u64::MAX).saturating_add(1);
    stream.set_write_timeout(Some(STALLED)).map_err(|e| e.to_string())?;
    loop {
        let mut line = Vec::new();
        // The next message may be long in coming, but not the rest of one once it has begun.
        stream.set_read_timeout(None).map_err(|e| e.to_string())?;
        from.fill_buf().map_err(|e| e.to_string())?;
        stream.set_read_timeout(Some(STALLED)).map_err(|e| e.to_string())?;
        if from.by_ref().take(most).read_until(b'\n', &mut line).map_err(|e| e.to_string())? == 0 {
            return Ok(());
        }
        if line.len() > MAX_LINE && line.last() != Some(&b'\n') {
            // Its beginning is kept, and answered as too long.
            skip_line(&mut from).map_err(|e| e.to_string())?;
        }
        let (answer, answered) = channel();
        to.send(Asked { line, answer }).map_err(|_| "the window is gone")?;
        wake();
        let text = answered.recv().map_err(|_| "the window is gone")?;
        if !text.is_empty() {
            say(stream, &text)?;
        }
    }
}

/// Carries the messages of `input` to the window on `port`, and its answers to `output`, until
/// either ends.
pub fn connect(port: u16, settings: &Path, input: impl Read + Send + 'static, mut output: impl Write) -> Result<(), String> {
    let gone = |_| format!("there is no window on port {port}: start one with `projectcraft --control={port}`");
    let mut key = String::new();
    std::fs::File::open(key_file(settings, port)).and_then(|f| f.take(200).read_to_string(&mut key)).map_err(gone)?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, &from_hex(&key).ok_or("the window's key can't be read")?);
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(gone)?;
    let mut from = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let ours = random()?;
    say(&stream, &format!("{HELLO} {}", hex(&ours)))?;
    let answer = hear(&mut from, Instant::now() + PATIENCE)?;
    let (theirs, proof) = answer.split_once(' ').and_then(|(a, b)| Some((from_hex(a)?, from_hex(b)?))).ok_or("busy, or not ProjectCraft")?;
    hmac::verify(&key, &words("window", &ours, &theirs), &proof).map_err(|_| "what listens there isn't the window that wrote the key")?;
    say(&stream, &hex(hmac::sign(&key, &words("bridge", &ours, &theirs)).as_ref()))?;
    stream.set_read_timeout(None).map_err(|e| e.to_string())?;
    let mut to = stream.try_clone().map_err(|e| e.to_string())?;
    let send = move || {
        let mut input = input;
        let _ = std::io::copy(&mut input, &mut to);
        // The assistant is done: the window hears the end, and the last answers still come.
        let _ = to.shutdown(std::net::Shutdown::Write);
    };
    std::thread::Builder::new().name("bridge".into()).spawn(send).map_err(|e| e.to_string())?;
    // Answers go out as they come: a line at a time.
    let mut line = Vec::new();
    while from.read_until(b'\n', &mut line).map_err(|e| e.to_string())? > 0 {
        output.write_all(&line).and_then(|()| output.flush()).map_err(|e| e.to_string())?;
        line.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{Plan, Policy, Server};

    fn settings(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("projectcraft-control-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A window that answers what it is asked, as the desktop app does.
    fn window(dir: &Path) -> u16 {
        let (port, asked) = listen(0, dir, || {}).unwrap();
        std::thread::spawn(move || {
            let (mut s, mut session) = (Server::new(Plan::in_window(Policy::default())), projectcraft_engine::sample());
            for a in asked {
                let _ = a.answer.send(s.lent(&mut session, 0, &a.line));
            }
        });
        port
    }

    #[test]
    fn messages_reach_the_window_and_its_answers_come_back() {
        let dir = settings("carry");
        let port = window(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(key_file(&dir, port)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Twice: when one assistant has gone, the next is served.
        for _ in 0..2 {
            let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "get_project"}});
            let lines = format!(
                "{}\n{}\n{}\n{call}\n",
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                "x".repeat(MAX_LINE + 9),
                json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})
            );
            let mut out = Vec::new();
            connect(port, &dir, std::io::Cursor::new(lines.into_bytes()), &mut out).unwrap();
            let answers: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            assert_eq!(answers.len(), 3);
            assert!(answers[0]["error"].is_object() && answers[1]["id"] == 1);
            assert!(answers[2]["result"]["content"][0]["text"].as_str().unwrap().contains("Office move"));
        }
    }

    /// A byte now and then doesn't hold the door for longer than anyone is given.
    #[test]
    fn a_slow_opening_is_cut_off() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut slow = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        std::thread::spawn(move || {
            while slow.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(20))
            }
        });
        let start = Instant::now();
        assert!(hear(&mut BufReader::new(stream), start + Duration::from_millis(200)).is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[cfg(unix)]
    #[test]
    fn a_key_file_left_open_to_others_is_not_kept_so() {
        use std::os::unix::fs::PermissionsExt;
        let dir = settings("mode");
        std::fs::create_dir_all(&dir).unwrap();
        let file = key_file(&dir, 1);
        std::fs::write(&file, "x").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
        keep_key(&file, &[1; LEN]).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn without_the_key_there_is_no_way_in() {
        let dir = settings("key");
        let port = window(&dir);
        let file = key_file(&dir, port);
        let key = std::fs::read(&file).unwrap();
        // Another key, of a window that was there before.
        std::fs::write(&file, hex(&[7; LEN])).unwrap();
        let nothing = std::io::empty;
        assert!(connect(port, &dir, nothing(), Vec::new()).unwrap_err().contains("isn't the window"));
        std::fs::remove_file(&file).unwrap();
        assert!(connect(port, &dir, nothing(), Vec::new()).unwrap_err().contains("no window"));
        // A web page or anything else that talks first, and a bridge that can't prove itself or
        // sends the window's own proof back, hear nothing of the plan.
        let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        for (first, then) in [
            ("POST / HTTP/1.1".to_owned(), None),
            (format!("{HELLO} {}", hex(&[1; LEN])), Some("0".repeat(64))),
            (format!("{HELLO} {}", hex(&[1; LEN])), None),
        ] {
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            say(&stream, &first).unwrap();
            let mut from = BufReader::new(stream.try_clone().unwrap());
            if first.starts_with(HELLO) {
                let theirs = hear(&mut from, Instant::now() + PATIENCE).unwrap();
                say(&stream, &then.unwrap_or_else(|| theirs.split(' ').next_back().unwrap().to_owned())).unwrap();
            }
            let _ = say(&stream, &ping.to_string());
            let mut rest = String::new();
            let _ = from.read_to_string(&mut rest);
            assert_eq!(rest, "", "{first}");
        }
        std::fs::write(&file, key).unwrap();
        connect(port, &dir, nothing(), Vec::new()).unwrap();
    }
}
