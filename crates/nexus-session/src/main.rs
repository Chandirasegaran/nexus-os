use shell_core::{config::NexusConfig, OS_NAME};

fn main() {
    let cfg = NexusConfig::default();
    println!(
        "{OS_NAME} session orchestrator — compositor={}, shell=[nexus-taskbar]",
        cfg.default_session
    );
}
