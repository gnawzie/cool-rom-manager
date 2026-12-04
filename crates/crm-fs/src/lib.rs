//! Filesystem layer: discovery, and (from milestone 3) the journaled executor,
//! quarantine and scratch management.
//!
//! This crate becomes the safety core (docs/02-architecture.md §Execution
//! engine): journal `*.jsonl`, stage in scratch, write `<name>.crm-tmp-<run>`,
//! fsync, verify destination hash, atomic rename, and only then release the
//! original.
//!
//! What exists now is [`walk`]: policy-free discovery for the scan pipeline.
//! Nothing here writes anything yet.

#![forbid(unsafe_code)]

pub mod walk;

pub use walk::{walk, WalkError, Walked};
