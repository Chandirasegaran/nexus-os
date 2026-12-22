use nexus_greeter::{BioMethod, GreeterMode, GreeterState};
use shell_core::{icons::IconId, theme::ThemeTokens, GREETER_NAME, OS_NAME};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = if args.iter().any(|a| a == "--lock") {
        GreeterMode::LockScreen
    } else {
        GreeterMode::Login
    };
    let mut g = GreeterState::new(mode, vec!["user".into()]);
    let theme = ThemeTokens::DARK;
    let face_ready = g.start_biometric_scan(BioMethod::IrFace);

    println!(
        "{GREETER_NAME} ({OS_NAME}) — mode={:?}, user={}, face_scan={}, icons={} ({} B), accent={}",
        g.mode,
        g.current_user(),
        face_ready,
        IconId::ALL.len(),
        IconId::total_bundle_bytes(),
        theme.accent_hex
    );
}
