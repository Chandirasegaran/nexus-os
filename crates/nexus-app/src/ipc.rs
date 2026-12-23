//! One process hosts every window: later starts hand their command line to it
//! over a socket in the user's runtime folder.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    time::Duration,
};

pub fn socket_path(slug: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    // One per compositor, so that two sessions do not share windows.
    let display = std::env::var("WAYLAND_DISPLAY")
        .unwrap_or_default()
        .replace('/', "_");
    Some(dir.join(format!("nexus-{slug}-{display}.sock")))
}

pub enum Start {
    /// A running instance took the request.
    Sent,
    /// This process is now the one.
    Listen(UnixListener),
    Alone,
}

pub fn claim(path: Option<PathBuf>, args: &[String]) -> Start {
    let Some(path) = path else {
        return Start::Alone;
    };
    if send(&path, args).is_ok() {
        return Start::Sent;
    }
    // Nobody answered: the socket is left over.
    let _ = std::fs::remove_file(&path);
    match UnixListener::bind(&path) {
        Ok(l) => Start::Listen(l),
        // Another start won the race.
        Err(_) if send(&path, args).is_ok() => Start::Sent,
        Err(_) => Start::Alone,
    }
}

fn send(path: &Path, args: &[String]) -> io::Result<()> {
    let mut s = UnixStream::connect(path)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut line = serde_json::to_vec(args)?;
    line.push(b'\n');
    s.write_all(&line)?;
    let mut answer = String::new();
    BufReader::new(s).read_line(&mut answer)?;
    if answer.trim() == "ok" {
        Ok(())
    } else {
        Err(io::Error::other("refused"))
    }
}

pub fn serve(listener: UnixListener, mut got: impl FnMut(Vec<String>) + Send + 'static) {
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            if BufReader::new((&stream).take(1 << 16))
                .read_line(&mut line)
                .is_ok()
                && let Ok(args) = serde_json::from_str(&line)
            {
                got(args);
                let _ = stream.write_all(b"ok\n");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_start_hands_over() {
        let path = std::env::temp_dir().join(format!("nexus-app-test-{}.sock", std::process::id()));
        let Start::Listen(l) = claim(Some(path.clone()), &[]) else {
            panic!("first start must listen");
        };
        let (tx, rx) = std::sync::mpsc::channel();
        serve(l, move |a| {
            let _ = tx.send(a);
        });
        assert!(matches!(
            claim(Some(path.clone()), &["a b".into()]),
            Start::Sent
        ));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), ["a b"]);
        let _ = std::fs::remove_file(path);
    }
}
