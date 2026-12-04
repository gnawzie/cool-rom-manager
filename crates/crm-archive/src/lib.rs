//! Archive read/write abstraction: zip and 7z (rar via external tool in crm-tools).
//
// Planned: inner files addressable by path, streaming reads, zip-slip-safe
// path sanitization (SR-7), store/deflate writing for repack.
//
// Nothing here yet — scaffolding milestone 4 (docs/02 §Milestones).

#![forbid(unsafe_code)]
