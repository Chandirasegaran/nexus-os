//! The watcher without the shell, for trying it in a virtual machine: says on
//! the output what the shell would show. The arguments are processes that have
//! a window, as the window manager would tell of them.

use nexus_memory::{Command, Event, Files, Watcher, Window};

fn main() -> std::io::Result<()> {
    let start = std::time::Instant::now();
    let watcher = Watcher::start(Files::from_env(), move |event: Event| {
        println!("{:.1} {event:?}", start.elapsed().as_secs_f64());
    })?;
    let windows = std::env::args().skip(1).filter_map(|a| {
        Some(Window {
            pid: a.parse().ok()?,
            app_id: "hog".into(),
        })
    });
    watcher.send(Command::Windows(windows.collect()));
    loop {
        std::thread::park();
    }
}
