//! Wrappers for external binaries: `chdman`, `dolphin-tool`, `7z`, `unar`.
//
// Contract (FR-CONV-2, decided 2026-12-01): detected from config or PATH,
// minimum version checked before a conversion command runs, and every output
// verified by us (SR-5) before originals are released.
//
// Nothing here yet — conversion is explicitly out of v1 scope (docs/06 §14).

#![forbid(unsafe_code)]
