//! Against a real RDP server; `tools/dev/rdp-xrdp.sh` starts one in a
//! container and runs this.

use super::*;
use iced::futures::StreamExt as _;
use ironrdp::input::{MouseButton, MousePosition};
use std::time::{Duration, Instant};

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn target() -> Target {
    Target {
        host: var("NX_RDP_HOST").expect("NX_RDP_HOST"),
        port: var("NX_RDP_PORT")
            .and_then(|p| p.parse().ok())
            .unwrap_or(3389),
        user: var("NX_RDP_USER").expect("NX_RDP_USER"),
        domain: None,
        password: var("NX_RDP_PASSWORD").expect("NX_RDP_PASSWORD"),
        width: 1024,
        height: 768,
        scale: 100,
        sound: true,
        clipboard: true,
        trust: None,
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let from = Instant::now();
    while !done() {
        assert!(from.elapsed() < Duration::from_secs(30), "no {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn next(events: &mut mpsc::UnboundedReceiver<Event>) -> Option<Event> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(events.next())
}

fn ended(mut events: mpsc::UnboundedReceiver<Event>) -> End {
    while let Some(event) = next(&mut events) {
        if let Event::Ended(end) = event {
            return end;
        }
    }
    panic!("the thread ended without a word");
}

#[test]
#[ignore = "needs a server"]
fn certificate_picture_keyboard_mouse_resize() {
    let typed = var("NX_RDP_TYPED").expect("NX_RDP_TYPED");
    let typed = || std::fs::read_to_string(&typed).unwrap_or_default();

    // Nothing stored: the fingerprint comes back and nothing else happens.
    let (_link, events) = connect(target());
    let End::Certificate { seen, changed } = ended(events) else {
        panic!("the certificate was not asked about");
    };
    assert!(!changed);
    assert_eq!(seen.fingerprint.len(), 32 * 3 - 1);
    println!("certificate {} nla={}", seen.fingerprint, seen.nla);

    // Another one stored: a warning, again with nothing sent.
    let mut wrong = target();
    wrong.trust = Some(Trust {
        fingerprint: "00".into(),
        nla: seen.nla,
    });
    let (_link, events) = connect(wrong);
    assert_eq!(
        ended(events),
        End::Certificate {
            seen: seen.clone(),
            changed: true
        }
    );
    // NLA stored, not offered now: also a change.
    if !seen.nla {
        let mut wrong = target();
        wrong.trust = Some(Trust {
            nla: true,
            ..seen.clone()
        });
        let (_link, events) = connect(wrong);
        assert!(matches!(
            ended(events),
            End::Certificate { changed: true, .. }
        ));
    }

    let mut accepted = target();
    accepted.trust = Some(seen);
    let (link, mut events) = connect(accepted);
    let first = next(&mut events);
    assert!(matches!(first, Some(Event::Connected)), "{first:?}");

    // The session's terminal paints: many colours are not needed, only that
    // something is there that is not one flat colour.
    let size = || {
        let s = link.screen.lock().unwrap();
        (s.width, s.height)
    };
    let varied = || {
        let s = link.screen.lock().unwrap();
        s.rgba.len() > 4 && s.rgba.as_chunks::<4>().0.iter().any(|p| p != &s.rgba[..4])
    };
    wait("session", || var_ready(&typed()) && varied());
    assert_eq!(size(), (1024, 768));

    use iced::keyboard::key::Code;
    let press = |code: Code| {
        let key = scancode(code).unwrap();
        link.send(Command::Input(vec![Operation::KeyPressed(key)]));
        link.send(Command::Input(vec![Operation::KeyReleased(key)]));
    };
    for code in [Code::KeyN, Code::KeyE, Code::KeyX, Code::KeyU, Code::KeyS] {
        press(code);
    }
    press(Code::Enter);
    wait("typed text", || typed().contains("nexus"));

    link.send(Command::Input(vec![Operation::MouseMove(MousePosition {
        x: 100,
        y: 100,
    })]));
    link.send(Command::Input(vec![
        Operation::MouseButtonPressed(MouseButton::Left),
        Operation::MouseButtonReleased(MouseButton::Left),
    ]));
    press(Code::Enter);
    // The terminal reports the click as an escape sequence.
    wait("click", || typed().contains("^[[M"));

    link.send(Command::Resize {
        width: 1280,
        height: 720,
        scale: 100,
    });
    wait("new size", || size() == (1280, 720));
    wait("picture at the new size", varied);

    link.send(Command::Leave);
    assert_eq!(ended(events), End::Left);
}

/// The terminal in the session writes this line first.
fn var_ready(typed: &str) -> bool {
    typed.starts_with("ready")
}

/// Against `nexus-remoted`, driven by tools/dev/smoke/remote-desktop*.sh: one
/// command a line from the pipe NX_RDP_COMMANDS, what happens on standard
/// output.
#[test]
#[ignore = "needs nexus-remoted"]
fn driven() {
    use std::io::BufRead as _;

    let commands = var("NX_RDP_COMMANDS").expect("NX_RDP_COMMANDS");
    let trust = var("NX_RDP_TRUST").map(|fingerprint| Trust {
        fingerprint,
        nla: true,
    });
    let (link, mut events) = connect(Target { trust, ..target() });
    let screen = link.screen.clone();
    let told = std::thread::spawn(move || {
        while let Some(event) = next(&mut events) {
            match event {
                Event::Connected => println!("connected"),
                Event::Picture => drop(screen.lock().unwrap().changes()),
                Event::Clipboard(text) => println!("clipboard {text}"),
                Event::Ended(end) => {
                    println!("ended {end:?}");
                    std::process::exit(0);
                }
            }
        }
    });
    let pipe = std::io::BufReader::new(std::fs::File::open(commands).unwrap());
    for line in pipe.lines() {
        let line = line.unwrap();
        let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
        match word {
            // As characters, the way a tablet's keyboard sends them.
            "type" => {
                for c in rest.chars() {
                    link.send(Command::Input(vec![
                        Operation::UnicodeKeyPressed(c),
                        Operation::UnicodeKeyReleased(c),
                    ]));
                }
            }
            // As a key, by its place on the board.
            "enter" => {
                let key = scancode(iced::keyboard::key::Code::Enter).unwrap();
                link.send(Command::Input(vec![Operation::KeyPressed(key)]));
                link.send(Command::Input(vec![Operation::KeyReleased(key)]));
            }
            "paste" => link.send(Command::Clipboard(rest.to_owned())),
            "shot" => {
                let s = link.screen.lock().unwrap();
                let mut out = format!("P6 {} {} 255\n", s.width, s.height).into_bytes();
                for pixel in s.rgba.as_chunks::<4>().0 {
                    out.extend_from_slice(&pixel[..3]);
                }
                std::fs::write(rest, out).unwrap();
            }
            "leave" => link.send(Command::Leave),
            _ => panic!("what is {word}"),
        }
    }
    drop(link);
    told.join().unwrap();
}
