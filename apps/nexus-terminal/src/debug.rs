//! A socket the tests use to read the app's state. Off unless
//! `NEXUS_TERMINAL_DEBUG` names a path.

use crate::{
    app::{App, DRAWS, Msg, Overlay, STATS},
    chrome,
    layout::Node,
    shortcuts::ACTIONS,
};
use iced::Task;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    path::PathBuf,
    sync::{atomic::Ordering, mpsc},
    time::Duration,
};

pub fn serve(path: PathBuf) {
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else {
        eprintln!("nexus-terminal: cannot listen on {}", path.display());
        return;
    };
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).is_err() {
                continue;
            }
            let (tx, rx) = mpsc::channel();
            crate::app::send(Msg::Debug(line.trim().to_string(), tx));
            if let Ok(answer) = rx.recv_timeout(Duration::from_secs(10)) {
                let _ = stream.write_all(answer.as_bytes());
                let _ = stream.write_all(b"\n");
            }
        }
    });
}

fn overlay_name(o: Option<&Overlay>) -> &'static str {
    match o {
        None => "",
        Some(Overlay::Menu) => "menu",
        Some(Overlay::Context { .. }) => "context",
        Some(Overlay::TabMenu(_)) => "tabmenu",
        Some(Overlay::Rename(..)) => "rename",
        Some(Overlay::Confirm { .. }) => "confirm",
        Some(Overlay::Paste { .. }) => "paste",
        Some(Overlay::Overview(_)) => "overview",
        Some(Overlay::Prefs { .. }) => "prefs",
        Some(Overlay::Shortcuts) => "shortcuts",
        Some(Overlay::Details(_)) => "details",
        Some(Overlay::Containers(_)) => "containers",
    }
}

fn tree(node: &Node) -> Value {
    match node {
        Node::Leaf(id) => json!(id),
        Node::Split {
            side_by_side,
            first,
            second,
        } => {
            json!({ "side_by_side": side_by_side, "of": [tree(first), tree(second)] })
        }
    }
}

fn pss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/smaps_rollup")
        .unwrap_or_default()
        .lines()
        .find_map(|l| {
            l.strip_prefix("Pss:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .unwrap_or(0)
}

fn state(app: &App) -> Value {
    let windows: Vec<Value> = app
        .windows
        .values()
        .map(|w| {
            let widths = chrome::tab_widths(w);
            let mut x = chrome::STRIP_LEFT;
            let tabs: Vec<Value> = w
                .tabs
                .list
                .iter()
                .zip(widths)
                .map(|(t, width)| {
                    let at = x;
                    x += width + chrome::TAB_GAP;
                    json!({
                        "id": t.id,
                        "title": chrome::tab_title(app, t.id, w.id),
                        "pinned": t.pinned,
                        "focus": t.focus,
                        "panes": t.root.leaves(),
                        "tree": tree(&t.root),
                        "x": at,
                        "width": width,
                        "attention": w.attention.contains(&t.id),
                    })
                })
                .collect();
            json!({
                "active": w.tabs.active,
                "tabs": tabs,
                "plus_x": x,
                "width": w.size.width,
                "height": w.size.height,
                "scale": w.scale,
                "zoom": w.zoom,
                "fullscreen": w.fullscreen,
                "focused": w.focused,
                "search": w.search,
                "overlay": overlay_name(w.overlay.as_ref()),
                "toast": w.toast.as_ref().map(|t| t.0.clone()),
            })
        })
        .collect();
    let focused = app
        .windows
        .values()
        .find(|w| w.focused)
        .or_else(|| app.windows.values().next())
        .and_then(|w| w.tabs.current().map(|t| (w.id, t.focus)));
    let pane = focused.and_then(|(w, id)| {
        let origin = chrome::pane_origin(app, w, id);
        let p = app.panes.get(&id)?;
        let (cols, rows) = p.session.size();
        let cursor = p.frame.cursor.as_ref().map(|c| json!([c.x, c.y]));
        Some(json!({
            "id": id,
            "cols": cols,
            "rows": rows,
            "x": origin.x + p.frame.padding.0,
            "y": origin.y + p.frame.padding.1,
            "cell_w": p.frame.cell.width,
            "cell_h": p.frame.cell.height,
            "cursor": cursor,
            "cursor_row": p.frame.cursor.as_ref().map(|c| (c.y / p.frame.cell.height.max(1.0)).round()),
            "pos": p.pos,
            "history": p.history(),
            "selection": p.selection(),
            "kind": format!("{:?}", p.kind()),
            "program": p.running.name,
            "cwd": p.session.front_cwd(),
            "profile": p.profile,
            "container": p.container.as_ref().map(|c| c.name.clone()),
            "read_only": p.read_only,
            "matches": p.search.matches.len(),
            "match": p.search.current,
            "search_error": p.search.error,
            "hover": p.hover.as_ref().map(|h| h.2.clone()),
            "bytes": p.ran,
        }))
    });
    json!({
        "windows": windows,
        "pane": pane,
        "panes": app.panes.len(),
        "font_px": app.font_px(0),
        "dark": app.dark(),
        "config_error": app.config_error,
    })
}

pub fn answer(app: &mut App, command: &str) -> (String, Task<Msg>) {
    let (verb, rest) = command.split_once(' ').unwrap_or((command, ""));
    let mut task = Task::none();
    let answer = match verb {
        "state" => state(app).to_string(),
        "text" => app
            .windows
            .values()
            .find(|w| w.focused)
            .or_else(|| app.windows.values().next())
            .and_then(|w| w.tabs.current())
            .and_then(|t| app.panes.get(&t.focus))
            .map(|p| p.text().join("\n"))
            .unwrap_or_default(),
        "stats" => {
            let s = crate::session::lock(&STATS);
            json!({
                "draws": DRAWS.load(Ordering::Relaxed),
                "latency_us": s.latency,
                "gaps_us": s.gaps,
                "pss_kb": pss_kb(),
            })
            .to_string()
        }
        "clear" => {
            crate::app::clear_stats();
            "ok".into()
        }
        // For actions with no default key.
        "action" => {
            let target = app
                .windows
                .values()
                .find(|w| w.focused)
                .or_else(|| app.windows.values().next());
            match (ACTIONS.iter().find(|a| a.1 == rest), target.map(|w| w.id)) {
                (Some(a), Some(w)) => {
                    task = app.act(w, a.0);
                    "ok".into()
                }
                _ => "unknown".into(),
            }
        }
        _ => "unknown".into(),
    };
    (answer, task)
}
