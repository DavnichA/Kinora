//! Just enough HTTP: a client for UPnP control and a server that streams the current video to the TV.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::convert::{self, Live};

// ───────────────────────────── client ─────────────────────────────

const MAX_BODY: u64 = 2 * 1024 * 1024;

/// Splits `http://host:port/path` into ("host:port", "/path").
pub fn split_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = rest.split_once('/').map_or((rest, String::from("/")), |(h, p)| (h, format!("/{p}")));
    if host.is_empty() {
        return None;
    }
    let has_port = host.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok());
    Some((if has_port { host.to_string() } else { format!("{host}:80") }, path))
}

pub fn join_url(base: &str, rel: &str) -> Option<String> {
    if rel.starts_with("http://") {
        return Some(rel.to_string());
    }
    let (host, path) = split_url(base)?;
    if rel.starts_with('/') {
        return Some(format!("http://{host}{rel}"));
    }
    let dir = &path[..=path.rfind('/')?];
    Some(format!("http://{host}{dir}{rel}"))
}

pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: &str) -> Result<(u16, String), String> {
    let (host, path) = split_url(url).ok_or("bad url")?;
    let addr = host.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("unknown host")?;
    let io = |e: std::io::Error| e.to_string();
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(4)).map_err(io)?;
    s.set_read_timeout(Some(Duration::from_secs(12))).map_err(io)?;
    s.set_write_timeout(Some(Duration::from_secs(5))).map_err(io)?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).map_err(io)?;

    let mut r = BufReader::new(s.take(MAX_BODY));
    let (first, h) = read_head(&mut r).ok_or("bad response")?;
    let status = first.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or("bad response")?;
    let mut out = Vec::new();
    if h.get("transfer-encoding").is_some_and(|t| t.eq_ignore_ascii_case("chunked")) {
        loop {
            let mut line = String::new();
            r.read_line(&mut line).map_err(io)?;
            let n = u64::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            if (&mut r).take(n).read_to_end(&mut out).map_err(io)? as u64 != n {
                break;
            }
            line.clear();
            r.read_line(&mut line).map_err(io)?;
        }
    } else if let Some(n) = h.get("content-length").and_then(|n| n.parse::<u64>().ok()) {
        (&mut r).take(n).read_to_end(&mut out).map_err(io)?;
    } else {
        r.read_to_end(&mut out).map_err(io)?;
    }
    Ok((status, String::from_utf8_lossy(&out).into_owned()))
}

/// First line and headers (names in lower case).
fn read_head(r: &mut impl BufRead) -> Option<(String, HashMap<String, String>)> {
    let mut first = String::new();
    let mut total = r.take(64 * 1024).read_line(&mut first).ok()?;
    let mut h = HashMap::new();
    loop {
        let mut l = String::new();
        let n = r.take(64 * 1024).read_line(&mut l).ok()?;
        total += n;
        let t = l.trim();
        if n == 0 || t.is_empty() {
            break;
        }
        if total > 256 * 1024 {
            return None;
        }
        if let Some((k, v)) = t.split_once(':') {
            h.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }
    (!first.trim().is_empty()).then(|| (first.trim().to_string(), h))
}

// ───────────────────────────── server ─────────────────────────────

#[derive(Clone)]
pub enum Resource {
    File { path: PathBuf, mime: String },
    /// Converted on the fly by ffmpeg; not seekable, the session restarts it at another position.
    Live(Arc<Live>),
    /// Subtitles, converted on first request.
    Subs { job: convert::SubJob, cache: Arc<Mutex<Option<Vec<u8>>>> },
}

/// Serves only what was explicitly published, under unguessable names.
pub struct Server {
    port: u16,
    items: Arc<Mutex<HashMap<String, Resource>>>,
}

pub fn token() -> String {
    let mut b = [0u8; 16];
    let _ = super::crypto().secure_random.fill(&mut b);
    b.iter().map(|b| format!("{b:02x}")).collect()
}

impl Server {
    pub fn start() -> std::io::Result<Server> {
        let l = TcpListener::bind(("0.0.0.0", 0))?;
        let port = l.local_addr()?.port();
        let items: Arc<Mutex<HashMap<String, Resource>>> = Default::default();
        let map = items.clone();
        std::thread::Builder::new().name("cast-http".into()).spawn(move || {
            for c in l.incoming().flatten() {
                let map = map.clone();
                let _ = std::thread::Builder::new().name("cast-client".into()).spawn(move || {
                    let end = c.try_clone();
                    if let (Ok(()), Ok(end)) = (serve(c, &map), end) {
                        finish(end);
                    }
                });
            }
        })?;
        Ok(Server { port, items })
    }

    /// Replaces everything published before; returns paths in the same order.
    pub fn publish(&self, list: Vec<(&str, Resource)>) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(mut m) = self.items.lock() {
            for (_, r) in m.drain() {
                if let Resource::Live(l) = r {
                    l.close();
                }
            }
            for (name, r) in list {
                let p = format!("/{}/{name}", token());
                m.insert(p.clone(), r);
                out.push(p);
            }
        }
        out
    }

    pub fn clear(&self) {
        self.publish(Vec::new());
    }

    /// Address of this server as seen by `peer`.
    pub fn url_for(&self, peer: IpAddr, path: &str) -> String {
        let ip = UdpSocket::bind(("0.0.0.0", 0))
            .and_then(|s| s.connect(SocketAddr::new(peer, 9)).and_then(|_| s.local_addr()))
            .map(|a| a.ip().to_string())
            .unwrap_or_else(|_| "127.0.0.1".into());
        format!("http://{ip}:{}{path}", self.port)
    }
}

/// `bytes=a-b` for a resource of `len` bytes → inclusive range; `Err` = not satisfiable.
fn parse_range(h: Option<&String>, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some((a, b)) = h.and_then(|h| h.strip_prefix("bytes=")).filter(|h| !h.contains(',')).and_then(|h| h.split_once('-')) else {
        return Ok(None);
    };
    let (start, end) = match (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok()) {
        (Some(s), Some(e)) => (s, e.min(len.saturating_sub(1))),
        (Some(s), None) => (s, len.saturating_sub(1)),
        (None, Some(n)) => (len.saturating_sub(n), len.saturating_sub(1)),
        _ => return Ok(None),
    };
    if start > end || start >= len { Err(()) } else { Ok(Some((start, end))) }
}

fn dlna_features(seekable: bool) -> String {
    let (op, flags) = if seekable { ("01", "01700000") } else { ("00", "01500000") };
    format!("DLNA.ORG_OP={op};DLNA.ORG_CI={};DLNA.ORG_FLAGS={flags}{}", !seekable as u8, "0".repeat(24))
}

/// Ends the connection only after the other side has read everything. A plain close may reset the
/// connection, on Windows especially, and then the TV loses the end of the video.
fn finish(mut s: TcpStream) {
    if s.shutdown(Shutdown::Write).is_err() {
        return;
    }
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let began = Instant::now();
    let mut rest = [0u8; 4096];
    while began.elapsed() < Duration::from_secs(60) {
        match s.read(&mut rest) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(_) => return,
        }
    }
}

fn serve(s: TcpStream, items: &Mutex<HashMap<String, Resource>>) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    // A paused TV stops reading for as long as the user likes, so writes get a generous limit.
    s.set_write_timeout(Some(Duration::from_secs(4 * 3600)))?;
    let _ = s.set_nodelay(true);
    let mut w = s.try_clone()?;
    let mut r = BufReader::new(s);
    while let Some((first, h)) = read_head(&mut r) {
        let mut it = first.split_whitespace();
        let (method, target) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        let path = target.split('?').next().unwrap_or("");
        let res = items.lock().ok().and_then(|m| m.get(path).cloned());
        let common = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, HEAD, OPTIONS\r\n\
                      Access-Control-Allow-Headers: Range, Content-Type, Accept-Encoding\r\n\
                      Access-Control-Expose-Headers: Content-Length, Content-Range, Accept-Ranges\r\n";
        if method == "OPTIONS" {
            write!(w, "HTTP/1.1 204 No Content\r\n{common}Content-Length: 0\r\n\r\n")?;
            continue;
        }
        let head = method == "HEAD";
        let Some(res) = res.filter(|_| head || method == "GET") else {
            write!(w, "HTTP/1.1 404 Not Found\r\n{common}Content-Length: 0\r\n\r\n")?;
            continue;
        };
        match res {
            Resource::File { path, mime } => {
                let mut f = std::fs::File::open(&path)?;
                let len = f.metadata()?.len();
                let base = format!(
                    "{common}Content-Type: {mime}\r\nAccept-Ranges: bytes\r\ntransferMode.dlna.org: Streaming\r\n\
                     contentFeatures.dlna.org: {}\r\n",
                    dlna_features(true)
                );
                let (start, end) = match parse_range(h.get("range"), len) {
                    Err(()) => {
                        write!(w, "HTTP/1.1 416 Range Not Satisfiable\r\n{base}Content-Range: bytes */{len}\r\nContent-Length: 0\r\n\r\n")?;
                        continue;
                    }
                    Ok(Some((a, b))) => {
                        write!(w, "HTTP/1.1 206 Partial Content\r\n{base}Content-Range: bytes {a}-{b}/{len}\r\nContent-Length: {}\r\n\r\n", b - a + 1)?;
                        (a, b + 1)
                    }
                    Ok(None) => {
                        write!(w, "HTTP/1.1 200 OK\r\n{base}Content-Length: {len}\r\n\r\n")?;
                        (0, len)
                    }
                };
                if !head {
                    f.seek(SeekFrom::Start(start))?;
                    let mut left = end - start;
                    let mut buf = vec![0u8; 256 * 1024];
                    while left > 0 {
                        let n = f.read(&mut buf[..left.min(256 * 1024) as usize])?;
                        if n == 0 {
                            return Ok(()); // file got shorter: drop the connection
                        }
                        w.write_all(&buf[..n])?;
                        left -= n as u64;
                    }
                }
            }
            Resource::Live(job) => {
                let base = format!(
                    "{common}Content-Type: {}\r\nConnection: close\r\ntransferMode.dlna.org: Streaming\r\n\
                     contentFeatures.dlna.org: {}\r\n",
                    job.job.container.mime(),
                    dlna_features(false)
                );
                // The length is unknown, but a TV that lost the connection may continue where it was.
                let from = h.get("range").and_then(|r| r.strip_prefix("bytes=")?.split('-').next()?.parse::<u64>().ok()).unwrap_or(0);
                if head || from == 0 {
                    if !head && job.wait_for(0).is_none() {
                        write!(w, "HTTP/1.1 500 Internal Server Error\r\n{base}Content-Length: 0\r\n\r\n")?;
                        return Ok(());
                    }
                    write!(w, "HTTP/1.1 200 OK\r\n{base}Accept-Ranges: none\r\n\r\n")?;
                    let mut pos = 0;
                    while let Some(b) = (!head).then(|| job.read(pos)).flatten() {
                        w.write_all(&b)?;
                        pos += b.len() as u64;
                    }
                    return Ok(());
                }
                let Some((end, done)) = job.wait_for(from) else {
                    write!(w, "HTTP/1.1 416 Range Not Satisfiable\r\n{base}Content-Length: 0\r\n\r\n")?;
                    return Ok(());
                };
                let total = if done { end.to_string() } else { "*".into() };
                write!(w, "HTTP/1.1 206 Partial Content\r\n{base}Content-Range: bytes {from}-{}/{total}\r\nContent-Length: {}\r\n\r\n", end - 1, end - from)?;
                let mut pos = from;
                while let Some(b) = (pos < end).then(|| job.read(pos)).flatten() {
                    let b = &b[..b.len().min((end - pos) as usize)];
                    w.write_all(b)?;
                    pos += b.len() as u64;
                }
                return Ok(());
            }
            Resource::Subs { job, cache } => {
                let data = {
                    let mut c = cache.lock().map_err(|_| std::io::ErrorKind::Other)?;
                    c.get_or_insert_with(|| job.run().unwrap_or_default()).clone()
                };
                write!(
                    w,
                    "HTTP/1.1 200 OK\r\n{common}Content-Type: {}; charset=utf-8\r\nContent-Length: {}\r\n\r\n",
                    job.mime(),
                    data.len()
                )?;
                if !head {
                    w.write_all(&data)?;
                }
            }
        }
        if h.get("connection").is_some_and(|c| c.eq_ignore_ascii_case("close")) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(split_url("http://1.2.3.4/a/b"), Some(("1.2.3.4:80".into(), "/a/b".into())));
        assert_eq!(join_url("http://h:9197/dmr/d.xml", "/up/ctl").unwrap(), "http://h:9197/up/ctl");
        assert_eq!(join_url("http://h:9197/dmr/d.xml", "ctl").unwrap(), "http://h:9197/dmr/ctl");
        assert_eq!(split_url("https://h/"), None);
    }

    #[test]
    fn ranges() {
        let r = |s: &str| parse_range(Some(&s.to_string()), 100);
        assert_eq!(r("bytes=0-"), Ok(Some((0, 99))));
        assert_eq!(r("bytes=10-19"), Ok(Some((10, 19))));
        assert_eq!(r("bytes=90-500"), Ok(Some((90, 99))));
        assert_eq!(r("bytes=-5"), Ok(Some((95, 99))));
        assert_eq!(r("bytes=100-"), Err(()));
        assert_eq!(parse_range(None, 100), Ok(None));
    }

    /// Closing must not throw away data the TV has not read yet.
    #[test]
    fn close_keeps_unread_data() {
        let f = std::env::temp_dir().join(format!("kinora-close-{}", std::process::id()));
        std::fs::write(&f, vec![7u8; 50_000]).unwrap();
        let server = Server::start().unwrap();
        let p = server.publish(vec![("v.mp4", Resource::File { path: f.clone(), mime: "video/mp4".into() })]).remove(0);
        let mut s = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        s.write_all(format!("GET {p} HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        // the answer is sent completely, then something else arrives from the TV
        std::thread::sleep(Duration::from_millis(300));
        s.write_all(b"\r\n").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let mut all = Vec::new();
        s.read_to_end(&mut all).unwrap();
        assert!(all.ends_with(&[7u8; 50_000]));
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn serves_only_published_files() {
        let f = std::env::temp_dir().join(format!("kinora-http-{}", std::process::id()));
        std::fs::write(&f, b"0123456789").unwrap();
        let s = Server::start().unwrap();
        let p = s.publish(vec![("v.mp4", Resource::File { path: f.clone(), mime: "video/mp4".into() })]);
        let base = format!("http://127.0.0.1:{}", s.port);
        let url = format!("{base}{}", p[0]);
        assert_eq!(request("GET", &url, &[], "").unwrap(), (200, "0123456789".into()));
        assert_eq!(request("GET", &url, &[("Range", "bytes=2-4")], "").unwrap(), (206, "234".into()));
        assert_eq!(request("GET", &format!("{base}/etc/passwd"), &[], "").unwrap().0, 404);
        assert_eq!(request("GET", &format!("{base}/../../etc/passwd"), &[], "").unwrap().0, 404);
        s.clear();
        assert_eq!(request("GET", &url, &[], "").unwrap().0, 404);
        std::fs::remove_file(f).unwrap();
    }
}
