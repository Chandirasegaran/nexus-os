//! A share that stays open, through the portal's own capture client, for the
//! smoke tests: `share screen NAME` or `share window APP_ID`. Each line of its
//! input is a file, to which the last picture received is written as PPM; it
//! then prints `saved WIDTHxHEIGHT PICTURES`.

use nexus_portal::{
    Target,
    capture::{Client, Event, Result},
};
use std::{io::Write, os::fd::AsFd};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [kind, name] = args.as_slice() else {
        return Err("usage: share screen|window NAME".into());
    };
    let mut client = Client::connect()?;
    let target = match kind.as_str() {
        "screen" => Target::Screen { name: name.clone() },
        _ => {
            let window = client.windows().into_iter().find(|w| w.app_id == *name);
            let window = window.ok_or("no such window")?;
            Target::Window {
                id: window.id,
                title: window.title,
                app_id: window.app_id,
            }
        }
    };
    let stream = client.open(&target, true)?;
    client.request(stream);
    let input = std::io::stdin();
    let mut last: (i32, i32, Vec<u8>) = (0, 0, Vec::new());
    let mut pictures = 0u64;
    loop {
        for event in client.wait(Some(input.as_fd()))? {
            match event {
                Event::Ready(i) => {
                    if let Some((w, h, data)) = client.picture(i) {
                        last = (w, h, data.to_vec());
                        pictures += 1;
                    }
                    client.request(i);
                }
                Event::Stopped(_) => return Ok(()),
                Event::Windows => {}
                Event::Cancelled => {
                    let mut line = [0u8; 4096];
                    let n = rustix::io::read(&input, &mut line)?;
                    if n == 0 {
                        return Ok(());
                    }
                    let path = std::str::from_utf8(&line[..n])?.trim_end();
                    let (w, h, data) = &last;
                    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
                    for p in data.as_chunks::<4>().0 {
                        out.extend_from_slice(&[p[2], p[1], p[0]]);
                    }
                    std::fs::write(path, out)?;
                    println!("saved {w}x{h} {pictures}");
                    std::io::stdout().flush()?;
                }
            }
        }
    }
}
