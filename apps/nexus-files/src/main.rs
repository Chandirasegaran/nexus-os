use nexus_files::{format_size, sha256_hex};
use shell_core::{icons::IconId, OS_NAME};

fn main() {
    let sample_hash = sha256_hex(b"NexusOS");
    println!(
        "{OS_NAME} File Explorer — icon={} ({}), sha256(NexusOS)={}",
        IconId::Files.name(),
        format_size(IconId::Files.svg_bytes().len() as u64),
        &sample_hash[..16]
    );
}
