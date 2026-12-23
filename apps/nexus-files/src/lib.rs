//! Full-featured File Explorer engine (`nexus-files`) operating on real filesystems.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    Size,
    Type,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Replace,
    Skip,
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub ext: String,
}

#[derive(Debug, Clone)]
pub struct TabState {
    pub current: PathBuf,
    pub history: Vec<PathBuf>,
    pub hist_idx: usize,
}

impl TabState {
    pub fn new(path: PathBuf) -> Self {
        Self { current: path.clone(), history: vec![path], hist_idx: 0 }
    }

    pub fn navigate(&mut self, next: PathBuf) {
        if self.current == next {
            return;
        }
        self.history.truncate(self.hist_idx + 1);
        self.history.push(next.clone());
        self.hist_idx = self.history.len() - 1;
        self.current = next;
    }

    pub fn back(&mut self) -> bool {
        if self.hist_idx == 0 {
            return false;
        }
        self.hist_idx -= 1;
        self.current = self.history[self.hist_idx].clone();
        true
    }

    pub fn forward(&mut self) -> bool {
        if self.hist_idx + 1 >= self.history.len() {
            return false;
        }
        self.hist_idx += 1;
        self.current = self.history[self.hist_idx].clone();
        true
    }

    pub fn up(&mut self) -> bool {
        let Some(parent) = self.current.parent().map(Path::to_path_buf) else {
            return false;
        };
        if parent == self.current {
            return false;
        }
        self.navigate(parent);
        true
    }
}

pub fn list_dir(path: &Path, show_hidden: bool, sort: SortField, ascending: bool) -> io::Result<Vec<FileEntry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(path)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let p = item.path();
        let meta = fs::symlink_metadata(&p)?;
        let is_symlink = meta.file_type().is_symlink();
        let is_dir = !is_symlink && meta.is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
        };
        entries.push(FileEntry {
            name,
            path: p,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            ext,
        });
    }
    entries.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            return b.is_dir.cmp(&a.is_dir); // folders first
        }
        let ord = match sort {
            SortField::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortField::Size => a.size.cmp(&b.size),
            SortField::Type => a.ext.cmp(&b.ext).then_with(|| a.name.cmp(&b.name)),
        };
        if ascending { ord } else { ord.reverse() }
    });
    Ok(entries)
}

pub fn search_recursive(root: &Path, query: &str, show_hidden: bool) -> io::Result<Vec<FileEntry>> {
    let q = query.trim().to_lowercase();
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in list_dir(&dir, show_hidden, SortField::Name, true)? {
            if q.is_empty() || entry.name.to_lowercase().contains(&q) {
                out.push(entry.clone());
            }
            if entry.is_dir {
                stack.push(entry.path);
            }
        }
    }
    Ok(out)
}

/// Validates a single filename component: rejects empty, `.`, `..`, `/`, `\`, and null bytes.
pub fn is_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

pub fn dir_size(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(0); // never follow symlinks (prevents cycles & outside reads)
    }
    if meta.is_file() {
        return Ok(meta.len());
    }
    let mut total = 0u64;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        total = total.saturating_add(dir_size(&entry.path())?);
    }
    Ok(total)
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MB {
        format!("{:.1} KB", bytes as f64 / KB)
    } else if (bytes as f64) < GB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{:.2} GB", bytes as f64 / GB)
    }
}

pub fn format_mode(mode: u32) -> String {
    let flags = [(0o400, 'r'), (0o200, 'w'), (0o100, 'x'), (0o040, 'r'), (0o020, 'w'), (0o010, 'x'), (0o004, 'r'), (0o002, 'w'), (0o001, 'x')];
    flags.iter().map(|(bit, ch)| if mode & bit != 0 { *ch } else { '-' }).collect()
}

pub fn unique_path(dir: &Path, file_name: &str) -> PathBuf {
    let safe_name = if is_safe_filename(file_name) {
        file_name
    } else {
        "unnamed"
    };
    let candidate = dir.join(safe_name);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(safe_name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| safe_name.to_string());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut i = 1u32;
    loop {
        let next = dir.join(format!("{stem} ({i}){ext}"));
        if !next.exists() {
            return next;
        }
        i += 1;
    }
}

pub fn copy_with_policy(src: &Path, dest_dir: &Path, policy: ConflictPolicy) -> io::Result<Option<PathBuf>> {
    let src_meta = fs::symlink_metadata(src)?;
    if src_meta.file_type().is_symlink() {
        return Ok(None); // never follow symlinks during recursive copy
    }
    let name = src.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no filename"))?;
    if !is_safe_filename(&name.to_string_lossy()) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsafe filename"));
    }
    if src_meta.is_dir() {
        let src_canon = fs::canonicalize(src)?;
        let dest_canon = fs::canonicalize(dest_dir)?;
        if dest_canon.starts_with(&src_canon) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "cannot copy directory into itself"));
        }
    }
    let mut target = dest_dir.join(name);
    if target.exists() {
        match policy {
            ConflictPolicy::Skip => return Ok(None),
            ConflictPolicy::KeepBoth => target = unique_path(dest_dir, &name.to_string_lossy()),
            ConflictPolicy::Replace => {
                let tmeta = fs::symlink_metadata(&target)?;
                if tmeta.is_dir() && !tmeta.file_type().is_symlink() { fs::remove_dir_all(&target)?; } else { fs::remove_file(&target)?; }
            }
        }
    }
    if src_meta.is_dir() {
        fs::create_dir_all(&target)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_with_policy(&entry.path(), &target, ConflictPolicy::Replace)?;
        }
    } else {
        fs::copy(src, &target)?;
    }
    Ok(Some(target))
}

#[derive(Debug, Default)]
pub struct TrashBin {
    pub root: PathBuf,
    origins: HashMap<PathBuf, PathBuf>,
}

impl TrashBin {
    pub fn new(root: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&root)?;
        Ok(Self { root, origins: HashMap::new() })
    }

    pub fn move_to_trash(&mut self, src: &Path) -> io::Result<PathBuf> {
        let name = src.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing name"))?;
        let dest = unique_path(&self.root, &name.to_string_lossy());
        fs::rename(src, &dest)?;
        self.origins.insert(dest.clone(), src.to_path_buf());
        Ok(dest)
    }

    pub fn restore(&mut self, trashed: &Path) -> io::Result<PathBuf> {
        let orig = self
            .origins
            .get(trashed)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no origin metadata"))?;
        if let Some(parent) = orig.parent() {
            fs::create_dir_all(parent)?;
        }
        let target = if orig.exists() {
            let fname = orig
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing original filename"))?;
            unique_path(orig.parent().unwrap_or(&self.root), &fname.to_string_lossy())
        } else {
            orig
        };
        fs::rename(trashed, &target)?;
        self.origins.remove(trashed);
        Ok(target)
    }

    pub fn empty(&mut self) -> io::Result<usize> {
        let mut count = 0usize;
        for entry in fs::read_dir(&self.root)? {
            let p = entry?.path();
            if p.is_dir() { fs::remove_dir_all(&p)?; } else { fs::remove_file(&p)?; }
            count += 1;
        }
        self.origins.clear();
        Ok(count)
    }
}

#[derive(Debug, Clone)]
pub enum UndoAction {
    Rename { from: PathBuf, to: PathBuf },
}

#[derive(Debug, Default)]
pub struct UndoStack {
    items: Vec<UndoAction>,
}

impl UndoStack {
    pub fn push(&mut self, action: UndoAction) {
        self.items.push(action);
    }

    pub fn undo(&mut self) -> io::Result<bool> {
        let Some(action) = self.items.pop() else {
            return Ok(false);
        };
        match action {
            UndoAction::Rename { from, to } => fs::rename(to, from)?,
        }
        Ok(true)
    }
}

/// Pure-Rust SHA-256 (FIPS 180-4) for Properties checksum dialog.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
        0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
        0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
        0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
        0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
        0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
        0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
        0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 { msg.push(0); }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4*i], chunk[4*i+1], chunk[4*i+2], chunk[4*i+3]]);
        }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e); h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g); h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!("nexus_files_test_{tag}_{nanos}"));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn sha256_matches_fips_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn tab_navigation_back_forward_up() {
        let mut t = TabState::new(PathBuf::from("/home/user"));
        assert!(!t.back());
        t.navigate(PathBuf::from("/home/user/Docs"));
        assert!(t.back());
        assert_eq!(t.current, PathBuf::from("/home/user"));
        assert!(t.forward());
        assert_eq!(t.current, PathBuf::from("/home/user/Docs"));
        assert!(t.up());
        assert_eq!(t.current, PathBuf::from("/home/user"));
    }

    #[test]
    fn list_search_copy_conflicts_trash_restore_and_undo() {
        let root = temp_dir("ops");
        let dest = temp_dir("dest");
        let trash_dir = temp_dir("trash");
        fs::write(root.join("alpha.txt"), b"hello").unwrap();
        fs::write(root.join(".hidden"), b"secret").unwrap();
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join("sub/beta.rs"), b"fn main(){}").unwrap();

        assert_eq!(list_dir(&root, false, SortField::Name, true).unwrap().len(), 2);
        assert_eq!(list_dir(&root, true, SortField::Name, true).unwrap().len(), 3);
        assert_eq!(search_recursive(&root, "beta", false).unwrap().len(), 1);
        assert_eq!(dir_size(&root).unwrap(), 5 + 6 + 11);

        // Copy policies
        let src = root.join("alpha.txt");
        let c1 = copy_with_policy(&src, &dest, ConflictPolicy::KeepBoth).unwrap().unwrap();
        assert!(c1.exists());
        assert!(copy_with_policy(&src, &dest, ConflictPolicy::Skip).unwrap().is_none());
        let c2 = copy_with_policy(&src, &dest, ConflictPolicy::KeepBoth).unwrap().unwrap();
        assert_eq!(c2.file_name().unwrap(), "alpha (1).txt");

        // Trash & restore
        let mut trash = TrashBin::new(trash_dir.clone()).unwrap();
        let trashed = trash.move_to_trash(&c1).unwrap();
        assert!(!c1.exists() && trashed.exists());
        let restored = trash.restore(&trashed).unwrap();
        assert!(restored.exists());
        assert_eq!(trash.empty().unwrap(), 0);

        // Undo rename
        let renamed = root.join("gamma.txt");
        fs::rename(&src, &renamed).unwrap();
        let mut undo = UndoStack::default();
        undo.push(UndoAction::Rename { from: src.clone(), to: renamed.clone() });
        assert!(undo.undo().unwrap());
        assert!(src.exists() && !renamed.exists());

        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(dest);
        let _ = fs::remove_dir_all(trash_dir);
    }

    #[test]
    fn format_helpers() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2.0 KB");
        assert_eq!(format_mode(0o755), "rwxr-xr-x");
        assert_eq!(format_mode(0o644), "rw-r--r--");
    }

    #[test]
    fn security_rejects_traversal_and_null_bytes() {
        assert!(!is_safe_filename(""));
        assert!(!is_safe_filename("."));
        assert!(!is_safe_filename("../etc/passwd"));
        assert!(!is_safe_filename("a/b"));
        assert!(!is_safe_filename("a\\b"));
        assert!(!is_safe_filename("bad\0name"));
        assert!(!is_safe_filename(".."));
        assert!(is_safe_filename("report.pdf"));
        let safe = unique_path(Path::new("/tmp"), "../../evil");
        assert_eq!(safe, Path::new("/tmp/unnamed"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_broken_and_cyclic_do_not_escape_or_hang() {
        use std::os::unix::fs::symlink;
        let root = temp_dir("sym");
        let outside = temp_dir("outside");
        fs::write(outside.join("secret.txt"), b"topsecret").unwrap();
        fs::write(root.join("ok.txt"), b"1234").unwrap();
        symlink(root.join("does_not_exist"), root.join("broken_link")).unwrap();
        symlink(&outside, root.join("escape_dir")).unwrap();
        symlink(&root, root.join("self_loop")).unwrap();

        // list_dir succeeds despite broken symlink
        let items = list_dir(&root, false, SortField::Name, true).unwrap();
        assert_eq!(items.len(), 4);
        // search_recursive does not follow escape_dir or self_loop
        let hits = search_recursive(&root, "secret", false).unwrap();
        assert!(hits.is_empty());
        // dir_size ignores symlinks
        assert_eq!(dir_size(&root).unwrap(), 4);
        // copy_with_policy refuses to copy a dir into itself and skips symlinks
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        assert!(copy_with_policy(&root, &nested, ConflictPolicy::Replace).is_err());
        assert!(copy_with_policy(&root.join("escape_dir"), &nested, ConflictPolicy::Replace).unwrap().is_none());

        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn sha256_empty_and_multiblock_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // NIST multi-block vector (112 bytes)
        let msg = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
        assert_eq!(
            sha256_hex(msg),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
    }

    #[test]
    fn undo_empty_returns_false() {
        let mut undo = UndoStack::default();
        assert!(!undo.undo().unwrap());
    }
}
