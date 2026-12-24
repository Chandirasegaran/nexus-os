//! Sandboxed external helpers (`bsdtar`, `7zz`, `lsar`, `unar`, `xz`, `par2`).
//! Every helper runs inside `bubblewrap` without network, with arguments as a
//! list (never a shell), and passwords are only ever sent via stdin.

use crate::job::fail;
use crate::{name, sys};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Par2Report {
    pub message: String,
    pub files_made: Vec<PathBuf>,
}

/// Build a network-free, minimal `bwrap` command.
pub(crate) fn bwrap_base() -> Command {
    let mut run = Command::new("bwrap");
    run.args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--setenv",
        "LC_ALL",
        "C.UTF-8",
        "--ro-bind",
        "/usr",
        "/usr",
        "--tmpfs",
        "/tmp",
    ]);
    for dir in ["/lib", "/lib64", "/bin"] {
        match fs::read_link(dir) {
            Ok(to) => {
                run.arg("--symlink").arg(to).arg(dir);
            }
            Err(_) if Path::new(dir).is_dir() => {
                run.args(["--ro-bind", dir, dir]);
            }
            Err(_) => {}
        }
    }
    if Path::new("/etc/alternatives").is_dir() {
        run.args(["--ro-bind", "/etc/alternatives", "/etc/alternatives"]);
    }
    run
}

/// Bind `files` read-only under `/in/<file_name>` inside `bwrap`, returning `/in/<first>`.
pub(crate) fn bind_inputs(run: &mut Command, files: &[PathBuf]) -> io::Result<String> {
    if files.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "No input file"));
    }
    let mut first_in = String::new();
    for (idx, path) in files.iter().enumerate() {
        let real = fs::canonicalize(path)?;
        let fname = real
            .file_name()
            .unwrap_or_else(|| OsStr::new("archive"))
            .to_string_lossy();
        let target = format!("/in/{fname}");
        if idx == 0 {
            first_in = target.clone();
        }
        run.arg("--ro-bind").arg(real).arg(target);
    }
    Ok(first_in)
}

pub(crate) fn run_with_password(
    mut run: Command,
    password: Option<&str>,
) -> io::Result<Output> {
    if let Some(pw) = password {
        run.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = run.spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            // Send the password over the pipe, never via argv.
            let _ = stdin.write_all(pw.as_bytes());
            let _ = stdin.write_all(b"\n");
        }
        child.wait_with_output()
    } else {
        run.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
    }
}

/// Stream any `bsdtar`-readable archive as a tar stream on stdout.
pub(crate) fn bsdtar_stream(volumes: &[PathBuf]) -> io::Result<Child> {
    let mut run = bwrap_base();
    let entry = bind_inputs(&mut run, volumes)?;
    run.arg("--")
        .args(["/usr/bin/bsdtar", "-cf", "-", &format!("@{entry}")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

/// Parsed entry from `7zz l -slt`.
#[derive(Debug, Clone)]
pub(crate) struct ToolEntry {
    pub path: Vec<u8>,
    pub size: u64,
    pub packed: Option<u64>,
    pub crc32: Option<u32>,
    pub dir: bool,
    pub encrypted: bool,
}

/// List entries using `7zz l -slt` inside `bwrap`.
pub(crate) fn sevenz_list(
    volumes: &[PathBuf],
    password: Option<&str>,
) -> Result<Vec<ToolEntry>, String> {
    let mut run = bwrap_base();
    let entry = bind_inputs(&mut run, volumes).map_err(|e| e.to_string())?;
    run.arg("--").args(["/usr/bin/7zz", "l", "-slt", &entry]);
    let out = run_with_password(run, password).map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        if stderr.contains("Wrong password")
            || stdout.contains("Wrong password")
            || stderr.contains("password")
        {
            return Err("PASSWORD".into());
        }
        return Err(stderr.trim().to_owned());
    }
    Ok(parse_7zz_slt(&stdout))
}

fn parse_7zz_slt(text: &str) -> Vec<ToolEntry> {
    let mut entries = Vec::new();
    let mut cur: Option<ToolEntry> = None;
    let mut in_body = false;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line == "----------" {
            in_body = true;
            continue;
        }
        if !in_body {
            continue;
        }
        if line.is_empty() {
            if let Some(e) = cur.take()
                && !e.path.is_empty()
            {
                entries.push(e);
            }
            continue;
        }
        let Some((k, v)) = line.split_once(" = ") else {
            continue;
        };
        let e = cur.get_or_insert_with(|| ToolEntry {
            path: Vec::new(),
            size: 0,
            packed: None,
            crc32: None,
            dir: false,
            encrypted: false,
        });
        match k {
            "Path" => e.path = v.as_bytes().to_vec(),
            "Size" => e.size = v.parse().unwrap_or(0),
            "Packed Size" => e.packed = v.parse().ok(),
            "Folder" => e.dir = v == "+",
            "Encrypted" => e.encrypted = v == "+",
            "CRC" => e.crc32 = u32::from_str_radix(v.trim(), 16).ok(),
            _ => {}
        }
    }
    if let Some(e) = cur
        && !e.path.is_empty()
    {
        entries.push(e);
    }
    entries
}

/// Extract archive into `staging_dir` using `7zz x` inside `bwrap`.
pub(crate) fn sevenz_extract(
    volumes: &[PathBuf],
    staging_dir: &Path,
    password: Option<&str>,
) -> Result<(), String> {
    let mut run = bwrap_base();
    let entry = bind_inputs(&mut run, volumes).map_err(|e| e.to_string())?;
    let real_out = fs::canonicalize(staging_dir).map_err(|e| e.to_string())?;
    run.arg("--bind").arg(real_out).arg("/out");
    run.arg("--")
        .args(["/usr/bin/7zz", "x", "-y", "-o/out", &entry]);
    let out = run_with_password(run, password).map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("Wrong password") || err.contains("password") {
            return Err("PASSWORD".into());
        }
        return Err(err.trim().to_owned());
    }
    Ok(())
}

/// Test archive integrity with `7zz t` inside `bwrap`.
pub(crate) fn sevenz_test(volumes: &[PathBuf], password: Option<&str>) -> Result<(), String> {
    let mut run = bwrap_base();
    let entry = bind_inputs(&mut run, volumes).map_err(|e| e.to_string())?;
    run.arg("--").args(["/usr/bin/7zz", "t", &entry]);
    let out = run_with_password(run, password).map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("Wrong password") || err.contains("password") {
            return Err("Wrong password".into());
        }
        Err(if err.trim().is_empty() {
            "Archive check failed".into()
        } else {
            err.trim().to_owned()
        })
    }
}

/// Pack unencrypted 7z with custom options via `7zz` inside `bwrap`.
pub(crate) fn sevenz_pack(
    files: &[(PathBuf, PathBuf)],
    out_part: &Path,
    level: u8,
    solid: bool,
    dict_mb: u32,
    threads: u32,
) -> Result<(), crate::job::Fail> {
    let staging = sys::part_path(
        out_part.parent().unwrap_or(Path::new("/tmp")),
        OsStr::new("7zstage"),
    );
    fs::create_dir_all(&staging)?;
    let res = (|| -> Result<(), crate::job::Fail> {
        let stage_in = staging.join("in");
        fs::create_dir_all(&stage_in)?;
        for (src, rel) in files {
            let dst = stage_in.join(rel);
            if src.symlink_metadata()?.is_dir() {
                fs::create_dir_all(&dst)?;
            } else {
                if let Some(p) = dst.parent() {
                    fs::create_dir_all(p)?;
                }
                fs::copy(src, &dst)?;
            }
        }
        let stage_out = staging.join("out");
        fs::create_dir_all(&stage_out)?;
        let mut run = bwrap_base();
        run.arg("--ro-bind").arg(&stage_in).arg("/src");
        run.arg("--bind").arg(&stage_out).arg("/out");
        run.args(["--chdir", "/src"]);
        let mut args = vec![
            "/usr/bin/7zz".to_owned(),
            "a".to_owned(),
            "-t7z".to_owned(),
            format!("-mx={}", level.min(9)),
            format!("-ms={}", if solid { "on" } else { "off" }),
        ];
        if dict_mb > 0 {
            args.push(format!("-md={dict_mb}m"));
        }
        if threads > 0 {
            args.push(format!("-mmt={threads}"));
        }
        args.push("/out/pack.7z".to_owned());
        args.push(".".to_owned());
        run.arg("--").args(args);
        let out = run_with_password(run, None)?;
        if !out.status.success() {
            let msg = String::from_utf8_lossy(&out.stderr);
            return Err(fail(msg.trim()));
        }
        fs::rename(stage_out.join("pack.7z"), out_part)?;
        Ok(())
    })();
    let _ = crate::delete::tree(&staging);
    res
}

/// List a RAR (or other) archive via `lsar` inside `bwrap`.
pub(crate) fn lsar_list(
    volumes: &[PathBuf],
    password: Option<&str>,
) -> Result<Vec<ToolEntry>, String> {
    let mut run = bwrap_base();
    let entry = bind_inputs(&mut run, volumes).map_err(|e| e.to_string())?;
    run.arg("--").args(["/usr/bin/lsar", "-l", &entry]);
    let out = run_with_password(run, password).map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        if stderr.contains("password") || stdout.contains("password") {
            return Err("PASSWORD".into());
        }
        return Err(stderr.trim().to_owned());
    }
    Ok(parse_lsar_long(&stdout))
}

fn parse_lsar_long(text: &str) -> Vec<ToolEntry> {
    let mut entries = Vec::new();
    for line in text.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Flags:") {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 7 {
            continue;
        }
        let flags = cols[0];
        let dir = flags.starts_with('D');
        let encrypted = flags.contains('E');
        let size = cols[2].parse::<u64>().unwrap_or(0);
        // Path starts after the 6th column in `lsar -l` output.
        if let Some(pos) = find_nth_col(line, 6) {
            entries.push(ToolEntry {
                path: line[pos..].as_bytes().to_vec(),
                size,
                packed: None,
                crc32: None,
                dir,
                encrypted,
            });
        }
    }
    entries
}

fn find_nth_col(line: &str, col: usize) -> Option<usize> {
    let mut in_space = true;
    let mut seen = 0usize;
    for (idx, ch) in line.char_indices() {
        if ch.is_whitespace() {
            in_space = true;
        } else if in_space {
            if seen == col {
                return Some(idx);
            }
            seen += 1;
            in_space = false;
        }
    }
    None
}

/// Extract via `unar` inside `bwrap` into `staging_dir`.
pub(crate) fn unar_extract(
    volumes: &[PathBuf],
    staging_dir: &Path,
    password: Option<&str>,
) -> Result<(), String> {
    let mut run = bwrap_base();
    let entry = bind_inputs(&mut run, volumes).map_err(|e| e.to_string())?;
    let real_out = fs::canonicalize(staging_dir).map_err(|e| e.to_string())?;
    run.arg("--bind").arg(real_out).arg("/out");
    run.arg("--")
        .args(["/usr/bin/unar", "-f", "-o", "/out", &entry]);
    let out = run_with_password(run, password).map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("password") {
            return Err("PASSWORD".into());
        }
        Err(err.trim().to_owned())
    }
}

/// Compress a raw tar buffer into `.tar.xz` using `/usr/bin/xz` inside `bwrap`.
pub(crate) fn xz_compress(
    tar_path: &Path,
    out_path: &Path,
    level: u8,
    threads: u32,
) -> Result<(), crate::job::Fail> {
    let mut run = bwrap_base();
    let real_in = fs::canonicalize(tar_path)?;
    run.arg("--ro-bind").arg(real_in).arg("/in.tar");
    let mut args = vec!["/usr/bin/xz".to_owned(), format!("-{}", level.min(9))];
    if threads > 0 {
        args.push(format!("-T{threads}"));
    }
    args.push("-c".to_owned());
    args.push("/in.tar".to_owned());
    run.arg("--")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(File::create_new(out_path)?))
        .stderr(Stdio::piped());
    let out = run.output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(fail(err.trim()));
    }
    Ok(())
}

/// Create PAR2 recovery files beside `archive` via `par2 create` inside `bwrap`.
pub fn par2_create(archive: &Path, redundancy_pct: u8) -> Result<Par2Report, String> {
    let dir = archive.parent().unwrap_or(Path::new("."));
    let fname = archive
        .file_name()
        .ok_or_else(|| "Invalid archive name".to_owned())?;
    let stage = sys::part_path(dir, OsStr::new("par2"));
    fs::create_dir_all(&stage).map_err(|e| crate::job::words(&e))?;
    let res = (|| -> Result<Par2Report, String> {
        let staged = stage.join(fname);
        fs::copy(archive, &staged).map_err(|e| crate::job::words(&e))?;
        let mut run = bwrap_base();
        run.arg("--bind").arg(&stage).arg("/work");
        run.args(["--chdir", "/work", "--"]);
        let pct = redundancy_pct.clamp(1, 50);
        let name_str = String::from_utf8_lossy(fname.as_bytes()).into_owned();
        run.args(["/usr/bin/par2", "create", "-q", &format!("-r{pct}"), &name_str]);
        let out = run_with_password(run, None).map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("PAR2 creation failed: {}", err.trim()));
        }
        let mut made = Vec::new();
        for entry in fs::read_dir(&stage).map_err(|e| crate::job::words(&e))? {
            let entry = entry.map_err(|e| crate::job::words(&e))?;
            let ename = entry.file_name();
            if ename == fname {
                continue;
            }
            let target = dir.join(name::free_in(dir, &ename, false));
            sys::rename_new(&entry.path(), &target).map_err(|e| crate::job::words(&e))?;
            made.push(target);
        }
        Ok(Par2Report {
            message: format!("Created {} PAR2 recovery files ({pct}% redundancy)", made.len()),
            files_made: made,
        })
    })();
    let _ = crate::delete::tree(&stage);
    res
}

/// Verify an archive and its `.par2` recovery files inside `bwrap`.
pub fn par2_verify(target: &Path) -> Result<Par2Report, String> {
    let par2 = locate_par2(target)?;
    let files = collect_par2_set(&par2)?;
    let mut run = bwrap_base();
    let entry = bind_inputs(&mut run, &files).map_err(|e| e.to_string())?;
    run.args(["--chdir", "/in", "--", "/usr/bin/par2", "verify", "-q", &entry]);
    let out = run_with_password(run, None).map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(Par2Report {
            message: "Recovery data and archive verified intact.".into(),
            files_made: Vec::new(),
        })
    } else {
        let msg = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("Verification found damage: {} {}", msg.trim(), err.trim()))
    }
}

/// Repair a damaged archive using its `.par2` recovery files inside `bwrap`.
pub fn par2_repair(target: &Path) -> Result<Par2Report, String> {
    let par2 = locate_par2(target)?;
    let files = collect_par2_set(&par2)?;
    let dir = par2.parent().unwrap_or(Path::new("."));
    let stage = sys::part_path(dir, OsStr::new("par2rep"));
    fs::create_dir_all(&stage).map_err(|e| crate::job::words(&e))?;
    let res = (|| -> Result<Par2Report, String> {
        for f in &files {
            if let Some(n) = f.file_name() {
                fs::copy(f, stage.join(n)).map_err(|e| crate::job::words(&e))?;
            }
        }
        let par2_name = par2
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut run = bwrap_base();
        run.arg("--bind").arg(&stage).arg("/work");
        run.args(["--chdir", "/work", "--", "/usr/bin/par2", "repair", "-q", &par2_name]);
        let out = run_with_password(run, None).map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("PAR2 repair failed: {}", err.trim()));
        }
        let mut updated = Vec::new();
        for f in &files {
            let Some(n) = f.file_name() else { continue };
            if n.as_bytes().ends_with(b".par2") {
                continue;
            }
            let src = stage.join(n);
            if src.is_file() {
                let part = sys::part_path(dir, n);
                fs::copy(&src, &part).map_err(|e| crate::job::words(&e))?;
                fs::rename(&part, f).map_err(|e| crate::job::words(&e))?;
                updated.push(f.clone());
            }
        }
        Ok(Par2Report {
            message: "Archive repaired from PAR2 recovery data.".into(),
            files_made: updated,
        })
    })();
    let _ = crate::delete::tree(&stage);
    res
}

fn locate_par2(path: &Path) -> Result<PathBuf, String> {
    if path.extension().and_then(|e| e.to_str()) == Some("par2") {
        return Ok(path.to_path_buf());
    }
    let mut candidate = path.as_os_str().to_os_string();
    candidate.push(".par2");
    let p = PathBuf::from(candidate);
    if p.is_file() {
        Ok(p)
    } else {
        Err("No .par2 recovery file found beside this archive".into())
    }
}

fn collect_par2_set(par2: &Path) -> Result<Vec<PathBuf>, String> {
    let dir = par2.parent().unwrap_or(Path::new("."));
    let fname = par2.file_name().unwrap_or_default().to_string_lossy();
    let base = fname.strip_suffix(".par2").unwrap_or(&fname);
    let mut files = vec![par2.to_path_buf()];
    let target_file = dir.join(base);
    if target_file.is_file() {
        files.push(target_file);
    }
    for entry in fs::read_dir(dir).map_err(|e| crate::job::words(&e))? {
        let entry = entry.map_err(|e| crate::job::words(&e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(base) && name.ends_with(".par2") && entry.path() != par2 {
            files.push(entry.path());
        }
    }
    Ok(files)
}
