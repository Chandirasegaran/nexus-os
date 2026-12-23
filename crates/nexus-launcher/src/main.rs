use nexus_launcher::parse_desktop_entry;
use shell_core::OS_NAME;

fn main() {
    let sample = "[Desktop Entry]\nType=Application\nName=Nexus Files\nExec=nexus-files %U\n";
    let parsed = parse_desktop_entry(sample).expect("valid desktop entry");
    println!(
        "{OS_NAME} launcher ready — sample app: {} ({})",
        parsed.name, parsed.exec
    );
}
