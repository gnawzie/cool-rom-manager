//! The journal: an append-only record of what a run intended to do and what it
//! actually did (SR-4, NFR-6).
//!
//! One JSON object per line, appended and flushed as it happens, so a crash
//! leaves a readable trail rather than a lost one. The journal never deletes
//! anything and is never read to *decide* — it exists so that a human (or a
//! later `crm recover`) can see exactly which files were committed, which were
//! only staged, and which step failed.
//!
//! Location: `<library>/.crm-journal/<run-id>.jsonl`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crm_core::Result;

/// Directory (under the library root) holding run journals.
pub const JOURNAL_DIR: &str = ".crm-journal";

/// Suffix of files the executor writes before renaming them into place.
/// `crm_fs::walk` skips these, so a scan can never mistake a half-written
/// staging file for library content.
pub const TEMP_SUFFIX: &str = ".crm-tmp-";

/// One journal line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The run intends to write this file (recorded up front, with the hash the
    /// bytes are expected to have).
    Planned {
        source: PathBuf,
        destination: PathBuf,
        size: u64,
        sha1: Option<String>,
    },
    /// Staged to a temp name on the destination filesystem; not yet visible.
    TempWritten { destination: PathBuf, temp: PathBuf },
    /// Staged bytes re-hashed and found equal to the expectation (SR-5).
    Verified { destination: PathBuf, temp: PathBuf },
    /// Temp atomically renamed into place. The file exists and is complete.
    Committed { destination: PathBuf },
    /// Original released into quarantine after its copy was verified.
    Quarantined {
        source: PathBuf,
        quarantined: PathBuf,
    },
    /// A step did not happen; the reason is for the human reading the run.
    Failed {
        destination: PathBuf,
        reason: String,
    },
    /// Deliberately not written (already present, unknown, needs set support).
    Skipped { source: PathBuf, reason: String },
}

/// A journal line with its metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub seq: u64,
    /// Unix seconds. No timezone: the journal is about *this* machine's runs.
    pub at: u64,
    pub run: String,
    #[serde(flatten)]
    pub event: Event,
}

/// A new run id: timestamp + pid, sortable and collision-free enough for one
/// library. Used for journal file names, temp suffixes and quarantine folders.
pub fn new_run_id() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Days since 1970 as a compact date, so ids sort chronologically.
    let (y, m, d) = civil_from_unix_days(secs / 86_400);
    format!("{y:04}{m:02}{d:02}-{secs:010}-{}", std::process::id())
}

fn civil_from_unix_days(days: u64) -> (u64, u64, u64) {
    // Howard Hinnant's civil_from_days algorithm; the journal only needs it for
    // human-readable run ids.
    let z = days as i64 + 719_468;
    #[allow(clippy::arithmetic_side_effects)]
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64 + era * 400) as u64;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Appending journal for one run.
pub struct Journal {
    path: PathBuf,
    file: File,
    run: String,
    seq: u64,
}

impl Journal {
    /// Open (creating if needed) `<library>/.crm-journal/<run>.jsonl`.
    pub fn open(library: &Path, run: &str) -> Result<Journal> {
        let dir = library.join(JOURNAL_DIR);
        std::fs::create_dir_all(&dir)
            .map_err(|e| crm_core::Error::io(dir.display().to_string(), e))?;
        let path = dir.join(format!("{run}.jsonl"));
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| crm_core::Error::io(path.display().to_string(), e))?;
        Ok(Journal {
            path,
            file,
            run: run.to_string(),
            seq: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn run(&self) -> &str {
        &self.run
    }

    /// Append one record. Flushed immediately; durable on the transitions that
    /// matter (before releasing a source, and on close) rather than on every
    /// line — thousands of `fsync`s per import would cost more than they buy.
    pub fn record(&mut self, event: Event) -> Result<()> {
        let record = Record {
            seq: self.seq,
            at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            run: self.run.clone(),
            event,
        };
        let mut line = serde_json::to_string(&record)
            .map_err(|e| crm_core::Error::dat(format!("journal record serialization: {e}")))?;
        line.push('\n');
        self.file
            .write_all(line.as_bytes())
            .and_then(|_| self.file.flush())
            .map_err(|e| crm_core::Error::io(self.path.display().to_string(), e))?;
        self.seq += 1;
        Ok(())
    }

    /// Force journal contents to stable storage.
    pub fn sync(&mut self) -> Result<()> {
        self.file
            .sync_data()
            .map_err(|e| crm_core::Error::io(self.path.display().to_string(), e))
    }
}

/// Every journal path under a library, newest first by name (ids sort by time).
pub fn journals(library: &Path) -> Result<Vec<PathBuf>> {
    let dir = library.join(JOURNAL_DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let entries =
        std::fs::read_dir(&dir).map_err(|e| crm_core::Error::io(dir.display().to_string(), e))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "jsonl") {
            out.push(path);
        }
    }
    out.sort();
    Ok(out.into_iter().rev().collect())
}

/// Read one journal back, skipping unreadable lines rather than failing: the
/// whole point is that it survives crashes, including a torn last line.
pub fn read(path: &Path) -> Result<Vec<Record>> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| crm_core::Error::io(path.display().to_string(), e))?;
    Ok(text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Record>(l).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_round_trip_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut j = Journal::open(dir.path(), "20261201-0000000000-1").unwrap();
        j.record(Event::Planned {
            source: "/src/a.sfc".into(),
            destination: "/lib/snes/a.sfc".into(),
            size: 3,
            sha1: Some("aa".into()),
        })
        .unwrap();
        j.record(Event::Committed {
            destination: "/lib/snes/a.sfc".into(),
        })
        .unwrap();
        j.sync().unwrap();

        let records = read(j.path()).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].seq, 0);
        assert_eq!(records[1].seq, 1);
        assert_eq!(records[0].run, "20261201-0000000000-1");
        match &records[0].event {
            Event::Planned { source, size, .. } => {
                assert_eq!(source, &PathBuf::from("/src/a.sfc"));
                assert_eq!(*size, 3);
            }
            other => panic!("expected Planned, got {other:?}"),
        }
        assert!(matches!(records[1].event, Event::Committed { .. }));
    }

    #[test]
    fn a_torn_last_line_does_not_hide_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run.jsonl");
        std::fs::write(
            &path,
            "{\"seq\":0,\"at\":1,\"run\":\"r\",\"event\":\"planned\",\"source\":\"/a\",\"destination\":\"/b\",\"size\":1,\"sha1\":null}\n{\"seq\":1\n",
        )
        .unwrap();
        let records = read(&path).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].seq, 0);
    }

    #[test]
    fn journals_are_listed_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        Journal::open(dir.path(), "run-a").unwrap();
        Journal::open(dir.path(), "run-b").unwrap();
        let list = journals(dir.path()).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].file_name().unwrap(), "run-b.jsonl");
    }

    #[test]
    fn a_library_without_journals_has_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(journals(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn run_ids_sort_chronologically_and_look_like_dates() {
        let id = new_run_id();
        let parts: Vec<&str> = id.split('-').collect();
        assert_eq!(parts.len(), 3, "{id}");
        assert_eq!(parts[0].len(), 8, "{id}");
        let year: u32 = parts[0][..4].parse().unwrap();
        assert!((2020..=2100).contains(&year), "{id}");
    }

    #[test]
    fn civil_date_conversion_is_right_at_known_dates() {
        // 2026-12-01 is day 20788 since the epoch.
        assert_eq!(civil_from_unix_days(20_788), (2026, 12, 1));
        assert_eq!(civil_from_unix_days(0), (1970, 1, 1));
        assert_eq!(civil_from_unix_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_unix_days(19_782), (2024, 2, 29));
    }
}
