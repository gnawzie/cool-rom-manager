//! Format detection: magic sniffing, multi-file set grouping, header-aware hashing.
//
// Planned (docs/04-file-formats.md):
// * `Format` enum + `Unknown { probe }` variant so unrecognized files are logged, never fatal (FR-SCAN-4)
// * set grouping: cue+bin, gdi+tracks, ccd/img/sub, mds/mdf
// * No-Intro header XML consumption (FR-DAT-7)
//
// Depends on crm-core only; no DAT parsing, no filesystem walking.

#![forbid(unsafe_code)]
