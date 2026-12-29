//! The watcher without the shell: says on the output what the shell would
//! show. For trying the limits in a virtual machine.

use nexus_memory::{Event, Files, Watcher};

fn main() -> std::io::Result<()> {
    let start = std::time::Instant::now();
    let _watcher = Watcher::start(Files::from_env(), move |event: Event| {
        println!("{:.1} {event:?}", start.elapsed().as_secs_f64());
    })?;
    loop {
        std::thread::park();
    }
}
