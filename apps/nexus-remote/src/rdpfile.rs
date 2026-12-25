//! `.rdp` files: lines of `key:type:value`. Only the keys below are read, all
//! others are ignored, and nothing in a file is ever run. A password in a file
//! (`password 51`) is not read: it is tied to the Windows computer that wrote
//! it.

use crate::store::{Computer, address};
use std::{io::Read as _, path::Path};

/// Real files are a few kilobytes.
const LIMIT: u64 = 64 * 1024;

pub fn open(path: &Path) -> Result<Computer, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("That file is too large to be a connection file.".into());
    }
    let mut computer = parse(&text(&bytes))?;
    computer.name = path
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(computer)
}

/// Windows writes UTF-16 with a mark in front; others write UTF-8.
fn text(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => {
            let units = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b));
            char::decode_utf16(units)
                .map(|c| c.unwrap_or('\u{FFFD}'))
                .collect()
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn parse(text: &str) -> Result<Computer, String> {
    let mut computer = Computer::new(0);
    let mut found = None;
    let mut port = None;
    for line in text.lines() {
        let mut parts = line.trim().splitn(3, ':');
        let (Some(key), Some(_), Some(value)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let value = value.trim();
        let plain =
            |v: &str| (v.len() <= 255 && !v.chars().any(char::is_control)).then(|| v.into());
        match key.to_ascii_lowercase().as_str() {
            "full address" => found = address(value),
            "server port" => port = value.parse().ok().filter(|&p: &u16| p != 0),
            "username" => computer.user = plain(value).unwrap_or_default(),
            "domain" => computer.domain = plain(value).unwrap_or_default(),
            "audiomode" => computer.sound = value == "0",
            "redirectclipboard" => computer.clipboard = value != "0",
            "prompt for credentials" => computer.ask = value == "1",
            _ => {}
        }
    }
    let (host, own) = found.ok_or("That file names no computer.")?;
    computer.host = host;
    computer.port = port.unwrap_or(own);
    Ok(computer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_known_keys_only() {
        let c = parse(
            "full address:s:pc.example:3390\r\nusername:s:ana\r\ndomain:s:WORK\r\n\
             audiomode:i:2\r\nredirectclipboard:i:0\r\nalternate shell:s:rm -rf /\r\n\
             password 51:b:0100\r\nprompt for credentials:i:1\r\nnonsense\r\n",
        )
        .unwrap();
        assert_eq!((c.host.as_str(), c.port), ("pc.example", 3390));
        assert_eq!((c.user.as_str(), c.domain.as_str()), ("ana", "WORK"));
        assert!(!c.sound && !c.clipboard && c.ask);
        assert_eq!(
            parse("server port:i:5000\nfull address:s:h").unwrap().port,
            5000
        );
        assert!(parse("username:s:ana").is_err());
        assert!(parse("full address:s:a b").is_err());
    }

    #[test]
    fn utf16() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(
            "full address:s:pc"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        assert_eq!(parse(&text(&bytes)).unwrap().host, "pc");
    }
}
