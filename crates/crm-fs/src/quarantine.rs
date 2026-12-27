//! Quarantine: where "removed" files actually go (SR-2, FR-LIB-4).
//!
//! Nothing is ever deleted. Releasing a source means *copying* it here,
//! verifying the copy against the original's hashes, and only then removing the
//! original — so a release is always reversible from the manifest, and a failed
//! verification leaves the original exactly where it was.
//!
//! Layout: `<library>/quarantine/<run>/<source-relative-path>` plus a
//! `manifest.json` per run recording what was released and why it is trusted.

use std::fs::OpenOptions;
use std::io::copy;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crm_core::Result;

/// Directory (under the library root) holding quarantine runs.
pub const QUARANTINE_DIR: &str = "quarantine";

/// One released file, as recorded for restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Where the file came from, as given to [`place`].
    pub source: PathBuf,
    /// Where it now is, relative to the quarantine run directory.
    pub quarantined: PathBuf,
    pub size: u64,
    pub sha1: Option<String>,
}

/// A run's release list; the input to a future `crm restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub run: String,
    pub entries: Vec<Entry>,
}

impl Manifest {
    pub fn path(run_dir: &Path) -> PathBuf {
        run_dir.join("manifest.json")
    }

    /// Load a run's manifest, or a fresh empty one if the run has none yet.
    pub fn load(run_dir: &Path) -> Result<Manifest> {
        let path = Manifest::path(run_dir);
        if !path.exists() {
            return Ok(Manifest {
                run: run_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string(),
                entries: Vec::new(),
            });
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|e| crm_core::Error::io(path.display().to_string(), e))?;
        serde_json::from_str(&text).map_err(|e| {
            crm_core::Error::io(format!("{}: {e}", path.display()), std::io::Error::other(e))
        })
    }

    pub fn save(&self, run_dir: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| crm_core::Error::dat(format!("manifest serialization: {e}")))?;
        std::fs::write(Manifest::path(run_dir), text)
            .map_err(|e| crm_core::Error::io(run_dir.display().to_string(), e))
    }
}

/// Where a source should be released to, without writing anything yet.
///
/// `source_root` (the directory the scan started from) is stripped when the
/// source is inside it, so a 5,000-file import produces readable paths instead
/// of 5,000 flat names. Sources outside it are placed under a disambiguating
/// subdirectory rather than flattened, because two files with the same name in
/// different trees must not collide.
pub fn destination_for(run_dir: &Path, source: &Path, source_root: Option<&Path>) -> PathBuf {
    let relative = source_root.and_then(|root| source.strip_prefix(root).ok());
    let relative = relative.unwrap_or(source);
    let mut out = run_dir.to_path_buf();
    // Only normal components belong under the run directory: extending with a
    // RootDir/Prefix component would reset `out` to an absolute path and drop
    // the quarantine prefix entirely (and `..` must never escape it either).
    use std::path::Component;
    out.extend(relative.components().filter_map(|c| match c {
        Component::Normal(part) => Some(part),
        _ => None,
    }));
    out
}

/// Copy `source` into `destination`, verify the copy, then remove the original.
///
/// Returns the path the file now lives at. If anything fails before the
/// original is removed, the original is untouched and the error says why.
pub fn place(source: &Path, destination: &Path) -> Result<PathBuf> {
    let hashes = crm_hash::file(source)?;

    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| crm_core::Error::io(parent.display().to_string(), e))?;
    }
    // Never write over something that is already here (SR-1).
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)
        .map_err(|e| crm_core::Error::io(destination.display().to_string(), e))?;
    {
        let mut input = std::fs::File::open(source)
            .map_err(|e| crm_core::Error::io(source.display().to_string(), e))?;
        copy(&mut input, &mut out)
            .map_err(|e| crm_core::Error::io(source.display().to_string(), e))?;
        out.sync_all()
            .map_err(|e| crm_core::Error::io(destination.display().to_string(), e))?;
    }
    drop(out);

    // SR-5: verify before the original leaves.
    let written = crm_hash::file(destination)?;
    if written != hashes {
        return Err(crm_core::Error::refused(
            "SR-5",
            format!(
                "quarantine copy of {} does not match its source",
                source.display()
            ),
        ));
    }
    fsync_dir(destination.parent().unwrap_or(destination))?;

    // Only now is the original released.
    std::fs::remove_file(source)
        .map_err(|e| crm_core::Error::io(source.display().to_string(), e))?;
    let _ = written;
    Ok(destination.to_path_buf())
}

/// fsync a directory so a rename/create inside it survives a power cut.
pub fn fsync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let f = std::fs::File::open(dir)
            .map_err(|e| crm_core::Error::io(dir.display().to_string(), e))?;
        f.sync_all()
            .map_err(|e| crm_core::Error::io(dir.display().to_string(), e))?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, contents: &[u8]) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(path, contents).unwrap();
    }

    #[test]
    fn placing_releases_the_original_only_after_verifying() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let source = root.join("src/game.sfc");
        write(&source, b"payload bytes");
        let dest = root.join("quarantine/run-1/src/game.sfc");

        let placed = place(&source, &dest).unwrap();
        assert_eq!(placed, dest);
        assert_eq!(std::fs::read(&dest).unwrap(), b"payload bytes");
        // The original is gone *because* it is safely here.
        assert!(!source.exists());
        assert_eq!(std::fs::read_dir(root.join("src")).unwrap().count(), 0);
    }

    #[test]
    fn a_destination_that_exists_is_refused_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let source = root.join("src/game.sfc");
        write(&source, b"new");
        let dest = root.join("q/game.sfc");
        write(&dest, b"existing");

        let err = place(&source, &dest).unwrap_err();
        assert!(
            err.to_string().contains("SR-1") || err.to_string().contains("io"),
            "{err}"
        );
        // Both files are untouched.
        assert_eq!(std::fs::read(&dest).unwrap(), b"existing");
        assert_eq!(std::fs::read(&source).unwrap(), b"new");
    }

    #[test]
    fn destinations_keep_the_source_tree_when_a_root_is_known() {
        let run_dir = Path::new("/lib/quarantine/run-1");
        assert_eq!(
            destination_for(
                run_dir,
                Path::new("/src/snes/a.sfc"),
                Some(Path::new("/src/snes"))
            ),
            Path::new("/lib/quarantine/run-1/a.sfc")
        );
        // Unknown root: keep the whole path so same-named files cannot collide.
        assert_eq!(
            destination_for(
                run_dir,
                Path::new("/elsewhere/a.sfc"),
                Some(Path::new("/src"))
            ),
            Path::new("/lib/quarantine/run-1/elsewhere/a.sfc")
        );
    }

    #[test]
    fn manifests_round_trip_and_start_empty() {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run-1");
        std::fs::create_dir_all(&run).unwrap();

        let mut m = Manifest::load(&run).unwrap();
        assert!(m.entries.is_empty());
        m.entries.push(Entry {
            source: "/src/a.sfc".into(),
            quarantined: PathBuf::from("quarantine/a.sfc"),
            size: 3,
            sha1: Some("aa".into()),
        });
        m.save(&run).unwrap();

        let loaded = Manifest::load(&run).unwrap();
        assert_eq!(loaded, m);
        assert_eq!(loaded.entries[0].source, PathBuf::from("/src/a.sfc"));
    }
}
