//! Library layout engine, merge groups, export engine.
//
// Owns the storage decisions the PoC prototyped in `poc/build_library.py`:
// one container per game, DAT-named, GoodTools variants under `goodtools/`,
// everything else to `unmanaged/` (never dropped).
//
// Nothing here yet — scaffolding milestones 5-6.

#![forbid(unsafe_code)]

pub mod export;
pub mod merge;
pub mod verify;
