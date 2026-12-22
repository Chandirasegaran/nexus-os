use nexus_session::default_shell_daemons;
use shell_core::{config::NexusConfig, OS_NAME};

fn main() {
    let cfg = NexusConfig::default();
    let daemons: Vec<String> = default_shell_daemons().into_iter().map(|d| d.name).collect();
    println!(
        "{OS_NAME} session orchestrator — compositor={}, daemons={:?}",
        cfg.default_session, daemons
    );
}
