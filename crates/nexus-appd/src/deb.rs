//! A `.deb` somebody opened: copied to a folder only root can change, and the
//! copy is what gets looked at and installed.

use crate::{
    DebInfo, Error, Plan, Result,
    apt::{field, free, installed, read},
    package_name, sanitize,
    work::{Job, Work},
};
use std::{
    fs,
    io::{self, Read, Seek},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
};

/// The most a `.deb` may weigh.
const MOST_DEB: u64 = 4 << 30;
/// Room that must stay free besides the copy.
const SPARE: u64 = 200 << 20;

impl Work {
    /// Copy a `.deb` to root's folder and look at the copy, which is what will
    /// be installed. `file` came from the caller; its path is never used.
    pub fn inspect(&self, mut file: fs::File, uid: u32) -> Result<DebInfo> {
        let _lock = self.lock()?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > MOST_DEB {
            return Err(Error::NotPackageFile);
        }
        if meta.len() == 0 {
            return Err(Error::BrokenPackage);
        }
        if free(&self.state) < meta.len().saturating_add(SPARE) {
            return Err(Error::NoSpace);
        }
        let mine = format!("{uid:x}-");
        clear_incoming(&self.incoming(), &mine)?;
        let token = format!("{mine}{}", random()?);
        let path = self.incoming().join(format!("{token}.deb"));
        let result = copy_and_look(self, &mut file, meta.len(), &token, &path);
        if result.is_err() {
            // Best-effort cleanup of failed staged .deb copy.
            let _ = fs::remove_file(&path);
        }
        result
    }

    fn look(&self, token: &str, path: &Path) -> Result<DebInfo> {
        let file = path.to_str().ok_or(Error::BrokenPackage)?;
        // dpkg's own reading of the fields, whatever their spelling in the file.
        let control = read(
            "/usr/bin/dpkg-deb",
            &[
                "-f",
                file,
                "Package",
                "Version",
                "Installed-Size",
                "Maintainer",
                "Description",
            ],
        )
        .map_err(|_| Error::BrokenPackage)?;
        // The whole of it is read, so that a cut-off download is found now.
        let whole = crate::apt::command("/usr/bin/timeout")
            .args(["600", "/usr/bin/dpkg-deb", "--fsys-tarfile", file])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !whole.success() {
            return Err(Error::BrokenPackage);
        }
        let get = |k, max| sanitize(field(&control, k).unwrap_or_default(), max);
        let package = get("Package", 128);
        if !package_name(&package) {
            return Err(Error::BrokenPackage);
        }
        let version = get("Version", 128);
        let known_source =
            read("/usr/bin/apt-cache", &["madison", "--", &package]).is_ok_and(|s| {
                s.lines()
                    .any(|l| l.split('|').nth(1).is_some_and(|v| v.trim() == version))
            });
        let mut info = DebInfo {
            token: token.to_owned(),
            installed: installed()?
                .get(&package)
                .map(|p| sanitize(&p.version, 128)),
            kb: get("Installed-Size", 32).parse().unwrap_or(0),
            summary: get("Description", 240),
            maintainer: get("Maintainer", 160),
            package,
            version,
            known_source,
            plan: Plan::default(),
        };
        match self.plan(&Job::InstallDeb(token.to_owned())) {
            Ok(plan) => info.plan = plan,
            Err(why) => info.plan.refused = Some(why.to_string()),
        }
        Ok(info)
    }
}

fn clear_incoming(dir: &Path, prefix: &str) -> io::Result<()> {
    for e in fs::read_dir(dir)?.flatten() {
        if e.file_name().to_string_lossy().starts_with(prefix) {
            // Best-effort removal of previous staged file for this user.
            let _ = fs::remove_file(e.path());
        }
    }
    Ok(())
}

fn copy_and_look(
    work: &Work,
    file: &mut fs::File,
    limit: u64,
    token: &str,
    path: &Path,
) -> Result<DebInfo> {
    // Rewind if seekable in case the caller read a header first.
    let _ = file.seek(io::SeekFrom::Start(0));
    let mut copy = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    let copied = io::copy(&mut file.take(limit.saturating_add(1)), &mut copy)?;
    if copied == 0 || copied > limit {
        return Err(Error::BrokenPackage);
    }
    copy.sync_all()?;
    // apt's own user reads local files; the folder keeps others out.
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    work.look(token, path)
}

fn random() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_rejects_empty_and_non_file() {
        let dir = std::env::temp_dir().join(format!("nexus-work-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let w = Work { state: dir.clone() };
        let empty = dir.join("empty.deb");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&empty, b"").unwrap();
        assert_eq!(
            w.inspect(fs::File::open(&empty).unwrap(), 1000)
                .unwrap_err(),
            Error::BrokenPackage
        );
        let folder = fs::File::open(&dir).unwrap();
        assert_eq!(w.inspect(folder, 1000).unwrap_err(), Error::NotPackageFile);
        let _ = fs::remove_dir_all(&dir);
    }
}
