//! crm-core — the domain model every other crate speaks.
//!
//! Layering rule (docs/02-architecture.md): *core depends on nothing*. No I/O,
//! no async, no external tools — so every rule here is unit-testable in
//! isolation, and "clean and concise" stays checkable by module boundary.
//!
//! Modules:
//!
//! * [`dat`]  — canonical DAT model (one representation for all DAT groups),
//!   plus the flat hash index used by matching.
//! * [`naming`] — parsed release names (`ParsedName`); filters operate on these,
//!   never on raw strings, so they work across DAT groups.
//! * [`verdict`] — what matching concluded about a candidate.
//! * [`matching`] — hashes → verdicts, including the two-tier DAT rule.
//! * [`plan`] — import decisions and the SR-1…SR-8 safety rules they obey.
//! * [`config`] — the TOML configuration model (deserialized by the CLI,
//!   interpreted by the store/planning layers).
//! * [`error`] — one error type per crate; edges convert with `anyhow`.

pub mod config;
pub mod dat;
pub mod error;
pub mod header;
pub mod matching;
pub mod naming;
pub mod plan;
pub mod verdict;

pub use error::{Error, Result};
