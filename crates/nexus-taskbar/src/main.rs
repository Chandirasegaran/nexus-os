use nexus_taskbar::{Flyout, TaskbarState};
use shell_core::{icons::IconId, OS_NAME};

fn main() {
    let mut tb = TaskbarState::default();
    tb.toggle_flyout(Flyout::Start);
    println!(
        "{OS_NAME} taskbar ready — align={:?}, pinned={}, icons={}, open_flyout={:?}",
        tb.align,
        tb.pinned.len(),
        IconId::ALL.len(),
        tb.open_flyout
    );
}
