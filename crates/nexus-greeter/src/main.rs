use shell_core::{icons::IconId, theme::ThemeTokens, GREETER_NAME, OS_NAME};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mock_mode = args.iter().any(|a| a == "--mock");
    let theme = ThemeTokens::DARK;

    println!(
        "{GREETER_NAME} ({OS_NAME}) — {} icons embedded ({} bytes)",
        IconId::ALL.len(),
        IconId::total_bundle_bytes()
    );
    println!(
        "Theme: {:?} | accent={} | anim={}ms | mode={}",
        theme.appearance,
        theme.accent_hex,
        theme.anim_hover_ms,
        if mock_mode { "mock" } else { "greetd" }
    );
    println!("Ready to wire iced UI + greetd_ipc socket.");
}
