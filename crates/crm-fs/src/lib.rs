//! Filesystem layer: the safety core.
//!
//! Discovery ([`walk`]) and the executor. The executor is the only code in the
//! tool that writes to the library, and it follows docs/02 §Execution engine
//! exactly: journal the intent, stage to a temp name on the destination
//! filesystem, fsync, **re-hash and verify** (SR-5), atomic rename, fsync the
//! directory, and only then release the original into [`quarantine`].
//!
//! Modules:
//!
//! * [`walk`] — policy-free recursive discovery.
//! * [`prepare`] — candidates → [`crm_core::plan::Plan`] (collision checks).
//! * [`execute`] — the journaled writer.
//! * [`journal`] — append-only JSONL record of each run.
//! * [`quarantine`] — where "removed" files go (never deleted).

#![forbid(unsafe_code)]

pub mod execute;
pub mod journal;
pub mod prepare;
pub mod quarantine;
pub mod walk;

pub use execute::{apply, needs_confirmation, recover, Report};
pub use prepare::build;
pub use walk::{walk, WalkError, Walked};
