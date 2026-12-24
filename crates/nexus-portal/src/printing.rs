//! What the Print portal and its window `nexus-portal-print` share.

use serde::{Deserialize, Serialize};

/// The most that is read of what goes between the two.
pub const MAX_IPC_BYTES: u64 = 64 << 10;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PrintRequest {
    pub title: String,
    pub app_name: String,
    /// What the program asks for, to start from.
    pub printer: Option<String>,
    pub paper: Option<String>,
    pub copies: u32,
    /// The pages are drawn already: nothing changes them for a PDF.
    pub rendered: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PrintAnswer {
    /// `None` saves a PDF.
    pub printer: Option<String>,
    pub copies: u32,
    /// Empty is every page. From 1.
    pub pages: Vec<(u32, u32)>,
    /// A PWG paper name such as `iso_a4_210x297mm`.
    pub paper: String,
    pub sides: Option<String>,
    pub color: Option<bool>,
}
