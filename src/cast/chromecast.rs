//! Google Cast (Chromecast, Google TV / Android TV): discovery over mDNS and the CASTV2 protocol.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde_json::{json, Value};

use super::{Device, Load, Remote, State, Status, Target};

const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
/// Google's stock media player, present on every Cast device.
const DEFAULT_RECEIVER: &str = "CC1AD845";

pub fn discover(found: &dyn Fn(Device)) {
    let Ok(daemon) = mdns_sd::ServiceDaemon::new() else { return };
    if let Ok(rx) = daemon.browse("_googlecast._tcp.local.") {
        let end = Instant::now() + Duration::from_secs(4);
        while let Ok(ev) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            let mdns_sd::ServiceEvent::ServiceResolved(info) = ev else { continue };
            let prop = |k: &str| info.get_property_val_str(k).unwrap_or("").to_string();
            // Bit 0 of the capabilities is "video out"; speakers do not have it.
            if prop("ca").parse::<u32>().is_ok_and(|c| c & 1 == 0) {
                continue;
            }
            let Some(ip) = info.get_addresses_v4().into_iter().next() else { continue };
            let name = prop("fn");
            found(Device {
                id: format!("cast:{}", prop("id")),
                name: if name.is_empty() { ip.to_string() } else { name },
                model: prop("md"),
                ip: IpAddr::V4(ip),
                target: Target::Chromecast { port: info.get_port() },
            });
        }
    }
    let _ = daemon.shutdown();
}

/// Cast devices use self-signed certificates, there is nothing to verify them against.
#[derive(Debug)]
struct AnyCert;

impl ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        super::crypto().signature_verification_algorithms.supported_schemes()
    }
}

// ───────────────────────────── framing ─────────────────────────────

#[derive(Debug, PartialEq, Clone)]
pub struct Message {
    pub source: String,
    pub dest: String,
    pub ns: String,
    pub payload: String,
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let x = *b.get(*i)?;
        *i += 1;
        v |= ((x & 0x7f) as u64) << shift;
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

impl Message {
    /// Protocol-buffer `CastMessage`, prefixed with its length.
    pub fn encode(&self) -> Vec<u8> {
        let mut b = vec![0x08, 0x00]; // protocol_version = CASTV2_1_0
        for (n, s) in [(2u8, &self.source), (3, &self.dest), (4, &self.ns)] {
            b.push(n << 3 | 2);
            varint(&mut b, s.len() as u64);
            b.extend(s.as_bytes());
        }
        b.extend([0x28, 0x00]); // payload_type = STRING
        b.push(6 << 3 | 2);
        varint(&mut b, self.payload.len() as u64);
        b.extend(self.payload.as_bytes());
        let mut out = (b.len() as u32).to_be_bytes().to_vec();
        out.extend(b);
        out
    }

    pub fn decode(b: &[u8]) -> Option<Message> {
        let mut m = Message { source: String::new(), dest: String::new(), ns: String::new(), payload: String::new() };
        let mut i = 0;
        while i < b.len() {
            let tag = read_varint(b, &mut i)?;
            match tag & 7 {
                0 => {
                    read_varint(b, &mut i)?;
                }
                2 => {
                    let n = usize::try_from(read_varint(b, &mut i)?).ok()?;
                    let s = b.get(i..i.checked_add(n)?)?;
                    i += n;
                    let s = String::from_utf8_lossy(s).into_owned();
                    match tag >> 3 {
                        2 => m.source = s,
                        3 => m.dest = s,
                        4 => m.ns = s,
                        6 => m.payload = s,
                        _ => {}
                    }
                }
                _ => return None,
            }
        }
        Some(m)
    }
}

/// Takes one complete frame off the front of `buf`.
pub fn take_frame(buf: &mut Vec<u8>) -> Result<Option<Message>, String> {
    let Some(len) = buf.first_chunk::<4>().map(|l| u32::from_be_bytes(*l) as usize) else { return Ok(None) };
    if len > 1024 * 1024 {
        return Err("oversized message".into());
    }
    if buf.len() < 4 + len {
        return Ok(None);
    }
    let frame: Vec<u8> = buf.drain(..4 + len).skip(4).collect();
    Message::decode(&frame).map(Some).ok_or_else(|| "bad message".into())
}

// ───────────────────────────── client ─────────────────────────────

pub struct Chromecast {
    s: StreamOwned<ClientConnection, TcpStream>,
    buf: Vec<u8>,
    req: i64,
    /// Transport id of the running receiver app.
    app: Option<(String, String)>,
    media: Option<i64>,
    status: Status,
    failed: bool,
    last_seen: Instant,
    last_ping: Instant,
    last_ask: Instant,
}

impl Chromecast {
    pub fn connect(ip: IpAddr, port: u16) -> Result<Self, String> {
        let tcp = TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(5)).map_err(|e| e.to_string())?;
        tcp.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
        tcp.set_write_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
        let _ = tcp.set_nodelay(true);
        let cfg = ClientConfig::builder_with_provider(Arc::new(super::crypto()))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCert))
            .with_no_client_auth();
        let conn = ClientConnection::new(Arc::new(cfg), ServerName::IpAddress(ip.into())).map_err(|e| e.to_string())?;
        let now = Instant::now();
        let mut c = Chromecast {
            s: StreamOwned::new(conn, tcp),
            buf: Vec::new(),
            req: 0,
            app: None,
            media: None,
            status: Status { state: State::Buffering, pos: None, volume: None },
            failed: false,
            last_seen: now,
            last_ping: now,
            last_ask: now,
        };
        c.send("receiver-0", NS_CONNECTION, json!({"type": "CONNECT"}))?;
        c.s.sock.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
        c.request("receiver-0", NS_RECEIVER, json!({"type": "GET_STATUS"}))?;
        Ok(c)
    }

    fn send(&mut self, dest: &str, ns: &str, v: Value) -> Result<(), String> {
        let m = Message { source: "sender-0".into(), dest: dest.into(), ns: ns.into(), payload: v.to_string() };
        self.s.write_all(&m.encode()).and_then(|_| self.s.flush()).map_err(|e| e.to_string())
    }

    fn request(&mut self, dest: &str, ns: &str, mut v: Value) -> Result<i64, String> {
        self.req += 1;
        v["requestId"] = json!(self.req);
        self.send(dest, ns, v)?;
        Ok(self.req)
    }

    /// Reads what has arrived (waits at most ~100 ms) and keeps the connection alive.
    fn pump(&mut self) -> Result<(), String> {
        if self.last_ping.elapsed() > Duration::from_secs(5) {
            self.last_ping = Instant::now();
            self.send("receiver-0", NS_HEARTBEAT, json!({"type": "PING"}))?;
        }
        if self.last_seen.elapsed() > Duration::from_secs(20) {
            return Err("connection lost".into());
        }
        let mut chunk = [0u8; 16 * 1024];
        match self.s.read(&mut chunk) {
            Ok(0) => return Err("connection closed".into()),
            Ok(n) => self.buf.extend(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e.to_string()),
        }
        while let Some(m) = take_frame(&mut self.buf)? {
            self.last_seen = Instant::now();
            self.handle(m)?;
        }
        Ok(())
    }

    fn handle(&mut self, m: Message) -> Result<(), String> {
        let Ok(v) = serde_json::from_str::<Value>(&m.payload) else { return Ok(()) };
        let kind = v["type"].as_str().unwrap_or("");
        match (m.ns.as_str(), kind) {
            (NS_HEARTBEAT, "PING") => self.send(&m.source, NS_HEARTBEAT, json!({"type": "PONG"}))?,
            (NS_CONNECTION, "CLOSE") if self.app.as_ref().is_some_and(|a| a.0 == m.source) => {
                return Err("stopped on the TV".into());
            }
            (NS_RECEIVER, "RECEIVER_STATUS") => {
                if let Some(l) = v["status"]["volume"]["level"].as_f64() {
                    self.status.volume = Some(l as f32);
                }
                let app = v["status"]["applications"].as_array().and_then(|a| {
                    a.iter().find(|a| a["appId"] == DEFAULT_RECEIVER).and_then(|a| {
                        Some((a["transportId"].as_str()?.to_string(), a["sessionId"].as_str()?.to_string()))
                    })
                });
                if self.app.is_some() && app.is_none() {
                    return Err("stopped on the TV".into());
                }
                // Only adopt an app after we asked to launch it (see `load`).
                if self.app.is_some() {
                    self.app = app;
                } else {
                    self.pending_app(app);
                }
            }
            (NS_RECEIVER, "LAUNCH_ERROR") => return Err(format!("launch failed: {}", v["reason"].as_str().unwrap_or("?"))),
            (NS_MEDIA, "LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST") if self.media.is_none() => self.failed = true,
            (NS_MEDIA, "MEDIA_STATUS") => {
                if let Some(s) = v["status"].as_array().and_then(|a| a.first()) {
                    if let Some(id) = s["mediaSessionId"].as_i64() {
                        self.media = Some(id);
                    }
                    self.status.pos = s["currentTime"].as_f64().or(self.status.pos);
                    self.status.state = match s["playerState"].as_str() {
                        Some("PLAYING") => State::Playing,
                        Some("PAUSED") => State::Paused,
                        Some("IDLE") => State::Idle { error: s["idleReason"] == "ERROR" },
                        _ => State::Buffering,
                    };
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn pending_app(&mut self, app: Option<(String, String)>) {
        if self.launching() {
            self.app = app;
        }
    }

    fn launching(&self) -> bool {
        self.req >= 2 // GET_STATUS was request 1, LAUNCH is request 2
    }

    fn media_cmd(&mut self, mut v: Value) -> Result<(), String> {
        let (Some((app, _)), Some(id)) = (self.app.clone(), self.media) else { return Ok(()) };
        v["mediaSessionId"] = json!(id);
        self.request(&app, NS_MEDIA, v).map(drop)
    }
}

impl Remote for Chromecast {
    fn load(&mut self, l: &Load) -> Result<(), String> {
        if self.app.is_none() {
            self.request("receiver-0", NS_RECEIVER, json!({"type": "LAUNCH", "appId": DEFAULT_RECEIVER}))?;
            let end = Instant::now() + Duration::from_secs(20);
            while self.app.is_none() {
                if Instant::now() > end {
                    return Err("the TV did not start its player".into());
                }
                self.pump()?;
            }
            let app = self.app.clone().map(|a| a.0).unwrap_or_default();
            self.send(&app, NS_CONNECTION, json!({"type": "CONNECT"}))?;
        }
        self.media = None;
        self.failed = false;
        self.status.state = State::Buffering;
        self.status.pos = None;
        let mut media = json!({
            "contentId": l.url,
            "contentType": l.mime,
            "streamType": "BUFFERED",
            "duration": l.duration,
            "metadata": {"metadataType": 0, "title": l.title},
        });
        let mut msg = json!({"type": "LOAD", "autoplay": true, "currentTime": l.start});
        if let Some(s) = &l.subs {
            media["tracks"] = json!([{
                "trackId": 1, "type": "TEXT", "subtype": "SUBTITLES", "trackContentId": s,
                "trackContentType": "text/vtt", "name": "Subtitles", "language": "und"
            }]);
            msg["activeTrackIds"] = json!([1]);
        }
        msg["media"] = media;
        let app = self.app.clone().map(|a| a.0).unwrap_or_default();
        self.request(&app, NS_MEDIA, msg).map(drop)
    }

    fn play(&mut self) -> Result<(), String> {
        self.media_cmd(json!({"type": "PLAY"}))
    }

    fn pause(&mut self) -> Result<(), String> {
        self.media_cmd(json!({"type": "PAUSE"}))
    }

    fn seek(&mut self, pos: f64) -> Result<(), String> {
        self.media_cmd(json!({"type": "SEEK", "currentTime": pos}))
    }

    fn stop(&mut self) {
        if let Some((_, session)) = self.app.take() {
            let _ = self.request("receiver-0", NS_RECEIVER, json!({"type": "STOP", "sessionId": session}));
        }
        let _ = self.send("receiver-0", NS_CONNECTION, json!({"type": "CLOSE"}));
    }

    fn volume(&mut self, v: f32) -> Result<(), String> {
        self.request("receiver-0", NS_RECEIVER, json!({"type": "SET_VOLUME", "volume": {"level": v}})).map(drop)
    }

    fn status(&mut self) -> Result<Status, String> {
        self.pump()?;
        if self.last_ask.elapsed() > Duration::from_secs(1) {
            self.last_ask = Instant::now();
            self.media_cmd(json!({"type": "GET_STATUS"}))?;
        }
        if self.failed {
            return Ok(Status { state: State::Idle { error: true }, ..self.status });
        }
        Ok(self.status)
    }

    fn poll_every(&self) -> Duration {
        Duration::from_millis(100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing() {
        let m = Message { source: "a".into(), dest: "b".into(), ns: NS_MEDIA.into(), payload: "ж".repeat(300) };
        let mut buf = m.encode();
        let tail = buf.split_off(50);
        assert_eq!(take_frame(&mut buf), Ok(None)); // incomplete
        buf.extend(tail);
        buf.extend(m.encode());
        assert_eq!(take_frame(&mut buf), Ok(Some(m.clone())));
        assert_eq!(take_frame(&mut buf), Ok(Some(m)));
        assert!(buf.is_empty());
        assert!(take_frame(&mut vec![0xff; 8]).is_err());
        assert!(take_frame(&mut vec![0, 0, 0, 2, 0x12, 0x7f]).is_err());
    }
}
