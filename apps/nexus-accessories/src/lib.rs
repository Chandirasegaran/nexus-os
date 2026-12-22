//! Core NexusOS accessories built from scratch:
//! Notes (`nexus-notes`), Photos (`nexus-photos`), Snip (`nexus-snip`),
//! Clock (`nexus-clock`), and Disks (`nexus-disks`).

pub mod notes {
    #[derive(Debug, Clone, Default)]
    pub struct NoteBuffer {
        pub title: String,
        pub content: String,
        pub dirty: bool,
        undo_stack: Vec<String>,
    }

    impl NoteBuffer {
        pub fn new(title: impl Into<String>, content: impl Into<String>) -> Self {
            Self { title: title.into(), content: content.into(), dirty: false, undo_stack: Vec::new() }
        }
        pub fn set_content(&mut self, next: impl Into<String>) {
            self.undo_stack.push(self.content.clone());
            self.content = next.into();
            self.dirty = true;
        }
        pub fn undo(&mut self) -> bool {
            let Some(prev) = self.undo_stack.pop() else { return false; };
            self.content = prev;
            self.dirty = true;
            true
        }
        pub fn replace_all(&mut self, needle: &str, replacement: &str) -> usize {
            if needle.is_empty() { return 0; }
            let count = self.content.matches(needle).count();
            if count > 0 {
                self.undo_stack.push(self.content.clone());
                self.content = self.content.replace(needle, replacement);
                self.dirty = true;
            }
            count
        }
        pub fn word_count(&self) -> usize { self.content.split_whitespace().count() }
        pub fn line_count(&self) -> usize { self.content.lines().count().max(1) }
        pub fn mark_saved(&mut self) { self.dirty = false; }
    }
}

pub mod photos {
    #[derive(Debug, Clone)]
    pub struct ViewerState {
        pub items: Vec<String>,
        pub index: usize,
        pub zoom: f32,
        pub rotation_deg: u16,
    }
    impl ViewerState {
        pub fn new(items: Vec<String>) -> Self {
            Self { items, index: 0, zoom: 1.0, rotation_deg: 0 }
        }
        pub fn next(&mut self) {
            if !self.items.is_empty() { self.index = (self.index + 1) % self.items.len(); }
        }
        pub fn prev(&mut self) {
            if !self.items.is_empty() {
                self.index = if self.index == 0 { self.items.len() - 1 } else { self.index - 1 };
            }
        }
        pub fn set_zoom(&mut self, z: f32) { self.zoom = z.clamp(0.1, 8.0); }
        pub fn rotate_cw(&mut self) { self.rotation_deg = (self.rotation_deg + 90) % 360; }
    }

    /// Reads PNG width/height directly from the 24-byte IHDR header.
    pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
        const SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
        if bytes.len() < 24 || bytes[..8] != SIG || &bytes[12..16] != b"IHDR" {
            return None;
        }
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        Some((w, h))
    }
}

pub mod snip {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Rect { pub x: i32, pub y: i32, pub w: u32, pub h: u32 }

    pub fn clamp_rect(r: Rect, screen_w: u32, screen_h: u32) -> Rect {
        let x = r.x.clamp(0, screen_w as i32);
        let y = r.y.clamp(0, screen_h as i32);
        let max_w = screen_w.saturating_sub(x as u32);
        let max_h = screen_h.saturating_sub(y as u32);
        Rect { x, y, w: r.w.min(max_w), h: r.h.min(max_h) }
    }

    pub fn grim_args(r: Rect, out_path: &str) -> Vec<String> {
        vec!["-g".into(), format!("{},{} {}x{}", r.x, r.y, r.w, r.h), out_path.into()]
    }
}

pub mod clock {
    #[derive(Debug, Clone, Default)]
    pub struct Timer { pub remaining_secs: u64 }
    impl Timer {
        pub fn new(secs: u64) -> Self { Self { remaining_secs: secs } }
        pub fn tick(&mut self, delta: u64) -> bool {
            let was_running = self.remaining_secs > 0;
            self.remaining_secs = self.remaining_secs.saturating_sub(delta);
            was_running && self.remaining_secs == 0
        }
    }

    #[derive(Debug, Clone, Default)]
    pub struct Stopwatch { pub elapsed_ms: u64, pub laps: Vec<u64> }
    impl Stopwatch {
        pub fn tick(&mut self, ms: u64) { self.elapsed_ms = self.elapsed_ms.saturating_add(ms); }
        pub fn lap(&mut self) { self.laps.push(self.elapsed_ms); }
        pub fn reset(&mut self) { self.elapsed_ms = 0; self.laps.clear(); }
    }
}

pub mod disks {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SmartHealth { Healthy, Warning, Failing, Unknown }

    pub fn classify_smart(reallocated_sectors: u32, temp_c: u8) -> SmartHealth {
        if reallocated_sectors > 10 || temp_c >= 70 { SmartHealth::Failing }
        else if reallocated_sectors > 0 || temp_c >= 55 { SmartHealth::Warning }
        else { SmartHealth::Healthy }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::NoteBuffer;
    use crate::photos::ViewerState;

    #[test]
    fn notes_edit_replace_and_undo() {
        let mut n = NoteBuffer::new("Todo", "hello world\nhello rust");
        assert_eq!(n.word_count(), 4);
        assert_eq!(n.line_count(), 2);
        assert_eq!(n.replace_all("hello", "hi"), 2);
        assert!(n.dirty);
        assert_eq!(n.content, "hi world\nhi rust");
        assert!(n.undo());
        assert_eq!(n.content, "hello world\nhello rust");
        n.mark_saved();
        assert!(!n.dirty);
    }

    #[test]
    fn photos_wrap_zoom_rotate_and_png_header() {
        let mut v = ViewerState::new(vec!["a.png".into(), "b.png".into()]);
        v.prev();
        assert_eq!(v.index, 1);
        v.next();
        assert_eq!(v.index, 0);
        v.set_zoom(99.0);
        assert_eq!(v.zoom, 8.0);
        v.rotate_cw(); v.rotate_cw(); v.rotate_cw(); v.rotate_cw();
        assert_eq!(v.rotation_deg, 0);

        let mut hdr = vec![137,80,78,71,13,10,26,10, 0,0,0,13, b'I',b'H',b'D',b'R'];
        hdr.extend_from_slice(&1920u32.to_be_bytes());
        hdr.extend_from_slice(&1080u32.to_be_bytes());
        assert_eq!(photos::png_dimensions(&hdr), Some((1920, 1080)));
        assert_eq!(photos::png_dimensions(b"not a png"), None);
    }

    #[test]
    fn snip_clock_and_disks_edge_cases() {
        let c = snip::clamp_rect(snip::Rect { x: -10, y: 1000, w: 500, h: 300 }, 1920, 1080);
        assert_eq!(c, snip::Rect { x: 0, y: 1000, w: 500, h: 80 });
        assert_eq!(snip::grim_args(c, "/tmp/a.png")[1], "0,1000 500x80");

        let mut t = clock::Timer::new(5);
        assert!(!t.tick(3));
        assert!(t.tick(5));
        assert!(!t.tick(1));

        let mut sw = clock::Stopwatch::default();
        sw.tick(1200); sw.lap(); sw.reset();
        assert_eq!(sw.elapsed_ms, 0); assert!(sw.laps.is_empty());

        assert_eq!(disks::classify_smart(0, 38), disks::SmartHealth::Healthy);
        assert_eq!(disks::classify_smart(1, 40), disks::SmartHealth::Warning);
        assert_eq!(disks::classify_smart(0, 55), disks::SmartHealth::Warning);
        assert_eq!(disks::classify_smart(0, 70), disks::SmartHealth::Failing);
        assert_eq!(disks::classify_smart(15, 40), disks::SmartHealth::Failing);

        let mut empty_note = NoteBuffer::default();
        assert_eq!(empty_note.line_count(), 1);
        assert_eq!(empty_note.replace_all("", "x"), 0);
        assert!(!empty_note.undo());

        let mut empty_photos = ViewerState::new(vec![]);
        empty_photos.next();
        empty_photos.prev();
        empty_photos.set_zoom(0.0);
        assert_eq!(empty_photos.zoom, 0.1);

        let off = snip::clamp_rect(snip::Rect { x: 5000, y: 5000, w: 100, h: 100 }, 1920, 1080);
        assert_eq!(off, snip::Rect { x: 1920, y: 1080, w: 0, h: 0 });
    }
}
