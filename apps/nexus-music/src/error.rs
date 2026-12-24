//! Errors with plain sentences for people.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MusicError {
    PlaylistWrite(String),
    PlaylistRename(String),
    PlaylistDelete(String),
    StateSave(String),
    FolderAdd(String),
    NotAudio,
}

impl fmt::Display for MusicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PlaylistWrite(why) => write!(f, "Could not save the playlist: {why}"),
            Self::PlaylistRename(why) => write!(f, "Could not rename the playlist: {why}"),
            Self::PlaylistDelete(why) => write!(f, "Could not delete the playlist: {why}"),
            Self::StateSave(why) => write!(f, "Could not save your music state: {why}"),
            Self::FolderAdd(why) => write!(f, "Could not open that folder: {why}"),
            Self::NotAudio => write!(f, "This file is not a supported music file."),
        }
    }
}

impl std::error::Error for MusicError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_readable() {
        assert_eq!(
            MusicError::NotAudio.to_string(),
            "This file is not a supported music file."
        );
        assert!(
            MusicError::PlaylistWrite("disk full".into())
                .to_string()
                .contains("disk full")
        );
    }
}
