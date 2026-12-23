//! Readers for the output of `sfdisk --json`, `ntfsresize --info` and `blkid`.

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize)]
pub struct Table {
    /// "gpt" or "dos".
    pub label: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub firstlba: Option<u64>,
    #[serde(default)]
    pub lastlba: Option<u64>,
    #[serde(default = "default_sector")]
    pub sectorsize: u64,
    #[serde(default)]
    pub partitions: Vec<Entry>,
}

fn default_sector() -> u64 {
    512
}

#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub node: String,
    pub start: u64,
    pub size: u64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub attrs: String,
}

#[derive(Deserialize)]
struct Wrapper {
    partitiontable: Table,
}

pub fn sfdisk(json: &str) -> Result<Table, String> {
    serde_json::from_str::<Wrapper>(json)
        .map(|w| w.partitiontable)
        .map_err(|e| format!("cannot read the partition table: {e}"))
}

/// Partition number: the digits at the end of the node name.
pub fn number(node: &str) -> u32 {
    let digits = node.len() - node.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    node[node.len() - digits..].parse().unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ntfs {
    /// Sizes in bytes.
    Ok {
        volume: u64,
        min: u64,
    },
    Hibernated,
    Dirty,
    Broken(String),
}

fn bytes_after(out: &str, prefix: &str) -> Option<u64> {
    let line = out.lines().find_map(|l| l.trim().strip_prefix(prefix))?;
    line.split_whitespace().next()?.parse().ok()
}

/// Reads the output of `ntfsresize --info` (both streams) and its exit status.
pub fn ntfsresize_info(out: &str, ok: bool) -> Ntfs {
    let lower = out.to_ascii_lowercase();
    if lower.contains("hibernat") {
        return Ntfs::Hibernated;
    }
    if lower.contains("scheduled for check") || lower.contains("volume is dirty") {
        return Ntfs::Dirty;
    }
    let volume = bytes_after(out, "Current volume size:");
    // A volume with nothing to free prints no "might resize" line.
    let min = bytes_after(out, "You might resize at");
    match (volume, min) {
        (Some(volume), Some(min)) if ok => Ntfs::Ok { volume, min },
        (Some(volume), None) if ok => Ntfs::Ok {
            volume,
            min: volume,
        },
        _ => Ntfs::Broken(
            out.lines()
                .find(|l| l.contains("ERROR"))
                .unwrap_or("ntfsresize could not read the volume")
                .trim()
                .to_string(),
        ),
    }
}

/// `blkid -p -o export` lines into a map.
pub fn blkid(out: &str) -> HashMap<String, String> {
    out.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.replace("\\ ", " ")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sfdisk_json() {
        let t = sfdisk(
            r#"{"partitiontable":{"label":"gpt","id":"A","device":"/dev/vda","unit":"sectors",
            "firstlba":34,"lastlba":2097118,"sectorsize":512,"partitions":[
            {"node":"/dev/vda1","start":2048,"size":204800,"type":"C12A7328-F81F-11D2-BA4B-00A0C93EC93B","uuid":"U","name":"EFI system partition","attrs":"GUID:63"},
            {"node":"/dev/nvme0n1p12","start":206848,"size":100,"type":"EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"}]}}"#,
        )
        .unwrap();
        assert_eq!(t.label, "gpt");
        assert_eq!(t.partitions[0].attrs, "GUID:63");
        assert_eq!(number(&t.partitions[1].node), 12);
        assert!(sfdisk("{}").is_err());
    }

    #[test]
    fn reads_ntfsresize_output() {
        let ok = "ntfsresize v2022.10.3 (libntfs-3g)\nDevice name        : /dev/vda3\nCurrent volume size: 57980223488 bytes (57981 MB)\nCurrent device size: 57980223488 bytes (57981 MB)\nSpace in use       : 679 MB (1.2%)\nYou might resize at 678993920 bytes or 679 MB (freeing 57301 MB).\n";
        assert_eq!(
            ntfsresize_info(ok, true),
            Ntfs::Ok {
                volume: 57980223488,
                min: 678993920
            }
        );
        assert_eq!(
            ntfsresize_info(
                "ERROR: Volume is scheduled for check.\nRun chkdsk /f",
                false
            ),
            Ntfs::Dirty
        );
        assert_eq!(
            ntfsresize_info("The NTFS partition is hibernated.", false),
            Ntfs::Hibernated
        );
        assert!(
            matches!(ntfsresize_info("ERROR(5): bad MFT", false), Ntfs::Broken(m) if m.contains("MFT"))
        );
        assert!(matches!(ntfsresize_info(ok, false), Ntfs::Broken(_)));
    }

    #[test]
    fn reads_blkid_export() {
        let m = blkid("DEVNAME=/dev/vda1\nTYPE=vfat\nLABEL=My\\ Disk\nUUID=AB-CD\n");
        assert_eq!(m["TYPE"], "vfat");
        assert_eq!(m["LABEL"], "My Disk");
    }
}
