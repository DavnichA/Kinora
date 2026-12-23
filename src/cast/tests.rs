//! End-to-end checks of casting against simulated TVs on the loopback interface.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;

use serde_json::{json, Value};

use super::chromecast::{take_frame, Message};
use super::*;

/// What the simulated TV has been asked to do.
type Journal = Arc<Mutex<Vec<String>>>;

fn wait(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// A short H.264 + AAC clip with subtitles, made with the ffmpeg the app itself would use.
fn clip(name: &str) -> Option<PathBuf> {
    if !convert::available() {
        eprintln!("skipped: no ffmpeg");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("kinora-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(name);
    let srt = dir.join(format!("{name}.srt"));
    std::fs::write(&srt, "1\n00:00:05,000 --> 00:00:08,000\nHello\n").unwrap();
    let ok = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x180:r=25:d=20", "-f", "lavfi", "-i", "sine=d=20", "-i"])
        .arg(&srt)
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "25", "-c:a", "aac", "-c:s"])
        .args([if name.ends_with("mkv") { "srt" } else { "mov_text" }])
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(out)
}

fn media(path: PathBuf, start: f64) -> Media {
    Media {
        subs: Some((path.clone(), Some(2))),
        path,
        title: "Test & <clip>".into(),
        duration: 20.0,
        start,
        vcodec: "h264".into(),
        hdr: false,
        w: 320,
        h: 180,
        fps: 25.0,
        quality: 0,
        audio: Some(1),
        acodec: "aac".into(),
        audio_is_first: true,
    }
}

/// Fetches a URL like a TV: returns the headers and up to `max` bytes.
fn fetch(url: &str, max: u64) -> (String, Vec<u8>) {
    let (host, path) = http::split_url(url).unwrap();
    let mut s = TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: tv\r\nRange: bytes=0-\r\nConnection: close\r\n\r\n").unwrap();
    let mut r = BufReader::new(s);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        assert!(r.read_line(&mut head).unwrap() > 0);
    }
    let mut body = Vec::new();
    let _ = r.take(max).read_to_end(&mut body);
    (head, body)
}

fn xml_field(x: &str, tag: &str) -> String {
    let doc = roxmltree::Document::parse(x).unwrap();
    doc.descendants().find(|n| n.tag_name().name() == tag).and_then(|n| n.text()).unwrap_or("").to_string()
}

/// A DLNA TV; plays only addresses containing `accepts`.
fn dlna_tv(accepts: &'static str) -> (Device, Journal) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let journal: Journal = Default::default();
    let j = journal.clone();
    std::thread::spawn(move || {
        let (mut state, mut pos, mut volume, mut url) = ("NO_MEDIA_PRESENT", 0.0f64, String::from("30"), String::new());
        for c in l.incoming().flatten() {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let (mut head, mut len) = (String::new(), 0);
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            let action = head.lines().find(|l| l.starts_with("SOAPACTION")).and_then(|l| l.split('#').nth(1)).unwrap_or("").trim_matches('"').to_string();
            let mut status = "200 OK";
            let mut out = String::new();
            match action.as_str() {
                "" => {
                    out = "<root><device><friendlyName>Mock DLNA</friendlyName><UDN>uuid:mock</UDN><serviceList>\
                        <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/avt</controlURL></service>\
                        <service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/rc</controlURL></service>\
                        </serviceList></device></root>".into()
                }
                "SetAVTransportURI" => {
                    url = xml_field(&body, "CurrentURI");
                    let didl = xml_field(&body, "CurrentURIMetaData");
                    j.lock().unwrap().push(format!("open {url} title={}", xml_field(&didl, "title")));
                    if !url.contains(accepts) {
                        status = "500 Internal Server Error";
                        out = "<e><errorCode>714</errorCode><errorDescription>Illegal MIME-type</errorDescription></e>".into();
                    }
                }
                "Play" => {
                    if state != "PAUSED_PLAYBACK" {
                        let (head, data) = fetch(&url, 300_000);
                        j.lock().unwrap().push(format!("data {} {}", data.len(), head.to_lowercase().contains("contentfeatures.dlna.org")));
                        pos = 0.0;
                    }
                    state = "PLAYING";
                }
                "Pause" => state = "PAUSED_PLAYBACK",
                "Stop" => state = "STOPPED",
                "Seek" => {
                    let t = xml_field(&body, "Target");
                    pos = t.split(':').fold(0.0, |a, x| a * 60.0 + x.parse::<f64>().unwrap());
                    j.lock().unwrap().push(format!("seek {t}"));
                }
                "SetVolume" => volume = xml_field(&body, "DesiredVolume"),
                "GetVolume" => out = format!("<r><CurrentVolume>{volume}</CurrentVolume></r>"),
                "GetTransportInfo" => out = format!("<r><CurrentTransportState>{state}</CurrentTransportState></r>"),
                "GetPositionInfo" => out = format!("<r><RelTime>{}</RelTime></r>", dlna::fmt_time(pos)),
                a => panic!("unexpected action {a}"),
            }
            if out.is_empty() {
                out = "<ok/>".into();
            }
            if matches!(action.as_str(), "Pause" | "Stop" | "SetVolume") {
                j.lock().unwrap().push(format!("{action} {volume}"));
            }
            let mut c = c;
            write!(c, "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{out}", out.len()).unwrap();
        }
    });
    let d = dlna::describe(&format!("{base}/desc.xml"), "127.0.0.1".parse().unwrap()).expect("description");
    assert_eq!(d.name, "Mock DLNA");
    (d, journal)
}

fn has(j: &Journal, what: &str) -> bool {
    j.lock().unwrap().iter().any(|l| l.starts_with(what))
}

#[test]
fn dlna_plays_original_file() {
    let Some(file) = clip("direct.mkv") else { return };
    let (tv, j) = dlna_tv(".mkv");
    let s = Session::start(tv, media(file, 7.0), Arc::new(|| {}));
    wait("playback", 15, || s.progress().phase == Phase::Playing);
    assert_eq!(s.progress().mode, Mode::Direct);
    wait("seek to the start position", 5, || has(&j, "seek 00:00:07"));
    wait("position", 5, || s.progress().now() >= 7.0 && s.progress().volume == Some(0.3));
    s.send(Cmd::Seek(12.0));
    wait("seek", 5, || has(&j, "seek 00:00:12"));
    s.send(Cmd::Volume(0.55));
    wait("volume", 5, || has(&j, "SetVolume 55"));
    s.send(Cmd::Pause);
    wait("pause", 5, || has(&j, "Pause"));
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(s.progress().phase, Phase::Paused);
    let n = j.lock().unwrap().iter().filter(|l| l.starts_with("Stop")).count();
    drop(s);
    wait("stop", 5, || j.lock().unwrap().iter().filter(|l| l.starts_with("Stop")).count() > n);
    let log = j.lock().unwrap().clone();
    assert!(log.iter().any(|l| l.contains("title=Test & <clip>")), "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("data ") && l.ends_with("true") && !l.starts_with("data 0 ")), "{log:?}");
}

#[test]
fn short_videos_are_converted_in_advance() {
    let Some(file) = clip("fallback.mkv") else { return };
    let (tv, j) = dlna_tv(".mp4");
    let s = Session::start(tv, media(file, 6.0), Arc::new(|| {}));
    wait("playback", 25, || s.progress().phase == Phase::Playing);
    assert_eq!(s.progress().mode, Mode::Remux);
    wait("position", 5, || s.progress().now() >= 6.0);
    // seeking does not restart anything
    s.send(Cmd::Seek(15.0));
    wait("seek", 5, || has(&j, "seek 00:00:15"));
    assert_eq!(j.lock().unwrap().iter().filter(|l| l.contains(".mp4")).count(), 1);
}

#[test]
fn long_videos_are_converted_on_the_fly() {
    let Some(file) = clip("live.mkv") else { return };
    let (tv, j) = dlna_tv(".ts");
    let mut m = media(file, 6.0);
    m.duration = 7200.0; // too long to convert in advance
    let s = Session::start(tv, m, Arc::new(|| {}));
    wait("playback", 25, || s.progress().phase == Phase::Playing);
    assert_eq!(s.progress().mode, Mode::Remux);
    // the converted stream starts at the requested place, and so does the clock
    wait("offset", 5, || s.progress().now() >= 6.0);
    s.send(Cmd::Seek(15.0));
    wait("restart at the new position", 15, || {
        j.lock().unwrap().iter().filter(|l| l.contains(".ts")).count() == 2 && s.progress().phase == Phase::Playing && s.progress().now() >= 15.0
    });
}

/// Several connections share one conversion and get identical data.
#[test]
fn live_stream_is_shared() {
    let Some(file) = clip("shared.mkv") else { return };
    let server = Server::start().unwrap();
    let live = Live::new(job(&media(file, 0.0), Mode::Transcode, 0.0, Container::Ts));
    let path = server.publish(vec![("v.ts", Resource::Live(live))]).remove(0);
    let url = server.url_for("127.0.0.1".parse().unwrap(), &path);
    let u = url.clone();
    let other = std::thread::spawn(move || fetch(&u, u64::MAX).1);
    let a = fetch(&url, u64::MAX).1;
    assert!(a.len() > 100_000 && a[0] == 0x47, "{}", a.len());
    assert!(a == other.join().unwrap());
    // reconnecting in the middle continues with the same bytes
    let (host, p) = http::split_url(&url).unwrap();
    let mut s = TcpStream::connect(host).unwrap();
    write!(s, "GET {p} HTTP/1.1\r\nRange: bytes=5000-\r\n\r\n").unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).unwrap();
    assert!(all.starts_with(b"HTTP/1.1 206") && all.ends_with(&a[5000..]));
}

/// A Chromecast; refuses media whose address does not contain `accepts`.
fn cast_tv(refuse_first: bool) -> (Device, Journal) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let journal: Journal = Default::default();
    let j = journal.clone();
    std::thread::spawn(move || {
        let cert = include_bytes!("../../tests/mock-tv.crt").to_vec().into();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(include_bytes!("../../tests/mock-tv.key").to_vec()).into();
        let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(crypto()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap();
        let (tcp, _) = l.accept().unwrap();
        let mut s = rustls::StreamOwned::new(rustls::ServerConnection::new(Arc::new(cfg)).unwrap(), tcp);
        let mut buf = Vec::new();
        let (mut launched, mut loads, mut pos, mut state) = (false, 0, 0.0, "IDLE");
        let mut out: VecDeque<(String, String, Value)> = VecDeque::new();
        loop {
            while let Some((source, ns, v)) = out.pop_front() {
                let m = Message { source, dest: "sender-0".into(), ns, payload: v.to_string() };
                // split writes: the client has to cope with partial frames
                let b = m.encode();
                let (x, y) = b.split_at(b.len() / 2);
                if s.write_all(x).and_then(|_| s.flush()).and_then(|_| s.write_all(y)).and_then(|_| s.flush()).is_err() {
                    return;
                }
            }
            let mut chunk = [0u8; 4096];
            match s.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend(&chunk[..n]),
            }
            while let Some(m) = take_frame(&mut buf).unwrap() {
                let v: Value = serde_json::from_str(&m.payload).unwrap();
                let id = v["requestId"].clone();
                let kind = v["type"].as_str().unwrap().to_string();
                if kind != "GET_STATUS" && kind != "PING" {
                    j.lock().unwrap().push(format!("{kind} {}", v));
                }
                let receiver = |launched: bool| {
                    let apps = if launched { json!([{"appId": "CC1AD845", "transportId": "web-1", "sessionId": "s-1"}]) } else { json!([]) };
                    json!({"type": "RECEIVER_STATUS", "requestId": id, "status": {"applications": apps, "volume": {"level": 0.4}}})
                };
                let mut media = |state: &str, pos: f64| {
                    out.push_back(("web-1".into(), m.ns.clone(), json!({"type": "MEDIA_STATUS", "requestId": id,
                        "status": [{"mediaSessionId": 7, "playerState": state, "currentTime": pos}]})))
                };
                match (m.dest.as_str(), kind.as_str()) {
                    ("receiver-0", "GET_STATUS") => out.push_back(("receiver-0".into(), m.ns.clone(), receiver(launched))),
                    ("receiver-0", "LAUNCH") => {
                        launched = true;
                        out.push_back(("receiver-0".into(), m.ns.clone(), receiver(true)));
                        out.push_back(("receiver-0".into(), "urn:x-cast:com.google.cast.tp.heartbeat".into(), json!({"type": "PING"})));
                    }
                    ("web-1", "LOAD") => {
                        loads += 1;
                        if refuse_first && loads == 1 {
                            out.push_back(("web-1".into(), m.ns.clone(), json!({"type": "LOAD_FAILED", "requestId": id})));
                            continue;
                        }
                        let (_, data) = fetch(v["media"]["contentId"].as_str().unwrap(), 200_000);
                        let subs = fetch(v["media"]["tracks"][0]["trackContentId"].as_str().unwrap(), 10_000);
                        j.lock().unwrap().push(format!("mp4 {} subs {}", data[4..8] == *b"ftyp", String::from_utf8_lossy(&subs.1).replace('\n', "|")));
                        assert!(subs.0.contains("Access-Control-Allow-Origin: *"));
                        (state, pos) = ("PLAYING", v["currentTime"].as_f64().unwrap());
                        media(state, pos);
                    }
                    ("web-1", "PAUSE") => {
                        state = "PAUSED";
                        media(state, pos);
                    }
                    ("web-1", "PLAY") => {
                        state = "PLAYING";
                        media(state, pos);
                    }
                    ("web-1", "SEEK") => {
                        pos = v["currentTime"].as_f64().unwrap();
                        media(state, pos);
                    }
                    ("web-1", "GET_STATUS") => media(state, pos),
                    _ => {}
                }
            }
        }
    });
    let d = Device {
        id: "cast:mock".into(),
        name: "Mock Cast".into(),
        model: "Chromecast".into(),
        ip: "127.0.0.1".parse().unwrap(),
        target: Target::Chromecast { port },
    };
    (d, journal)
}

#[test]
fn chromecast_plays_original_file() {
    let Some(file) = clip("cast.mp4") else { return };
    let (tv, j) = cast_tv(false);
    let s = Session::start(tv, media(file, 3.0), Arc::new(|| {}));
    wait("playback", 15, || s.progress().phase == Phase::Playing);
    assert_eq!(s.progress().mode, Mode::Direct);
    wait("position", 5, || s.progress().now() >= 3.0 && s.progress().volume == Some(0.4));
    assert!(has(&j, "mp4 true subs WEBVTT||00:05.000 --> 00:08.000|Hello"), "{:?}", j.lock().unwrap());
    assert!(has(&j, "PONG"));
    s.send(Cmd::Seek(9.0));
    wait("seek", 5, || has(&j, "SEEK") && s.progress().now() >= 9.0);
    s.send(Cmd::Pause);
    wait("pause", 5, || has(&j, "PAUSE"));
    s.send(Cmd::Play);
    wait("resume", 5, || has(&j, "PLAY "));
    drop(s);
    wait("stop", 5, || has(&j, "STOP"));
}

#[test]
fn chromecast_falls_back_to_conversion() {
    let Some(file) = clip("cast-fallback.mp4") else { return };
    let (tv, j) = cast_tv(true);
    let s = Session::start(tv, media(file, 4.0), Arc::new(|| {}));
    wait("playback", 20, || s.progress().phase == Phase::Playing);
    assert_eq!(s.progress().mode, Mode::Remux);
    wait("position", 5, || s.progress().now() >= 4.0);
    // converted as a whole, so the subtitles keep their times
    assert!(has(&j, "mp4 true subs WEBVTT||00:05.000 --> 00:08.000|Hello"), "{:?}", j.lock().unwrap());
}

#[test]
fn unreachable_tv_reports_an_error() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let d = Device {
        id: "x".into(),
        name: "x".into(),
        model: String::new(),
        ip: "127.0.0.1".parse().unwrap(),
        target: Target::Chromecast { port },
    };
    let s = Session::start(d, media("/nonexistent.mp4".into(), 0.0), Arc::new(|| {}));
    wait("failure", 10, || matches!(s.progress().phase, Phase::Failed(_)));
}

#[test]
fn delivery_plans() {
    let chromecast = Target::Chromecast { port: 1 };
    let dlna = Target::Dlna { avt: String::new(), rc: None };
    let mut m = media("/a.mkv".into(), 0.0);
    assert_eq!(plan(&m, &chromecast, true), [Mode::Remux, Mode::Transcode]);
    assert_eq!(plan(&m, &dlna, true), [Mode::Direct, Mode::Remux, Mode::Transcode]);
    assert_eq!(plan(&m, &chromecast, false), [Mode::Direct]);
    m.path = "/a.mp4".into();
    assert_eq!(plan(&m, &chromecast, true)[0], Mode::Direct);
    m.audio_is_first = false; // a TV would play the wrong language
    assert_eq!(plan(&m, &dlna, true)[0], Mode::Remux);
    m.vcodec = "mpeg4".into();
    assert_eq!(plan(&m, &chromecast, true), [Mode::Transcode]);
    m.audio_is_first = true;
    assert_eq!(plan(&m, &dlna, true), [Mode::Transcode, Mode::Direct]);
    (m.vcodec, m.quality) = ("h264".into(), 720);
    assert_eq!(plan(&m, &dlna, true), [Mode::Transcode]);
}

/// `cargo test -- --ignored --nocapture finds_tvs` lists the TVs on the current network.
#[test]
#[ignore = "needs a network with TVs"]
fn finds_tvs() {
    let mut f = Finder::default();
    f.tick(&(Arc::new(|| {}) as Wake));
    wait("search", 10, || !f.searching());
    for d in f.devices() {
        println!("{} [{}] {}", d.name, d.protocol(), d.model);
    }
}
