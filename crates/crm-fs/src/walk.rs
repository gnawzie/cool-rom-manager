//! Discovery: enumerate the files under a directory (docs/02-architecture.md
//! pipeline, stage 1).
//!
//! Deliberately policy-free: it decides *nothing* about what a file is or what
//! should happen to it. It also never follows symlinks — a collection root that
//! links outside itself must not be walked into, and an interrupted import's
//! `<name>.crm-tmp-<run>` staging files are skipped so a scan cannot mistake
//! half-written data for content.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crm_core::Result;

/// Suffix used by the executor while staging a write (docs/02 §Execution).
const TEMP_SUFFIX: &str = ".crm-tmp-";

/// A directory we could not enter, or an entry we could not stat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkError {
    pub path: PathBuf,
    pub reason: String,
}

/// Everything a walk found, plus what it refused to enter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walked {
    pub files: Vec<PathBuf>,
    pub errors: Vec<WalkError>,
}

impl Walked {
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// Recursively list regular files under `root`.
///
/// Sorted, so reports are reproducible across runs and machines.
pub fn walk(root: &Path) -> Result<Walked> {
    let meta =
        fs::metadata(root).map_err(|e| crm_core::Error::io(root.display().to_string(), e))?;
    if !meta.is_dir() {
        return Err(crm_core::Error::refused(
            "input",
            format!("{}: not a directory", root.display()),
        ));
    }

    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    let mut seen = BTreeSet::new();

    while let Some(dir) = dirs.pop() {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) => {
                errors.push(WalkError {
                    path: dir,
                    reason: e.to_string(),
                });
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    errors.push(WalkError {
                        path: dir.clone(),
                        reason: e.to_string(),
                    });
                    continue;
                }
            };
            let path = entry.path();
            // `file_type` costs nothing extra here and avoids following links.
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                dirs.push(path);
            } else if ft.is_file() && !is_temp_file(&path) {
                files.push(path);
            }
        }
    }

    files.sort();
    Ok(Walked { files, errors })
}

fn is_temp_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.contains(TEMP_SUFFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_files_recursively_in_a_stable_order() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("b/deep")).unwrap();
        fs::write(root.join("z.sfc"), b"z").unwrap();
        fs::write(root.join("a.sfc"), b"a").unwrap();
        fs::write(root.join("b/deep/nested.sfc"), b"n").unwrap();

        let walked = walk(root).unwrap();
        let rel: Vec<&Path> = walked
            .files
            .iter()
            .map(|p| p.strip_prefix(root).unwrap())
            .collect();
        // Sorted by path, so the output of two runs is comparable.
        assert_eq!(
            rel,
            [
                Path::new("a.sfc"),
                Path::new("b/deep/nested.sfc"),
                Path::new("z.sfc")
            ]
        );
        assert!(walked.errors.is_empty());
    }

    #[test]
    fn skips_symlinks_and_pending_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("real.sfc"), b"real").unwrap();
        fs::write(root.join("half.sfc.crm-tmp-20261201-1"), b"partial").unwrap();
        std::os::unix::fs::symlink(root.join("real.sfc"), root.join("link.sfc")).unwrap();
        fs::create_dir_all(root.join("outside")).unwrap();
        std::os::unix::fs::symlink(root.join("outside"), root.join("dirlink")).unwrap();

        let walked = walk(root).unwrap();
        assert_eq!(walked.files, vec![root.join("real.sfc")]);
        assert!(walked.errors.is_empty());
    }

    #[test]
    fn a_file_is_not_a_source_directory() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("game.sfc");
        fs::write(&f, b"x").unwrap();
        let err = walk(&f).unwrap_err();
        assert!(err.to_string().contains("not a directory"), "{err}");
    }

    #[test]
    fn a_missing_root_is_an_error_not_a_panic() {
        let err = walk(Path::new("/nonexistent/nope")).unwrap_err();
        assert!(matches!(err, crm_core::Error::Io { .. }), "{err}");
    }
}
