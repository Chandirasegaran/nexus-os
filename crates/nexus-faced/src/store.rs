//! What is kept of a face: numbers, never pictures. One file for each account,
//! readable by the service alone.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// Most looks kept of one person, over all set-ups.
pub const LOOKS: usize = 40;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Record {
    /// So that a new account with an old number gets nothing.
    pub name: String,
    pub camera: String,
    pub model: String,
    pub admin: bool,
    pub fails: u32,
    /// The password use the failures are counted from.
    pub stamp: u64,
    pub looks: Vec<Vec<f32>>,
}

pub struct Store(pub PathBuf);

impl Store {
    fn file(&self, uid: u32) -> PathBuf {
        self.0.join(uid.to_string())
    }

    /// `None` for no file and for one that cannot be read whole.
    pub fn read(&self, uid: u32) -> Option<Record> {
        let text = fs::read_to_string(self.file(uid)).ok()?;
        let mut lines = text.strip_suffix("end\n")?.lines();
        (lines.next()? == "1").then_some(())?;
        let mut record = Record {
            name: lines.next()?.to_owned(),
            camera: lines.next()?.to_owned(),
            model: lines.next()?.to_owned(),
            admin: lines.next()? == "1",
            fails: lines.next()?.parse().ok()?,
            stamp: lines.next()?.parse().ok()?,
            looks: Vec::new(),
        };
        for line in lines {
            let look: Option<Vec<f32>> = line
                .split(' ')
                .map(|n| n.parse::<f32>().ok().filter(|n| n.is_finite()))
                .collect();
            record.looks.push(look?);
        }
        (!record.looks.is_empty()).then_some(record)
    }

    pub fn write(&self, uid: u32, r: &Record) -> io::Result<()> {
        let clean = |s: &str| s.replace(['\n', '\r'], " ");
        let mut text = format!(
            "1\n{}\n{}\n{}\n{}\n{}\n{}\n",
            clean(&r.name),
            clean(&r.camera),
            clean(&r.model),
            u8::from(r.admin),
            r.fails,
            r.stamp
        );
        for look in &r.looks {
            let numbers: Vec<String> = look.iter().map(f32::to_string).collect();
            text.push_str(&numbers.join(" "));
            text.push('\n');
        }
        text.push_str("end\n");
        replace(&self.file(uid), text.as_bytes())
    }

    pub fn remove(&self, uid: u32) -> io::Result<()> {
        match fs::remove_file(self.file(uid)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => sync_folder(&self.0),
        }
    }
}

fn sync_folder(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}

fn replace(path: &Path, text: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text)?;
    file.sync_all()?;
    fs::rename(&new, path)?;
    sync_folder(path.parent().unwrap_or(Path::new(".")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_kept_by_an_earlier_version_is_still_read() {
        let dir = std::env::temp_dir().join(format!("nx-faced-old-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let old = "1\nasha\nusb 30c9:00c2\nyunet-2023mar sface-2021dec\n1\n2\n77\n0.6 -0.8\n0 1\nend\n";
        fs::write(dir.join("1000"), old).unwrap();
        let record = Store(dir.clone()).read(1000).expect("set up again");
        assert_eq!((record.name.as_str(), record.model.as_str()), ("asha", "yunet-2023mar sface-2021dec"));
        assert_eq!((record.admin, record.fails, record.stamp), (true, 2, 77));
        assert_eq!(record.looks, [vec![0.6, -0.8], vec![0.0, 1.0]]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_file_is_no_face() {
        let dir = std::env::temp_dir().join(format!("nx-faced-store-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let store = Store(dir.clone());
        let record = Record {
            name: "asha".into(),
            camera: "c".into(),
            model: "m".into(),
            looks: vec![vec![0.6, -0.8]],
            ..Record::default()
        };
        store.write(1000, &record).unwrap();
        assert_eq!(store.read(1000), Some(record));
        let whole = fs::read_to_string(dir.join("1000")).unwrap();
        for bad in [&whole[..whole.len() - 3], &whole.replace("0.6", "nan"), ""] {
            fs::write(dir.join("1000"), bad).unwrap();
            assert_eq!(store.read(1000), None, "{bad:?}");
        }
        store.remove(1000).unwrap();
        store.remove(1000).unwrap();
        let _ = fs::remove_dir_all(dir);
    }
}
