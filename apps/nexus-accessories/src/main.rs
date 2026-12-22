use nexus_accessories::{clock::Timer, disks::classify_smart, notes::NoteBuffer};
use shell_core::OS_NAME;

fn main() {
    let n = NoteBuffer::new("Welcome", "NexusOS accessories ready");
    let t = Timer::new(60);
    println!(
        "{OS_NAME} Accessories — notes words={}, timer={}s, smart={:?}",
        n.word_count(), t.remaining_secs, classify_smart(0, 35)
    );
}
