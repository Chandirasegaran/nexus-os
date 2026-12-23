//! NexusOS installer engine: probe the machine, plan the changes, apply them.
//!
//! `plan` is pure (facts + answers in, ordered changes out), so every refusal
//! and layout is unit tested. Only `apply` writes to disks.

pub mod answers;
pub mod apply;
pub mod parse;
pub mod plan;
pub mod probe;
pub mod sys;
