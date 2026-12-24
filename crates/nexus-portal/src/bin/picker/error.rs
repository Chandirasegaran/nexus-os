//! Errors shown to the person as plain sentences.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerError {
    ReadFolder { detail: String },
    InvalidName(&'static str),
    CreateFolder(String),
    NotAFolder(String),
    NothingSelected,
    SavePathInvalid,
}

impl fmt::Display for PickerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadFolder { detail } => write!(f, "Could not open this folder: {detail}"),
            Self::InvalidName(msg) => f.write_str(msg),
            Self::CreateFolder(detail) => write!(f, "Could not create the folder: {detail}"),
            Self::NotAFolder(path) => write!(f, "Folder does not exist: {path}"),
            Self::NothingSelected => f.write_str("Choose a file first."),
            Self::SavePathInvalid => f.write_str("Choose a folder before saving."),
        }
    }
}

impl std::error::Error for PickerError {}
