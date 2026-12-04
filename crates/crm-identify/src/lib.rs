//! Identify stage (docs/02-architecture.md pipeline step 2, FR-SCAN-2):
//! decide what each discovered file is, and compute its size and hashes.
//!
//! Two rules shape this crate:
//!
//! * **Never fail the scan on one bad file.** An unreadable file becomes an
//!   entry in [`Collected::errors`] and the rest of the directory is still
//!   reported (FR-SCAN-4). A ROM collection always has at least one file the
//!   tool cannot read.
//! * **Do not hash what cannot be matched yet.** Archive members are only
//!   reachable after extraction (docs/04, milestone 4), so archives are sniffed
//!   by magic and *deferred* rather than digested — hashing gigabytes of `.7z`
//!   to discover it says nothing is a waste the user pays for.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crm_core::Result;
use rayon::prelude::*;

/// What the first bytes of a file say it is.
///
/// Deliberately tiny: enough to tell "this needs extracting first" from
/// "this is loose content". Full format handling lives in docs/04 and arrives
/// with the archive milestone; unknown formats are `Other`, never an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    ArchiveZip,
    ArchiveSevenZip,
    Other,
}

impl Format {
    pub fn is_archive(self) -> bool {
        matches!(self, Format::ArchiveZip | Format::ArchiveSevenZip)
    }
}

/// Sniff a file's container from its leading bytes.
pub fn sniff(path: &Path) -> Result<Format> {
    let mut f = File::open(path).map_err(|e| crm_core::Error::io(path.display().to_string(), e))?;
    let mut magic = [0u8; 8];
    let n = f.read(&mut magic).map_err(|e| crm_core::Error::io(path.display().to_string(), e))?;
    let magic = &magic[..n];
    Ok(if magic.starts_with(b"PK\x03\x04") {
        Format::ArchiveZip
    } else if magic.starts_with(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) {
        Format::ArchiveSevenZip
    } else {
        Format::Other
    })
}

/// One file, identified and hashed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identified {
    pub path: PathBuf,
    pub size: u64,
    pub hashes: crm_hash::Hashes,
    pub format: Format,
}

/// Outcome of scanning a directory tree.
#[derive(Debug, Clone, Default)]
pub struct Collected {
    /// Files that were hashed and can be matched against a DAT.
    pub identified: Vec<Identified>,
    /// Archives found but not opened; reported, not dropped.
    pub deferred: Vec<PathBuf>,
    /// Files that existed but could not be read (FR-SCAN-4).
    pub errors: Vec<PathBuf>,
    /// Directories that could not be listed.
    pub walk_errors: Vec<crm_fs::WalkError>,
}

/// How much work to do in parallel. `0` means "one task", which keeps tests and
/// tiny scans single-threaded.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub jobs: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options { jobs: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) }
    }
}

/// Walk `root` and identify every regular file found.
pub fn collect(root: &Path, opts: &Options) -> Result<Collected> {
    let walked = crm_fs::walk(root)?;
    collect_paths(walked.files, opts, walked.errors)
}

/// Walk-and-hash a list of paths in parallel.
fn collect_paths(files: Vec<PathBuf>, opts: &Options, walk_errors: Vec<crm_fs::WalkError>) -> Result<Collected> {
    let results: Vec<(PathBuf, Result<Identified>)> = if opts.jobs > 1 && files.len() > 1 {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(opts.jobs).build().expect("valid thread pool");
        pool.install(|| files.par_iter().map(|p| (p.clone(), identify(p))).collect())
    } else {
        files.iter().map(|p| (p.clone(), identify(p))).collect()
    };

    let mut out = Collected { walk_errors, ..Default::default() };
    for (path, r) in results {
        match r {
            Ok(id) => {
                if id.format.is_archive() {
                    out.deferred.push(id.path);
                } else {
                    out.identified.push(id);
                }
            }
            Err(_) => out.errors.push(path),
        }
    }
    Ok(out)
}

/// Identify one file: sniff first, then hash only if it is loose content.
pub fn identify(path: &Path) -> Result<Identified> {
    let format = sniff(path)?;
    if format.is_archive() {
        let size = meta(path)?.len();
        return Ok(Identified { path: path.to_path_buf(), size, hashes: Default::default(), format });
    }
    Ok(Identified { path: path.to_path_buf(), size: meta(path)?.len(), hashes: crm_hash::file(path)?, format })
}

fn meta(path: &Path) -> Result<std::fs::Metadata> {
    std::fs::metadata(path).map_err(|e| crm_core::Error::io(path.display().to_string(), e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn sniffs_by_magic_not_extension() {
        let d = dir();
        // A mislabelled archive must still be recognized: the extension lies
        // constantly in the wild ("Game (Unl).zip" containing a RAR, etc.).
        let zip = d.path().join("mislabelled.sfc");
        std::fs::write(&zip, b"PK\x03\x04rest").unwrap();
        let z7 = d.path().join("looks-like-a-rom.7z");
        std::fs::write(&z7, [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c, 0x00, 0x00]).unwrap();
        let plain = d.path().join("real.sfc");
        std::fs::write(&plain, b"SNES contents").unwrap();

        assert_eq!(sniff(&zip).unwrap(), Format::ArchiveZip);
        assert_eq!(sniff(&z7).unwrap(), Format::ArchiveSevenZip);
        assert_eq!(sniff(&plain).unwrap(), Format::Other);
        assert!(Format::ArchiveZip.is_archive());
        assert!(!Format::Other.is_archive());
    }

    #[test]
    fn collects_loose_files_and_defers_archives() {
        let d = dir();
        let root = d.path();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.sfc"), b"abc").unwrap();
        std::fs::write(root.join("sub/b.sfc"), b"def").unwrap();
        std::fs::write(root.join("c.7z"), [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c, 1, 2]).unwrap();

        let c = collect(root, &Options { jobs: 1 }).unwrap();
        assert_eq!(c.identified.len(), 2);
        assert_eq!(c.deferred, vec![root.join("c.7z")]);
        assert!(c.errors.is_empty());

        let a = c.identified.iter().find(|f| f.path.ends_with("a.sfc")).unwrap();
        assert_eq!(a.size, 3);
        assert_eq!(a.hashes.crc32, Some(0x3524_41c2));
        assert_eq!(a.hashes.sha1.as_deref(), Some("a9993e364706816aba3e25717850c26c9cd0d89d"));
        assert_eq!(a.format, Format::Other);
    }

    #[test]
    fn parallel_and_serial_agree() {
        let d = dir();
        for i in 0..16 {
            std::fs::write(d.path().join(format!("f{i}.bin")), vec![i as u8; 1000]).unwrap();
        }
        let serial = collect(d.path(), &Options { jobs: 1 }).unwrap();
        let parallel = collect(d.path(), &Options { jobs: 4 }).unwrap();
        assert_eq!(serial.identified, parallel.identified);
        // collect sorts via the walk, so ordering is deterministic either way.
        assert_eq!(serial.identified.len(), 16);
    }

    #[test]
    fn a_missing_root_is_an_error() {
        let err = collect(Path::new("/nonexistent/nope"), &Options::default()).unwrap_err();
        assert!(matches!(err, crm_core::Error::Io { .. }), "{err}");
    }

    #[test]
    fn identify_reports_a_missing_file_as_an_error() {
        assert!(identify(Path::new("/nonexistent/file.bin")).is_err());
    }
}