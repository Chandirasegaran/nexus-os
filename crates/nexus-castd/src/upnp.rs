//! DLNA televisions: the description of a media renderer and the three
//! commands of its AVTransport service. All of it is text from the network.

use crate::{Result, http, net, text};
use std::net::SocketAddr;

const SERVICE: &str = "urn:schemas-upnp-org:service:AVTransport:1";
pub const RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";

#[derive(Debug, Clone, PartialEq)]
pub struct Renderer {
    pub name: String,
    pub address: SocketAddr,
    /// The path of the control address.
    pub control: String,
}

/// `http://a.b.c.d:port/path`, on the address that answered and nowhere else.
pub fn local_url(url: &str, from: std::net::IpAddr) -> Option<(SocketAddr, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".into()),
    };
    let address: SocketAddr = host.parse().ok()?;
    (address.ip() == from && net::private(from) && plain(&path)).then_some((address, path))
}

/// Fit for a request line.
fn plain(path: &str) -> bool {
    path.len() < 512 && path.bytes().all(|b| b.is_ascii_graphic())
}

/// A name from the network, fit to be shown.
pub fn shown(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !('\u{202a}'..='\u{202e}').contains(c))
        .take(64)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The description at `location`, which the device at `address` sent.
pub fn parse(xml: &str, location: &str, address: SocketAddr) -> Option<Renderer> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let tag = |node: roxmltree::Node, name: &str| {
        node.children()
            .find(|c| c.tag_name().name() == name)
            .and_then(|c| c.text())
            .map(|t| t.trim().to_string())
    };
    let name = doc
        .descendants()
        .find(|n| n.tag_name().name() == "friendlyName")
        .and_then(|n| n.text())
        .map(shown)?;
    let service = doc.descendants().find(|n| {
        n.tag_name().name() == "service" && tag(*n, "serviceType").as_deref() == Some(SERVICE)
    })?;
    let control = tag(service, "controlURL")?;
    let control = if control.starts_with("http") {
        let (to, path) = local_url(&control, address.ip())?;
        if to != address {
            return None;
        }
        path
    } else if control.starts_with('/') {
        control
    } else {
        let folder = location.rsplit_once('/').map_or("", |(f, _)| f);
        format!("{folder}/{control}")
    };
    (!name.is_empty() && plain(&control)).then_some(Renderer {
        name,
        address,
        control,
    })
}

pub fn describe(location: &str, from: std::net::IpAddr) -> Option<Renderer> {
    let (address, path) = local_url(location, from)?;
    let xml = http::fetch(address, "GET", &path, "", "").ok()?;
    parse(&xml, &path, address)
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The description of the one thing to be played.
pub fn didl(title: &str, url: &str, mime: &str) -> String {
    let class = match mime.split('/').next() {
        Some("audio") => "object.item.audioItem.musicTrack",
        Some("image") => "object.item.imageItem.photo",
        _ => "object.item.videoItem",
    };
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
         <item id=\"0\" parentID=\"-1\" restricted=\"1\"><dc:title>{}</dc:title>\
         <upnp:class>{class}</upnp:class>\
         <res protocolInfo=\"http-get:*:{mime}:DLNA.ORG_OP=01\">{}</res></item></DIDL-Lite>",
        escape(title),
        escape(url)
    )
}

fn soap(device: &Renderer, action: &str, arguments: &str) -> Result<String> {
    let body = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action} xmlns:u=\"{SERVICE}\"><InstanceID>0</InstanceID>{arguments}</u:{action}>\
         </s:Body></s:Envelope>"
    );
    let headers = format!(
        "Content-Type: text/xml; charset=\"utf-8\"\r\nSOAPACTION: \"{SERVICE}#{action}\"\r\n"
    );
    http::fetch(device.address, "POST", &device.control, &headers, &body)
        .map_err(|e| text(format!("{action}: {e}")))
}

pub fn load(device: &Renderer, title: &str, url: &str, mime: &str) -> Result<()> {
    let arguments = format!(
        "<CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
        escape(url),
        escape(&didl(title, url, mime))
    );
    soap(device, "SetAVTransportURI", &arguments)?;
    play(device)
}

pub fn play(device: &Renderer) -> Result<()> {
    soap(device, "Play", "<Speed>1</Speed>").map(|_| ())
}

pub fn pause(device: &Renderer) -> Result<()> {
    soap(device, "Pause", "").map(|_| ())
}

pub fn stop(device: &Renderer) -> Result<()> {
    soap(device, "Stop", "").map(|_| ())
}

/// `PLAYING`, `PAUSED_PLAYBACK`, `STOPPED`, ...
pub fn state(device: &Renderer) -> Result<String> {
    let answer = soap(device, "GetTransportInfo", "")?;
    let doc = roxmltree::Document::parse(&answer).map_err(text)?;
    doc.descendants()
        .find(|n| n.tag_name().name() == "CurrentTransportState")
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .ok_or_else(|| "no state".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answering_device_is_asked() {
        let from = "192.168.1.9".parse().unwrap();
        assert_eq!(
            local_url("http://192.168.1.9:49152/d.xml", from),
            Some(("192.168.1.9:49152".parse().unwrap(), "/d.xml".into()))
        );
        for bad in [
            "http://192.168.1.10:80/d.xml",
            "https://192.168.1.9:80/d.xml",
            "http://tv.local:80/d.xml",
            "http://192.168.1.9:80/a b",
            "file:///etc/passwd",
        ] {
            assert_eq!(local_url(bad, from), None, "{bad}");
        }
        let out = "8.8.8.8".parse().unwrap();
        assert_eq!(local_url("http://8.8.8.8:80/", out), None);
    }

    #[test]
    fn a_description_gives_name_and_control() {
        let xml = format!(
            "<root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device>\
             <friendlyName>Hall\u{202e} TV</friendlyName><serviceList><service>\
             <serviceType>{SERVICE}</serviceType><controlURL>ctl</controlURL>\
             </service></serviceList></device></root>"
        );
        let at = "192.168.1.9:80".parse().unwrap();
        let tv = parse(&xml, "/a/d.xml", at).unwrap();
        assert_eq!(
            (tv.name.as_str(), tv.control.as_str()),
            ("Hall TV", "/a/ctl")
        );
        // A control address elsewhere is refused.
        let away = xml.replace(">ctl<", ">http://192.168.1.1:80/x<");
        assert_eq!(parse(&away, "/d.xml", at), None);
        assert_eq!(parse("<root", "/", at), None);
    }
}
