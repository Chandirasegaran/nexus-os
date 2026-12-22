use shell_core::{icons::IconId, OS_NAME};

fn main() {
    println!(
        "{OS_NAME} File Explorer scaffold — using embedded {} ({} B)",
        IconId::Files.name(),
        IconId::Files.svg_bytes().len()
    );
}
