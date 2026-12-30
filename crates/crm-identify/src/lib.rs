//! Identify stage (docs/02-architecture.md pipeline step 2, FR-SCAN-2):
//! decide what each discovered file is, and compute its size and hashes.
//!
//! Two rules shape this crate:
//!
//! * **Never fail the scan on one bad file.** An unreadable file becomes an
//!   entry in [`Collected::errors`] and the rest of the directory is still
//!   reported (FR-SCAN-4). A ROM collection always has at least one file the
//!   tool cannot read.
//! * **Hash what can be matched.** ZIP and 7z members are streamed and
//!   hashed without extraction (milestone 4), so they match against DATs
//!   like loose files — hashing the container itself would discover nothing
//!   and burn the user's time.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crm_core::plan::{ArchiveKind, ArchiveMember};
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
    let n = f
        .read(&mut magic)
        .map_err(|e| crm_core::Error::io(path.display().to_string(), e))?;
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
    /// Where the bytes live: the file itself for loose content, or the
    /// `container!member` address for an archive member.
    pub path: PathBuf,
    /// Set when the bytes live inside an archive.
    pub member: Option<ArchiveMember>,
    pub size: u64,
    pub hashes: crm_hash::Hashes,
    pub format: Format,
}

/// Outcome of scanning a directory tree.
#[derive(Debug, Clone, Default)]
pub struct Collected {
    /// Files that were hashed and can be matched against a DAT.
    pub identified: Vec<Identified>,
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
        Options {
            jobs: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1),
        }
    }
}

/// Walk `root` and identify every regular file found.
pub fn collect(root: &Path, opts: &Options) -> Result<Collected> {
    let walked = crm_fs::walk(root)?;
    collect_paths(walked.files, opts, walked.errors)
}

/// Walk-and-hash a list of paths in parallel.
fn collect_paths(
    files: Vec<PathBuf>,
    opts: &Options,
    walk_errors: Vec<crm_fs::WalkError>,
) -> Result<Collected> {
    // One input file can yield several Identifieds (a ZIP's members), so
    // identification is a fan-out: collect the (display path, result) pairs
    // and flatten them in walk order.
    let results: Vec<Vec<(PathBuf, Result<Identified>)>> = if opts.jobs > 1 && files.len() > 1 {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(opts.jobs)
            .build()
            .expect("valid thread pool");
        pool.install(|| files.par_iter().map(|p| identify_many(p)).collect())
    } else {
        files.iter().map(|p| identify_many(p)).collect()
    };

    let mut out = Collected {
        walk_errors,
        ..Default::default()
    };
    for group in results {
        for (path, r) in group {
            match r {
                Ok(id) => out.identified.push(id),
                Err(_) => out.errors.push(path),
            }
        }
    }
    Ok(out)
}

/// Identify one discovered file: sniff first, then hash.
///
/// A loose file yields one entry. An archive (ZIP or 7z) yields one entry
/// per safe member, each streamed and hashed through [`crm_archive`] —
/// the member's `format` is [`Format::Other`] because the member itself is
/// content, not a container. The returned display path is the
/// `container!member` address for members.
///
/// A member that fails to read becomes an `Err` for that member only; the
/// rest of the archive is still reported (FR-SCAN-4).
pub fn identify_many(path: &Path) -> Vec<(PathBuf, Result<Identified>)> {
    let format = match sniff(path) {
        Ok(f) => f,
        Err(e) => return vec![(path.to_path_buf(), Err(e))],
    };
    match format {
        Format::ArchiveZip | Format::ArchiveSevenZip => {
            let kind = match format {
                Format::ArchiveZip => ArchiveKind::Zip,
                _ => ArchiveKind::SevenZip,
            };
            let members = match crm_archive::list(path) {
                Ok(m) => m,
                Err(e) => return vec![(path.to_path_buf(), Err(e))],
            };
            if kind == ArchiveKind::SevenZip {
                // One sequential pass over the folder: per-member
                // hashing would re-decompress predecessors O(n²) times.
                return match crm_archive::hash_sevenz_members(path) {
                    Ok(hashed) => {
                        let sizes: std::collections::HashMap<&str, u64> =
                            members.iter().map(|m| (m.name.as_str(), m.size)).collect();
                        hashed
                            .into_iter()
                            .map(|(name, hashes)| {
                                let member = ArchiveMember {
                                    archive: path.to_path_buf(),
                                    name,
                                    kind,
                                };
                                let display = PathBuf::from(member.display());
                                let size = sizes.get(member.name.as_str()).copied().unwrap_or(0);
                                (
                                    display.clone(),
                                    Ok(Identified {
                                        path: display,
                                        member: Some(member),
                                        size,
                                        hashes,
                                        format: Format::Other,
                                    }),
                                )
                            })
                            .collect()
                    }
                    Err(e) => vec![(path.to_path_buf(), Err(e))],
                };
            }
            members
                .into_iter()
                .map(|info| {
                    let member = ArchiveMember {
                        archive: path.to_path_buf(),
                        name: info.name.clone(),
                        kind,
                    };
                    let display = PathBuf::from(member.display());
                    let result = crm_archive::hash_member(&member).map(|hashes| Identified {
                        path: display.clone(),
                        member: Some(member),
                        size: info.size,
                        hashes,
                        format: Format::Other,
                    });
                    (display, result)
                })
                .collect()
        }
        Format::Other => {
            match meta(path).and_then(|m| crm_hash::file(path).map(|hashes| (m.len(), hashes))) {
                Ok((size, hashes)) => vec![(
                    path.to_path_buf(),
                    Ok(Identified {
                        path: path.to_path_buf(),
                        member: None,
                        size,
                        hashes,
                        format,
                    }),
                )],
                Err(e) => vec![(path.to_path_buf(), Err(e))],
            }
        }
    }
}

/// Identify one loose file.
///
/// Convenience for single-file callers; archives fan out to one entry per
/// member, so use [`identify_many`] for those.
pub fn identify(path: &Path) -> Result<Identified> {
    match sniff(path)? {
        Format::ArchiveZip | Format::ArchiveSevenZip => Err(crm_core::Error::refused(
            "archive",
            format!(
                "{} is an archive with one entry per member; use identify_many",
                path.display()
            ),
        )),
        _ => identify_many(path)
            .into_iter()
            .next()
            .map(|(_, r)| r)
            .unwrap(),
    }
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
    fn collects_loose_files_and_reports_corrupt_archives_as_errors() {
        let d = dir();
        let root = d.path();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.sfc"), b"abc").unwrap();
        std::fs::write(root.join("sub/b.sfc"), b"def").unwrap();
        // Magic bytes but no real header: an archive that cannot be opened
        // is an error for that file only, never a reason to drop the scan.
        std::fs::write(
            root.join("c.7z"),
            [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c, 1, 2],
        )
        .unwrap();

        let c = collect(root, &Options { jobs: 1 }).unwrap();
        assert_eq!(c.identified.len(), 2);
        assert_eq!(c.errors, vec![root.join("c.7z")]);

        let a = c
            .identified
            .iter()
            .find(|f| f.path.ends_with("a.sfc"))
            .unwrap();
        assert_eq!(a.size, 3);
        assert_eq!(a.hashes.crc32, Some(0x3524_41c2));
        assert_eq!(
            a.hashes.sha1.as_deref(),
            Some("a9993e364706816aba3e25717850c26c9cd0d89d")
        );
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

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};
        let mut writer = ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, data) in entries {
            writer
                .start_file(
                    *name,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
                )
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn zip_members_are_hashed_and_addressed_as_container_member() {
        let d = dir();
        let root = d.path();
        std::fs::write(root.join("loose.sfc"), b"loose").unwrap();
        let pack = root.join("pack.zip");
        make_zip(
            &pack,
            &[("inner/game.sfc", b"abc"), ("other.bin", b"hello")],
        );

        let c = collect(root, &Options { jobs: 1 }).unwrap();
        assert_eq!(c.identified.len(), 3, "loose file plus two members");
        assert!(c.errors.is_empty());

        let game = c.identified.iter().find(|f| f.member.is_some()).unwrap();
        assert_eq!(
            game.path,
            PathBuf::from(format!("{}!inner/game.sfc", pack.display()))
        );
        let member = game.member.as_ref().unwrap();
        assert_eq!(member.archive, pack);
        assert_eq!(member.name, "inner/game.sfc");
        assert_eq!(member.kind, ArchiveKind::Zip);
        assert_eq!(game.size, 3);
        assert_eq!(game.hashes.crc32, Some(0x3524_41c2));
        assert_eq!(game.format, Format::Other);
    }

    fn make_sevenz(path: &Path, entries: &[(&str, &[u8])]) {
        use sevenz_rust::{SevenZArchiveEntry, SevenZWriter};
        let scratch = dir();
        let mut writer = SevenZWriter::create(path).unwrap();
        for (i, (name, data)) in entries.iter().enumerate() {
            let src = scratch.path().join(format!("src-{i}"));
            std::fs::write(&src, data).unwrap();
            writer
                .push_archive_entry(
                    SevenZArchiveEntry::from_path(&src, (*name).to_string()),
                    Some(std::fs::File::open(&src).unwrap()),
                )
                .unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn sevenz_members_are_hashed_and_addressed_as_container_member() {
        let d = dir();
        let root = d.path();
        let pack = root.join("pack.7z");
        make_sevenz(
            &pack,
            &[("inner/game.sfc", b"abc"), ("other.bin", b"hello")],
        );

        let c = collect(root, &Options { jobs: 1 }).unwrap();
        assert_eq!(c.identified.len(), 2, "one entry per member");
        assert!(c.errors.is_empty());

        let game = c
            .identified
            .iter()
            .find(|f| {
                f.member
                    .as_ref()
                    .is_some_and(|m| m.name == "inner/game.sfc")
            })
            .unwrap();
        let member = game.member.as_ref().unwrap();
        assert_eq!(member.archive, pack);
        assert_eq!(member.name, "inner/game.sfc");
        assert_eq!(member.kind, ArchiveKind::SevenZip);
        assert_eq!(game.size, 3);
        assert_eq!(game.hashes.crc32, Some(0x3524_41c2));
        assert_eq!(game.format, Format::Other);
    }

    #[test]
    fn survey_matches_a_sevenz_member_against_the_dat() {
        use crm_core::matching::{Matcher, Tier};
        let d = dir();
        let root = d.path();
        make_sevenz(&root.join("pack.7z"), &[("messy name.sfc", b"abc")]);
        let dat = crm_dat::load(
            std::io::Cursor::new(
                r#"<?xml version="1.0"?>
<datafile><header><name>Test System</name></header>
  <game name="Test Game (USA)">
    <rom name="test.sfc" size="3" crc="352441c2" md5="900150983cd24fb0d6963f7d28e17f72" sha1="a9993e364706816aba3e25717850c26c9cd0d89d"/>
  </game></datafile>#
                    .to_string(),
            ),
            crm_core::dat::DatGroup::NoIntro,
        )
        .unwrap();
        let matcher = Matcher::new(Some(&dat), None);
        let inventory = survey::run(root, &matcher, &Options { jobs: 1 }).unwrap();

        assert_eq!(inventory.candidates.len(), 1);
        let candidate = &inventory.candidates[0];
        assert_eq!(candidate.classification.tier, Some(Tier::Primary));
        assert_eq!(candidate.release.as_deref(), Some("Test Game (USA)"));
        assert_eq!(candidate.component.as_deref(), Some("test.sfc"));
        assert!(candidate.member.is_some());
    }

    #[test]
    fn survey_matches_a_zip_member_against_the_dat() {
        use crm_core::matching::{Matcher, Tier};
        let d = dir();
        let root = d.path();
        make_zip(&root.join("pack.zip"), &[("messy name.sfc", b"abc")]);
        let dat = crm_dat::load(
            std::io::Cursor::new(
                r#"<?xml version="1.0"?>
<datafile><header><name>Test System</name></header>
  <game name="Test Game (USA)">
    <rom name="test.sfc" size="3" crc="352441c2" md5="900150983cd24fb0d6963f7d28e17f72" sha1="a9993e364706816aba3e25717850c26c9cd0d89d"/>
  </game></datafile>"#
                    .to_string(),
            ),
            crm_core::dat::DatGroup::NoIntro,
        )
        .unwrap();
        let matcher = Matcher::new(Some(&dat), None);
        let inventory = survey::run(root, &matcher, &Options { jobs: 1 }).unwrap();

        assert_eq!(inventory.candidates.len(), 1);
        let candidate = &inventory.candidates[0];
        assert_eq!(candidate.classification.tier, Some(Tier::Primary));
        assert_eq!(candidate.release.as_deref(), Some("Test Game (USA)"));
        assert_eq!(candidate.component.as_deref(), Some("test.sfc"));
        assert!(candidate.member.is_some());
    }
}
/// Survey: everything under a directory, identified *and* classified.
///
/// Shared by `crm scan` (report) and `crm import` (plan) so the two can never
/// disagree about what a file is: the classification is a pure call into
/// [`crm_core::matching`], and this module only supplies the facts.
pub mod survey {
    use crm_core::dat::Dat;
    use crm_core::matching::{verdict_release, FileHashes, Matcher, Tier};
    use crm_core::plan::Candidate;

    use crate::{Collected, Options};

    /// The DAT a verdict came from — needed to resolve names and metadata.
    fn tier_dat<'a>(
        matcher: &'a Matcher<'a>,
        c: &crm_core::matching::Classification,
    ) -> Option<&'a Dat> {
        match c.tier {
            Some(Tier::Primary) => matcher.primary(),
            Some(Tier::Legacy) => matcher.legacy(),
            None => None,
        }
    }

    /// Walk, hash and classify `root` against `matcher`.
    pub fn run(
        root: &std::path::Path,
        matcher: &Matcher<'_>,
        opts: &Options,
    ) -> crm_core::Result<Inventory> {
        let collected: Collected = crate::collect(root, opts)?;
        let mut candidates = Vec::with_capacity(collected.identified.len());
        for identified in collected.identified {
            let hashes = FileHashes::new(
                identified.size,
                identified.hashes.crc32,
                identified.hashes.md5.clone(),
                identified.hashes.sha1.clone(),
            );
            let classification = matcher.classify(&hashes);
            let hit = verdict_release(&classification.verdict);
            let (release, component, components, strip) = hit
                .and_then(|id| tier_dat(matcher, &classification).and_then(|d| d.release(id)))
                .map(|r| {
                    (
                        Some(r.name.clone()),
                        r.payload().map(|c| c.name.clone()),
                        r.components.len(),
                        r.payload().and_then(crm_core::header::strip_size_for),
                    )
                })
                .unwrap_or((None, None, 0, None));
            candidates.push(Candidate {
                source: identified.path,
                member: identified.member,
                hashes,
                classification,
                release,
                component,
                components,
                strip,
            });
        }
        Ok(Inventory {
            candidates,
            errors: collected.errors,
            walk_errors: collected.walk_errors,
        })
    }

    /// Everything a survey found, including what it could not do with.
    #[derive(Debug)]
    pub struct Inventory {
        pub candidates: Vec<Candidate>,
        /// Files that existed but could not be read (FR-SCAN-4).
        pub errors: Vec<std::path::PathBuf>,
        pub walk_errors: Vec<crm_fs::WalkError>,
    }

    impl Inventory {
        pub fn matched(&self, tier: Tier) -> impl Iterator<Item = &Candidate> + '_ {
            self.candidates
                .iter()
                .filter(move |c| c.classification.tier == Some(tier))
        }

        pub fn unknown(&self) -> impl Iterator<Item = &Candidate> + '_ {
            self.candidates
                .iter()
                .filter(|c| c.classification.tier.is_none())
        }
    }
}
