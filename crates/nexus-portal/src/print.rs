//! `org.freedesktop.impl.portal.Print`: PreparePrint and Print. Nothing is
//! printed or saved without the print window; the document goes to CUPS or to
//! the file the person chose, and nowhere else.

use crate::{
    filechooser,
    frontend::{self, Asking, CANCELLED, FAILED, OK, Options, Results, lock, value},
};
use nexus_portal::{
    asker,
    picker::{PickerMode, clean_text, path_from_bytes, sanitize_save_name},
    printing::{MAX_IPC_BYTES, PrintAnswer, PrintRequest},
};
use nexus_print::{Cups, MAX_DOCUMENT, words};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    os::fd::AsFd,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Mutex,
};
use zbus::{
    ObjectServer,
    message::Header,
    zvariant::{Fd, ObjectPath, Value},
};

/// Tokens waiting for their document.
const MAX_PENDING: usize = 16;

/// What the person chose.
#[derive(Debug, Clone)]
struct Chosen {
    answer: PrintAnswer,
    /// Where to save, when no printer was chosen.
    path: Option<PathBuf>,
}

#[derive(Default)]
pub struct Print {
    pending: Mutex<HashMap<u32, (String, Chosen)>>,
}

fn setting<'a>(settings: &'a Options<'_>, key: &str) -> Option<&'a str> {
    settings
        .get(key)
        .and_then(|v| v.downcast_ref::<&str>().ok())
}

fn run_window(asking: &Asking, request: &PrintRequest) -> Option<PrintAnswer> {
    let json = serde_json::to_vec(request).ok()?;
    let program = std::env::current_exe()
        .ok()?
        .with_file_name("nexus-portal-print");
    let mut child = Command::new(program)
        .arg("--standalone")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .inspect_err(|err| eprintln!("cannot show the print window: {err}"))
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&json);
    }
    let out = child.stdout.take()?;
    *lock(asking) = Some(child);
    let mut answer = String::new();
    let _ = out.take(MAX_IPC_BYTES).read_to_string(&mut answer);
    let status = lock(asking).take()?.wait().ok()?;
    status
        .success()
        .then(|| serde_json::from_str(answer.lines().next()?).ok())
        .flatten()
}

/// A choice made at PreparePrint, for the document that now arrives: the
/// program has drawn only the chosen pages, so CUPS must not pick them again.
/// Copies stay ours.
fn after_drawing(mut chosen: Chosen) -> Chosen {
    chosen.answer.pages.clear();
    chosen
}

/// The print window and, for a PDF, where to put it.
async fn choose(
    asking: &Asking,
    who: &asker::Asker,
    parent_window: &str,
    request: PrintRequest,
) -> Option<Chosen> {
    let title = request.title.clone();
    let window = asking.clone();
    let answer = blocking::unblock(move || run_window(&window, &request)).await?;
    let mut path = None;
    if answer.printer.is_none() {
        let mut name = sanitize_save_name(&title.replace('/', " "));
        if name.is_empty() {
            name = "Document".into();
        }
        let stem = name.rsplit_once('.').map_or(name.as_str(), |x| x.0);
        let stem: String = stem.chars().take(60).collect();
        let picker = filechooser::build_request(
            PickerMode::SaveFile {
                current_name: format!("{stem}.pdf"),
            },
            who,
            parent_window,
            "Save as PDF",
            "Save as PDF",
            "Save",
            &Options::new(),
        );
        let picked = filechooser::run_picker(asking, &picker).await?;
        path = Some(path_from_bytes(picked.paths.first()?));
    }
    Some(Chosen { answer, path })
}

fn request(who: &asker::Asker, title: &str, settings: &Options<'_>) -> PrintRequest {
    let title = clean_text(title, 100);
    PrintRequest {
        title: if title.is_empty() {
            "Document".into()
        } else {
            title
        },
        app_name: clean_text(&who.name, 60),
        printer: setting(settings, "printer").map(|s| clean_text(s, 127)),
        paper: setting(settings, "paper-format").map(|s| clean_text(s, 80)),
        copies: setting(settings, "n-copies")
            .and_then(|s| s.parse().ok())
            .unwrap_or(1),
        rendered: false,
    }
}

fn put(into: &mut HashMap<String, Value<'static>>, key: &str, v: impl Into<Value<'static>>) {
    into.insert(key.into(), v.into());
}

/// The settings and page setup the program draws its pages with.
fn prepared(
    chosen: &Chosen,
    settings: &Options<'_>,
    page_setup: &Options<'_>,
) -> (
    HashMap<String, Value<'static>>,
    HashMap<String, Value<'static>>,
) {
    let a = &chosen.answer;
    let keep = |from: &Options<'_>| {
        from.iter()
            .take(64)
            .filter_map(|(k, v)| {
                let v = v.try_to_owned().ok()?;
                Some(((*k).to_owned(), Value::from(v)))
            })
            .collect::<HashMap<_, _>>()
    };
    let mut s = keep(settings);
    let mut page = keep(page_setup);

    // The PWG name without its size, as GTK names papers.
    let paper = a.paper.rsplit_once('_').map_or(a.paper.as_str(), |x| x.0);
    if let Some((w, h)) = words::paper_size(&a.paper) {
        put(&mut s, "paper-format", paper.to_owned());
        put(&mut page, "Name", paper.to_owned());
        put(
            &mut page,
            "PPDName",
            words::paper(&a.paper).replace(' ', ""),
        );
        put(&mut page, "DisplayName", words::paper(&a.paper));
        put(&mut page, "Width", w);
        put(&mut page, "Height", h);
        for side in ["MarginTop", "MarginBottom", "MarginLeft", "MarginRight"] {
            page.entry(side.into()).or_insert(Value::from(5.0));
        }
        page.entry("Orientation".into())
            .or_insert(Value::from("portrait"));
    }
    match &a.printer {
        Some(printer) => put(&mut s, "printer", printer.clone()),
        None => {
            put(&mut s, "output-file-format", "pdf");
        }
    }
    put(&mut s, "n-copies", a.copies.to_string());
    if a.pages.is_empty() {
        put(&mut s, "print-pages", "all");
        s.remove("page-ranges");
    } else {
        // GTK counts pages from 0.
        let ranges: Vec<String> = a
            .pages
            .iter()
            .map(|(x, y)| format!("{}-{}", x - 1, y - 1))
            .collect();
        put(&mut s, "print-pages", "ranges");
        put(&mut s, "page-ranges", ranges.join(","));
    }
    if let Some(sides) = &a.sides {
        let duplex = match sides.as_str() {
            "two-sided-long-edge" => "horizontal",
            "two-sided-short-edge" => "vertical",
            _ => "simplex",
        };
        put(&mut s, "duplex", duplex);
    }
    if let Some(color) = a.color {
        put(&mut s, "use-color", color.to_string());
    }
    (s, page)
}

/// The document as a file of its own length, no longer than the limit.
fn document(fd: File) -> Result<(File, u64), String> {
    let meta = fd.metadata().map_err(|e| e.to_string())?;
    let large = || "The document is too large to print".to_owned();
    let mut source = fd;
    if meta.is_file() {
        if meta.len() > MAX_DOCUMENT {
            return Err(large());
        }
        source.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        return Ok((source, meta.len()));
    }
    // A pipe: kept in memory's file, not on disk, while it is read.
    let memory = rustix::fs::memfd_create("print", rustix::fs::MemfdFlags::CLOEXEC)
        .map_err(|e| e.to_string())?;
    let mut copy = File::from(memory);
    let n = io::copy(&mut source.take(MAX_DOCUMENT + 1), &mut copy).map_err(|e| e.to_string())?;
    if n > MAX_DOCUMENT {
        return Err(large());
    }
    copy.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    Ok((copy, n))
}

/// Print or save.
fn deliver(chosen: &Chosen, title: &str, fd: File) -> Result<(), String> {
    let (mut file, length) = document(fd)?;
    let mut start = [0; 4];
    let got = file.read(&mut start).map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let format = match &start[..got] {
        b"%PDF" => "application/pdf",
        [b'%', b'!', ..] => "application/postscript",
        _ => "application/octet-stream",
    };
    // No longer than it was said to be, should it still grow.
    let mut source = file.take(length);
    let a = &chosen.answer;
    if let Some(path) = &chosen.path {
        if format != "application/pdf" {
            return Err("The program did not make a PDF".into());
        }
        let mut part = path.clone().into_os_string();
        part.push(format!(".{}.part", std::process::id()));
        let part = PathBuf::from(part);
        let written = (|| {
            let mut out = File::options().write(true).create_new(true).open(&part)?;
            io::copy(&mut source, &mut out)?;
            out.sync_all()?;
            std::fs::rename(&part, path)
        })();
        return written.map_err(|e| {
            let _ = std::fs::remove_file(&part);
            format!("Not saved: {e}")
        });
    }
    let Some(printer) = &a.printer else {
        return Err("No printer was chosen".into());
    };
    let options = nexus_print::Options {
        copies: a.copies,
        pages: a.pages.clone(),
        media: Some(a.paper.clone()).filter(|p| !p.is_empty()),
        sides: a.sides.clone(),
        color: a.color,
    };
    Cups::new()
        .print(printer, &mut source, length, format, title, &options)
        .map(drop)
        .map_err(|e| e.to_string())
}

/// A failure is said, since the program that asked shows nothing.
async fn tell(bus: &zbus::Connection, why: &str) {
    eprintln!("print: {why}");
    let hints: HashMap<&str, Value<'_>> = HashMap::new();
    let _ = bus
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "Printing",
                0u32,
                "printer",
                "Not printed",
                why,
                Vec::<&str>::new(),
                hints,
                -1i32,
            ),
        )
        .await;
}

fn token() -> u32 {
    let mut b = [0; 4];
    let _ = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    u32::from_ne_bytes(b).max(1)
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Print")]
impl Print {
    #[allow(clippy::too_many_arguments)]
    async fn prepare_print(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        parent_window: &str,
        title: &str,
        settings: Options<'_>,
        page_setup: Options<'_>,
        _options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let who = asker::identify(bus, app_id, handle.as_str()).await;
        let ask = request(&who, title, &settings);
        let chosen = frontend::with_request(server, &handle, async |asking| {
            choose(&asking, &who, parent_window, ask).await
        })
        .await;
        let Some(chosen) = chosen else {
            return (CANCELLED, Results::new());
        };
        let (s, page) = prepared(&chosen, &settings, &page_setup);
        let token = token();
        {
            let mut pending = lock(&self.pending);
            if pending.len() >= MAX_PENDING {
                pending.clear();
            }
            pending.insert(token, (app_id.to_owned(), chosen));
        }
        let mut results = Results::new();
        for (key, v) in [
            ("settings", value(s)),
            ("page-setup", value(page)),
            ("token", value(token)),
        ] {
            if let Some(v) = v {
                results.insert(key, v);
            }
        }
        (OK, results)
    }

    #[allow(clippy::too_many_arguments)]
    async fn print(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        parent_window: &str,
        title: &str,
        fd: Fd<'_>,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let Ok(file) = fd.as_fd().try_clone_to_owned().map(File::from) else {
            return (FAILED, Results::new());
        };
        // A token is good once, and for the program it was made for.
        let known = frontend::option_u32(&options, "token").and_then(|t| {
            let mut pending = lock(&self.pending);
            pending
                .get(&t)
                .is_some_and(|p| p.0 == app_id)
                .then(|| pending.remove(&t))?
        });
        let chosen = match known {
            Some((_, chosen)) => Some(after_drawing(chosen)),
            None => {
                let who = asker::identify(bus, app_id, handle.as_str()).await;
                let ask = PrintRequest {
                    rendered: true,
                    ..request(&who, title, &Options::new())
                };
                frontend::with_request(server, &handle, async |asking| {
                    choose(&asking, &who, parent_window, ask).await
                })
                .await
            }
        };
        let Some(chosen) = chosen else {
            return (CANCELLED, Results::new());
        };
        let title = clean_text(title, 100);
        match blocking::unblock(move || deliver(&chosen, &title, file)).await {
            Ok(()) => (OK, Results::new()),
            Err(why) => {
                tell(bus, &why).await;
                (FAILED, Results::new())
            }
        }
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_chosen_becomes_gtk_settings() {
        let chosen = Chosen {
            answer: PrintAnswer {
                printer: Some("Desk".into()),
                copies: 2,
                pages: vec![(1, 3), (5, 5)],
                paper: "iso_a4_210x297mm".into(),
                sides: Some("two-sided-long-edge".into()),
                color: Some(false),
            },
            path: None,
        };
        let (s, page) = prepared(&chosen, &Options::new(), &Options::new());
        assert_eq!(s["page-ranges"], Value::from("0-2,4-4"));
        assert_eq!(s["duplex"], Value::from("horizontal"));
        assert_eq!(s["use-color"], Value::from("false"));
        assert_eq!(s["paper-format"], Value::from("iso_a4"));
        assert_eq!(page["Width"], Value::from(210.0));
    }

    #[test]
    fn drawn_pages_are_not_picked_twice() {
        let chosen = Chosen {
            answer: PrintAnswer {
                copies: 2,
                pages: vec![(2, 3)],
                ..PrintAnswer::default()
            },
            path: None,
        };
        let drawn = after_drawing(chosen);
        assert_eq!(drawn.answer.pages, []);
        assert_eq!(drawn.answer.copies, 2);
    }

    #[test]
    fn a_pipe_and_a_file_are_read_and_a_pdf_is_saved() {
        let (read, mut write) = std::io::pipe().unwrap();
        write.write_all(b"%PDF-1.4 x").unwrap();
        drop(write);
        let dir = std::env::temp_dir().join(format!("nx-print-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.pdf");
        let chosen = Chosen {
            answer: PrintAnswer::default(),
            path: Some(path.clone()),
        };
        deliver(&chosen, "t", File::from(std::os::fd::OwnedFd::from(read))).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.4 x");
        // Not a PDF: nothing is written over it.
        let text = dir.join("text");
        std::fs::write(&text, "hello").unwrap();
        assert!(deliver(&chosen, "t", File::open(&text).unwrap()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.4 x");
        let _ = std::fs::remove_dir_all(dir);
    }
}
