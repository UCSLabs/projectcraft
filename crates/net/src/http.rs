//! The little of HTTP needed here: one request on a connection of its own, and its answer read within
//! limits. Only `https://` is spoken; `http://` is for a server on this machine (the tests). Redirects
//! aren't followed, and a request says nothing of this machine.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::NetError;

const USER_AGENT: &str = "ProjectCraft";
const MAX_URL: usize = 2_000;
/// Most bytes and lines of an answer's status line and headers.
const MAX_HEAD: u64 = 48 * 1024;
const MAX_HEAD_LINES: usize = 200;
/// Most addresses of one name that are tried.
const MAX_ADDRESSES: usize = 8;
/// Most answers that only say to wait for the real one (100 to 199).
const MAX_INTERIM: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Url {
    /// Without the brackets of an IPv6 address.
    host: String,
    port: u16,
    secure: bool,
    /// The path and the query.
    path: String,
}

fn is_this_machine(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl Url {
    /// Reads `https://host[:port][/path]`; `http://` only for this machine. Anything else is refused.
    pub(crate) fn parse(text: &str) -> Result<Url, NetError> {
        if text.len() > MAX_URL || !text.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(NetError::Address);
        }
        let (scheme, rest) = text.split_once("://").ok_or(NetError::Address)?;
        let secure = scheme.eq_ignore_ascii_case("https");
        let (authority, path) = rest.split_at_checked(rest.find(['/', '?', '#']).unwrap_or(rest.len())).ok_or(NetError::Address)?;
        // No user name and no fragment.
        if (!secure && !scheme.eq_ignore_ascii_case("http")) || authority.contains('@') || path.contains('#') {
            return Err(NetError::Address);
        }
        let (host, port) = match authority.strip_prefix('[') {
            Some(v6) => {
                let (host, port) = v6.split_once(']').ok_or(NetError::Address)?;
                host.parse::<std::net::Ipv6Addr>().map_err(|_| NetError::Address)?;
                (host, if port.is_empty() { None } else { Some(port.strip_prefix(':').ok_or(NetError::Address)?) })
            }
            None => authority.split_once(':').map_or((authority, None), |(host, port)| (host, Some(port))),
        };
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':');
        if host.is_empty() || host.len() > 253 || !host.bytes().all(plain) || (!secure && !is_this_machine(host)) {
            return Err(NetError::Address);
        }
        let port = match port {
            Some(port) => port.parse::<u16>().ok().filter(|p| *p != 0).ok_or(NetError::Address)?,
            None if secure => 443,
            None => 80,
        };
        let path = if path.starts_with('/') { path.to_owned() } else { format!("/{path}") };
        Ok(Url { host: host.to_owned(), port, secure, path })
    }

    /// As the `Host` header says it.
    fn authority(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == if self.secure { 443 } else { 80 } { host } else { format!("{host}:{}", self.port) }
    }
}

pub(crate) struct Request<'a> {
    pub(crate) method: &'static str,
    pub(crate) headers: &'a [(&'static str, &'a str)],
    pub(crate) body: Option<&'a [u8]>,
    /// How long connecting may take, and as long again for everything after it.
    pub(crate) patience: Duration,
    pub(crate) max_body: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

/// A connection on which every wait ends by `until`, however slowly the bytes come.
struct Timed {
    tcp: TcpStream,
    until: Instant,
}

impl Timed {
    fn left(&self) -> std::io::Result<Option<Duration>> {
        let left = self.until.saturating_duration_since(Instant::now());
        // No time at all would mean "wait for ever".
        if left.is_zero() { Err(ErrorKind::TimedOut.into()) } else { Ok(Some(left)) }
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.tcp.set_read_timeout(self.left()?)?;
        self.tcp.read(buf)
    }
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.tcp.set_write_timeout(self.left()?)?;
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

enum Stream {
    /// To this machine alone.
    Plain(Timed),
    Tls(Box<StreamOwned<ClientConnection, Timed>>),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            Stream::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// The system's own certificate check; there is no second list of authorities to fall back on.
fn tls() -> Result<Arc<ClientConfig>, NetError> {
    static TLS: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(config) = TLS.get() {
        return Ok(config.clone());
    }
    // The other one is C; `ring` is what the program has, as MailCraft.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = rustls_platform_verifier::Verifier::new(provider.clone()).map_err(|_| NetError::Unreachable)?;
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| NetError::Unreachable)?
        // "Dangerous" only in rustls's naming: the verifier is the system's.
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TLS.get_or_init(|| Arc::new(config)).clone())
}

/// A connection, secure unless it is to this machine, made within `patience`; then as long again to use it.
fn connect(url: &Url, patience: Duration) -> Result<Stream, NetError> {
    let until = Instant::now() + patience;
    let found = (url.host.as_str(), url.port).to_socket_addrs().map_err(|_| NetError::Unreachable)?;
    let addresses: Vec<SocketAddr> = found.filter(|a| url.secure || a.ip().is_loopback()).take(MAX_ADDRESSES).collect();
    let mut tcp = None;
    for (i, address) in addresses.iter().enumerate() {
        // One that never answers leaves time for the others.
        let share = until.saturating_duration_since(Instant::now()) / u32::try_from(addresses.len().saturating_sub(i)).unwrap_or(1).max(1);
        if share.is_zero() {
            break;
        }
        tcp = TcpStream::connect_timeout(address, share).ok();
        if tcp.is_some() {
            break;
        }
    }
    let tcp = tcp.ok_or(NetError::Unreachable)?;
    let _ = tcp.set_nodelay(true);
    let mut timed = Timed { tcp, until };
    if !url.secure {
        timed.until = Instant::now() + patience;
        return Ok(Stream::Plain(timed));
    }
    let name = ServerName::try_from(url.host.clone()).map_err(|_| NetError::Address)?;
    let mut connection = ClientConnection::new(tls()?, name).map_err(|_| NetError::Unreachable)?;
    // Before anything of the request goes.
    while connection.is_handshaking() {
        connection.complete_io(&mut timed).map_err(|_| NetError::Unreachable)?;
    }
    timed.until = Instant::now() + patience;
    Ok(Stream::Tls(Box::new(StreamOwned::new(connection, timed))))
}

fn lost(e: std::io::Error) -> NetError {
    match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => NetError::TooSlow,
        _ => NetError::Garbled,
    }
}

pub(crate) fn request(url: &Url, request: &Request<'_>) -> Result<Reply, NetError> {
    let mut stream = connect(url, request.patience)?;
    let mut head =
        format!("{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {USER_AGENT}\r\nConnection: close\r\n", request.method, url.path, url.authority());
    for (name, value) in request.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(body) = request.body {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).map_err(lost)?;
    stream.write_all(request.body.unwrap_or_default()).map_err(lost)?;
    stream.flush().map_err(lost)?;
    read_reply(&mut BufReader::new(stream), request.max_body)
}

/// A line without its end, of what is left of `most` bytes.
fn line(from: &mut impl BufRead, most: &mut u64) -> Result<String, NetError> {
    let mut bytes = Vec::new();
    let read = from.take(*most).read_until(b'\n', &mut bytes).map_err(lost)?;
    *most = most.saturating_sub(read as u64);
    if bytes.pop() != Some(b'\n') {
        return Err(if *most == 0 { NetError::TooLong } else { NetError::Garbled });
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    String::from_utf8(bytes).map_err(|_| NetError::Garbled)
}

/// Where an answer's body ends.
enum Ends {
    After(u64),
    Chunked,
    WithTheConnection,
}

fn read_head(from: &mut impl BufRead) -> Result<(u16, Ends), NetError> {
    let mut most = MAX_HEAD;
    let first = line(from, &mut most)?;
    let (version, rest) = first.split_once(' ').ok_or(NetError::Garbled)?;
    let code = rest.split(' ').next().filter(|c| c.len() == 3 && c.bytes().all(|b| b.is_ascii_digit()));
    let status = code.and_then(|c| c.parse().ok()).filter(|_| version.starts_with("HTTP/1.")).ok_or(NetError::Garbled)?;
    let (mut length, mut chunked) = (None, false);
    for _ in 0..MAX_HEAD_LINES {
        let text = line(from, &mut most)?;
        if text.is_empty() {
            let ends = match length {
                _ if chunked => Ends::Chunked,
                Some(n) => Ends::After(n),
                None => Ends::WithTheConnection,
            };
            return Ok((status, ends));
        }
        let (name, value) = text.split_once(':').ok_or(NetError::Garbled)?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            let n = value.parse::<u64>().map_err(|_| NetError::Garbled)?;
            // Two that differ: nobody can say where it ends.
            if length.replace(n).is_some_and(|before| before != n) {
                return Err(NetError::Garbled);
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            // No other way was asked for.
            if !value.eq_ignore_ascii_case("chunked") {
                return Err(NetError::Garbled);
            }
            chunked = true;
        }
    }
    Err(NetError::TooLong)
}

/// `n` more bytes into `body`, which holds `most` at most.
fn take(from: &mut impl BufRead, n: u64, body: &mut Vec<u8>, most: usize) -> Result<(), NetError> {
    if n > most.saturating_sub(body.len()) as u64 {
        return Err(NetError::TooLong);
    }
    let read = from.take(n).read_to_end(body).map_err(lost)?;
    if read as u64 == n { Ok(()) } else { Err(NetError::Garbled) }
}

fn read_reply(from: &mut impl BufRead, most: usize) -> Result<Reply, NetError> {
    let mut interim = 0;
    let (status, ends) = loop {
        let (status, ends) = read_head(from)?;
        if status >= 200 {
            break (status, ends);
        }
        interim += 1;
        if interim > MAX_INTERIM {
            return Err(NetError::Garbled);
        }
    };
    let mut body = Vec::new();
    match ends {
        _ if matches!(status, 204 | 304) => {}
        Ends::After(n) => take(from, n, &mut body, most)?,
        Ends::WithTheConnection => {
            from.take(most as u64 + 1).read_to_end(&mut body).map_err(lost)?;
            if body.len() > most {
                return Err(NetError::TooLong);
            }
        }
        // What may come after the last piece isn't needed: the connection ends here.
        Ends::Chunked => loop {
            let size = line(from, &mut 1_000)?;
            let digits = size.split(';').next().unwrap_or_default().trim();
            let n = u64::from_str_radix(digits, 16).ok().filter(|_| !digits.starts_with('+')).ok_or(NetError::Garbled)?;
            if n == 0 {
                break;
            }
            take(from, n, &mut body, most)?;
            if !line(from, &mut 2)?.is_empty() {
                return Err(NetError::Garbled);
            }
        },
    }
    Ok(Reply { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeHttp;
    use proptest::prelude::*;

    fn read(answer: &[u8]) -> Result<Reply, NetError> {
        read_reply(&mut BufReader::new(answer), 20)
    }

    #[test]
    fn an_address_is_secure_or_on_this_machine() {
        let url = Url::parse("https://relay.example/api/report?x=1").unwrap();
        assert_eq!(
            (url.host.as_str(), url.port, url.path.as_str(), url.authority()),
            ("relay.example", 443, "/api/report?x=1", "relay.example".into())
        );
        assert_eq!(Url::parse("HTTPS://[::1]:8443").unwrap().authority(), "[::1]:8443");
        assert_eq!(Url::parse("http://127.0.0.1:80/").unwrap().authority(), "127.0.0.1");
        for bad in [
            "",
            "relay.example",
            "ftp://relay.example/",
            "http://relay.example/",
            "http://127.0.0.1.relay.example/",
            "https://",
            "https://a@b/",
            "https://a b/",
            "https://a/\r\nX: y",
            "https://a/#b",
            "https://a:0/",
            "https://a:x/",
            "https://a:70000/",
            "https://[::1/",
            "https://[a]/",
            "https://[::1]x/",
        ] {
            assert_eq!(Url::parse(bad), Err(NetError::Address), "{bad}");
        }
    }

    #[test]
    fn an_answer_ends_where_it_says() {
        for (answer, body) in [
            ("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokmore", "ok"),
            ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n3;x=y\r\nay!\r\n0\r\n\r\n", "okay!"),
            ("HTTP/1.0 200 OK\n\nto the end", "to the end"),
            ("HTTP/1.1 103 Early\r\nLink: x\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", "ok"),
        ] {
            assert_eq!(read(answer.as_bytes()).unwrap(), Reply { status: 200, body: body.into() }, "{answer}");
        }
        assert_eq!(read(b"HTTP/1.1 204 None\r\nContent-Length: 9\r\n\r\n").unwrap().body, b"");
        for (answer, why) in [
            ("", NetError::Garbled),
            ("hello\r\n\r\n", NetError::Garbled),
            ("HTTP/2 200\r\n\r\n", NetError::Garbled),
            ("HTTP/1.1 20 OK\r\n\r\n", NetError::Garbled),
            ("HTTP/1.1 200 OK\r\nno colon\r\n\r\n", NetError::Garbled),
            ("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nok", NetError::Garbled),
            ("HTTP/1.1 200 OK\r\nContent-Length: 3\r\nContent-Length: 2\r\n\r\nokay", NetError::Garbled),
            ("HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\nx", NetError::Garbled),
            ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n", NetError::Garbled),
            ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nokay\r\n0\r\n\r\n", NetError::TooLong),
            ("HTTP/1.1 200 OK\r\nContent-Length: 21\r\n\r\n", NetError::TooLong),
            ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n", NetError::TooLong),
            ("HTTP/1.1 200 OK\r\n\r\nmore than twenty bytes of it", NetError::TooLong),
        ] {
            assert_eq!(read(answer.as_bytes()), Err(why), "{answer}");
        }
        assert_eq!(read(format!("HTTP/1.1 200 OK\r\nX: {}\r\n\r\n", "x".repeat(60_000)).as_bytes()), Err(NetError::TooLong));
        assert_eq!(read(format!("HTTP/1.1 200 OK\r\n{}\r\n", "X: y\r\n".repeat(300)).as_bytes()), Err(NetError::TooLong));
        assert_eq!(read("HTTP/1.1 100 Wait\r\n\r\n".repeat(20).as_bytes()), Err(NetError::Garbled));
    }

    #[test]
    fn bytes_that_come_one_at_a_time_get_no_more_time() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            while tcp.write_all(b"H").is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        let started = Instant::now();
        let asked = Request { method: "GET", headers: &[], body: None, patience: Duration::from_millis(400), max_body: 20 };
        assert_eq!(request(&url, &asked), Err(NetError::TooSlow));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_redirect_is_an_answer_and_not_followed() {
        let fake = FakeHttp::answering(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n".to_vec());
        let asked = Request { method: "GET", headers: &[], body: None, patience: Duration::from_secs(5), max_body: 20 };
        assert_eq!(request(&Url::parse(&fake.url("/")).unwrap(), &asked).unwrap().status, 302);
        assert_eq!(fake.asked(), 1);
    }

    proptest! {
        #[test]
        fn any_answer_is_read_without_a_panic_and_within_its_cap(
            bytes in proptest::collection::vec(any::<u8>(), 0..400), head in "(HTTP/1.1 200 OK\r\n)?(Content-Length: [0-9]{1,20}\r\n)?(Transfer-Encoding: chunked\r\n)?(\r\n)?[0-9a-f]{0,17}(\r\n)?"
        ) {
            let _ = read(&bytes);
            let mut answer = head.into_bytes();
            answer.extend(bytes);
            if let Ok(reply) = read(&answer) {
                prop_assert!(reply.body.len() <= 20);
            }
        }

        #[test]
        fn any_address_is_read_without_a_panic(text in "(https?://)?.{0,60}") {
            let _ = Url::parse(&text);
        }
    }
}
