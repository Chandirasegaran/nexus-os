//! What is known about the disks: their health as UDisks2 reads it, and how
//! much room the file systems have. Only decisions and reading; `main.rs` says
//! it, and the Disks page of Files shows it.
#![forbid(unsafe_code)]

pub mod health;
pub mod said;
pub mod space;
