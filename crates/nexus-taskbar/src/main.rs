use shell_core::{config::NexusConfig, icons::IconId, OS_NAME};

fn main() {
    let cfg = NexusConfig::default();
    println!(
        "{OS_NAME} taskbar scaffold — align={:?}, animations={}, icons={}",
        cfg.taskbar_align,
        cfg.animations_enabled,
        IconId::ALL.len()
    );
    println!("Ready to wire iced_layershell bottom panel.");
}
