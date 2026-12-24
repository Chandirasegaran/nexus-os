//! The pictures beside the one opened, in the order a person counts.

use crate::decode::is_picture;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

fn pieces(s: &str) -> impl Iterator<Item = (u128, String)> + '_ {
    let mut rest = s;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let digits = first.is_ascii_digit();
        let end = rest
            .find(|c: char| c.is_ascii_digit() != digits)
            .unwrap_or(rest.len());
        let (a, b) = rest.split_at(end);
        rest = b;
        Some(if digits {
            (a.parse().unwrap_or(u128::MAX), String::new())
        } else {
            (u128::MAX, a.to_lowercase())
        })
    })
}

/// `shot 9` before `shot 10`.
pub fn natural(a: &str, b: &str) -> Ordering {
    pieces(a).cmp(pieces(b)).then_with(|| a.cmp(b))
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The pictures of `file`'s folder, `file` among them whatever its name.
pub fn around(file: &Path) -> Vec<PathBuf> {
    let dir = file.parent().unwrap_or(Path::new("/"));
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p == file || (is_picture(p) && !name(p).starts_with('.') && p.is_file())
        })
        .collect();
    if !all.iter().any(|p| p == file) {
        all.push(file.to_owned());
    }
    all.sort_by(|a, b| natural(&name(a), &name(b)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_like_a_person() {
        let mut v = ["b10.png", "b9.png", "A.png"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["A.png", "b9.png", "b10.png"]);
    }
}
