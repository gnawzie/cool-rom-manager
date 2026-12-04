//! Filesystem abstraction, journaled executor, quarantine, scratch management.
//
// This is the safety core (docs/02-architecture.md §Execution engine):
// journal `*.jsonl`, stage in scratch, write `<name>.crm-tmp-<run>`, fsync,
// verify destination hash, atomic rename, and only then release the original.
//
// Nothing here yet — scaffolding milestone 3.

#![forbid(unsafe_code)]
