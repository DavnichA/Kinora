//! DLNA / UPnP media renderers (Samsung, LG, Sony, Philips … TVs): discovery and control.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use super::http::{join_url, request, split_url};
use super::{Device, Load, Remote, State, Status, Target};

const AVT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const RC: &str = "urn:schemas-upnp-org:service:RenderingControl:1";

/// Binding alone does not choose the interface for multicast: with a VPN or a second network
/// card the search would leave through the wrong one.
fn search_socket(ip: Ipv4Addr) -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_multicast_if_v4(&ip)?;
    s.set_multicast_ttl_v4(4)?;
    s.set_read_timeout(Some(Duration::from_millis(100)))?;
    s.bind(&SocketAddr::from((ip, 0)).into())?;
    Ok(s.into())
}

/// Sends an SSDP search on every network interface and reports each renderer that answers.
pub fn discover(found: &dyn Fn(Device)) {
    let mut sockets = Vec::new();
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        let IpAddr::V4(ip) = i.ip() else { continue };
        if ip.is_loopback() || ip.is_link_local() {
            continue;
        }
        if let Ok(s) = search_socket(ip) {
            sockets.push(s);
        }
    }
    let mut seen = HashSet::new();
    let start = Instant::now();
    let mut sent = 0;
    while start.elapsed() < Duration::from_secs(4) && !sockets.is_empty() {
        // UDP is lossy: repeat the question
        if start.elapsed() >= Duration::from_millis(sent * 900) && sent < 3 {
            sent += 1;
            for s in &sockets {
                let msg = format!(
                    "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {AVT}\r\n\r\n"
                );
                let _ = s.send_to(msg.as_bytes(), SocketAddr::from((Ipv4Addr::new(239, 255, 255, 250), 1900)));
            }
        }
        for s in &sockets {
            let mut buf = [0u8; 4096];
            let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            let loc = text
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("location"))
                .map(|(_, v)| v.trim().to_string());
            let Some(loc) = loc else { continue };
            // The description must live on the device that answered.
            let same_host = split_url(&loc).is_some_and(|(h, _)| h.rsplit_once(':').is_some_and(|(h, _)| h == from.ip().to_string()));
            if !same_host || !seen.insert(loc.clone()) {
                continue;
            }
            if let Some(d) = describe(&loc, from.ip()) {
                found(d);
            }
        }
    }
}

pub fn describe(location: &str, ip: IpAddr) -> Option<Device> {
    let (status, xml) = request("GET", location, &[], "").ok()?;
    if status != 200 {
        return None;
    }
    parse_description(&xml, location, ip)
}

fn parse_description(xml: &str, location: &str, ip: IpAddr) -> Option<Device> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let text = |n: roxmltree::Node, tag: &str| {
        n.children().find(|c| c.has_tag_name_local(tag)).and_then(|c| c.text()).map(|t| t.trim().to_string())
    };
    let base = doc.descendants().find(|n| n.has_tag_name_local("URLBase")).and_then(|n| n.text()).map(str::trim).filter(|b| !b.is_empty());
    let service = |kind: &str| {
        doc.descendants()
            .filter(|n| n.has_tag_name_local("service"))
            .find(|n| text(*n, "serviceType").is_some_and(|t| t.contains(kind)))
            .and_then(|n| text(n, "controlURL"))
            .and_then(|u| join_url(base.unwrap_or(location), &u))
    };
    let avt = service(":AVTransport:")?;
    let dev = doc.descendants().find(|n| n.has_tag_name_local("device"))?;
    let vendor = text(dev, "manufacturer").unwrap_or_default();
    let model = text(dev, "modelName").unwrap_or_default();
    Some(Device {
        id: text(dev, "UDN").unwrap_or_else(|| location.to_string()),
        name: text(dev, "friendlyName").unwrap_or_else(|| ip.to_string()),
        model: if model.contains(&vendor) || vendor.is_empty() { model } else { format!("{vendor} {model}") },
        ip,
        target: Target::Dlna { avt, rc: service(":RenderingControl:") },
    })
}

trait LocalName {
    fn has_tag_name_local(&self, name: &str) -> bool;
}
impl LocalName for roxmltree::Node<'_, '_> {
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn parse_time(s: &str) -> Option<f64> {
    let p: Vec<f64> = s.trim().split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    (p.len() == 3).then(|| p[0] * 3600.0 + p[1] * 60.0 + p[2])
}

pub struct Renderer {
    avt: String,
    rc: Option<String>,
}

impl Renderer {
    pub fn new(avt: String, rc: Option<String>) -> Self {
        Self { avt, rc }
    }

    /// Calls a UPnP action; `Ok` is the response XML.
    fn call(url: &str, service: &str, action: &str, args: &[(&str, &str)]) -> Result<String, String> {
        let mut body = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">\
             <InstanceID>0</InstanceID>"
        );
        for (k, v) in args {
            body.push_str(&format!("<{k}>{}</{k}>", escape(v)));
        }
        body.push_str(&format!("</u:{action}></s:Body></s:Envelope>"));
        let sa = format!("\"{service}#{action}\"");
        let (status, xml) = request("POST", url, &[("Content-Type", "text/xml; charset=\"utf-8\""), ("SOAPACTION", &sa)], &body)?;
        if status == 200 {
            return Ok(xml);
        }
        let why = field(&xml, "errorDescription").or_else(|| field(&xml, "errorCode")).unwrap_or_default();
        Err(format!("{action}: {status} {why}").trim().to_string())
    }

    fn avt(&self, action: &str, args: &[(&str, &str)]) -> Result<String, String> {
        Self::call(&self.avt, AVT, action, args)
    }
}

fn field(xml: &str, tag: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.descendants().find(|n| n.has_tag_name_local(tag)).and_then(|n| n.text()).map(|t| t.trim().to_string())
}

fn didl(l: &Load) -> String {
    let mut sub = String::new();
    if let Some(s) = &l.subs {
        let s = escape(s);
        sub = format!(
            "<res protocolInfo=\"http-get:*:text/srt:*\">{s}</res><sec:CaptionInfo sec:type=\"srt\">{s}</sec:CaptionInfo>\
             <sec:CaptionInfoEx sec:type=\"srt\">{s}</sec:CaptionInfoEx>"
        );
    }
    let feat = if l.seekable { "DLNA.ORG_OP=01;DLNA.ORG_CI=0" } else { "DLNA.ORG_OP=00;DLNA.ORG_CI=1" };
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" xmlns:sec=\"http://www.sec.co.kr/\">\
         <item id=\"0\" parentID=\"-1\" restricted=\"1\"><dc:title>{}</dc:title><upnp:class>object.item.videoItem.movie</upnp:class>\
         <res protocolInfo=\"http-get:*:{}:{feat}\" duration=\"{}\">{}</res>{sub}</item></DIDL-Lite>",
        escape(&l.title),
        l.mime,
        fmt_time(l.duration),
        escape(&l.url),
    )
}

impl Remote for Renderer {
    fn load(&mut self, l: &Load) -> Result<(), String> {
        let _ = self.avt("Stop", &[]); // many TVs refuse a new address while playing
        self.avt("SetAVTransportURI", &[("CurrentURI", &l.url), ("CurrentURIMetaData", &didl(l))])?;
        // Some TVs need a moment before they accept Play ("transition not available").
        let mut last = Ok(());
        for _ in 0..6 {
            last = self.play();
            if last.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        last
    }

    fn play(&mut self) -> Result<(), String> {
        self.avt("Play", &[("Speed", "1")]).map(drop)
    }

    fn pause(&mut self) -> Result<(), String> {
        self.avt("Pause", &[]).map(drop)
    }

    fn seek(&mut self, pos: f64) -> Result<(), String> {
        self.avt("Seek", &[("Unit", "REL_TIME"), ("Target", &fmt_time(pos))]).map(drop)
    }

    fn stop(&mut self) {
        let _ = self.avt("Stop", &[]);
    }

    fn volume(&mut self, v: f32) -> Result<(), String> {
        let Some(rc) = &self.rc else { return Ok(()) };
        let v = format!("{:.0}", v * 100.0);
        Self::call(rc, RC, "SetVolume", &[("Channel", "Master"), ("DesiredVolume", &v)]).map(drop)
    }

    fn status(&mut self) -> Result<Status, String> {
        let info = self.avt("GetTransportInfo", &[])?;
        let state = match field(&info, "CurrentTransportState").as_deref() {
            Some("PLAYING") => State::Playing,
            Some("PAUSED_PLAYBACK" | "PAUSED_RECORDING") => State::Paused,
            Some("TRANSITIONING") => State::Buffering,
            _ => State::Idle { error: field(&info, "CurrentTransportStatus").as_deref() == Some("ERROR_OCCURRED") },
        };
        let pos = match state {
            State::Idle { .. } => None,
            _ => self.avt("GetPositionInfo", &[]).ok().and_then(|x| field(&x, "RelTime")).and_then(|t| parse_time(&t)),
        };
        let volume = self
            .rc
            .as_ref()
            .and_then(|rc| Self::call(rc, RC, "GetVolume", &[("Channel", "Master")]).ok())
            .and_then(|x| field(&x, "CurrentVolume"))
            .and_then(|v| v.parse::<f32>().ok())
            .map(|v| (v / 100.0).clamp(0.0, 1.0));
        Ok(Status { state, pos, volume })
    }

    fn poll_every(&self) -> Duration {
        Duration::from_millis(900)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description() {
        let xml = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device>
            <friendlyName>Living room &amp; TV</friendlyName><manufacturer>LG</manufacturer><modelName>OLED55</modelName>
            <UDN>uuid:1</UDN><serviceList>
            <service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/rc</controlURL></service>
            <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>avt</controlURL></service>
            </serviceList></device></root>"#;
        let d = parse_description(xml, "http://10.0.0.5:1234/x/desc.xml", "10.0.0.5".parse().unwrap()).unwrap();
        assert_eq!(d.name, "Living room & TV");
        assert_eq!(d.model, "LG OLED55");
        let Target::Dlna { avt, rc } = d.target else { panic!() };
        assert_eq!(avt, "http://10.0.0.5:1234/x/avt");
        assert_eq!(rc.unwrap(), "http://10.0.0.5:1234/rc");
    }

    #[test]
    fn times() {
        assert_eq!(fmt_time(3725.9), "01:02:05");
        assert_eq!(parse_time("1:02:05.500"), Some(3725.5));
        assert_eq!(parse_time("NOT_IMPLEMENTED"), None);
    }

    #[test]
    fn metadata_is_valid_xml() {
        let l = Load {
            url: "http://h/a?b&c".into(),
            mime: "video/mp4".into(),
            title: "A <b> & \"c\"".into(),
            duration: 60.0,
            start: 0.0,
            seekable: true,
            subs: Some("http://h/s.srt".into()),
        };
        let x = didl(&l);
        assert_eq!(field(&x, "title").unwrap(), "A <b> & \"c\"");
        assert_eq!(field(&x, "res").unwrap(), "http://h/a?b&c");
    }
}
