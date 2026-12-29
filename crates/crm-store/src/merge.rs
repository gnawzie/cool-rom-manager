//! Merge groups (FR-LIB-3): one game = one container.
//!
//! [`merge_system`] takes a system directory of loose, DAT-matched files
//! and repacks every title with more than one version into a single
//! `<title>.zip`. The container is written to a temp name, re-opened, and
//! every member re-hashed against the source before any original moves —
//! then originals are released through the quarantine manifest (never
//! deleted), so a merge is always reversible.
//!
//! Files already inside archives are left alone: merging is idempotent.
//! Singletons stay loose. Multi-component releases (multi-disc) are not
//! merged here; they are their own FR-LIB-3 shape.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crm_core::dat::{Dat, Release};
use crm_core::matching::{verdict_release, FileHashes, Matcher};
use crm_identify::{Collected, Identified};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Outcome of a merge pass.
#[derive(Debug, Clone, Default)]
pub struct MergeReport {
    /// Container paths written (or that would be written, on a dry run).
    pub merged: Vec<PathBuf>,
    /// Loose files released into quarantine, in the order they moved.
    pub quarantined: Vec<PathBuf>,
    /// Titles left alone because they had a single version.
    pub singletons: usize,
}

/// Repack multi-version titles in `collected` into `<title>.zip`
/// containers inside the system directory holding `collected`.
///
/// `library` is the collection root: quarantined originals land under
/// `library/quarantine/<run>/` with a manifest, exactly as import does.
pub fn merge_system(
    collected: &Collected,
    primary: &Dat,
    legacy: Option<&Dat>,
    library: &Path,
    dry_run: bool,
) -> std::io::Result<MergeReport> {
    let matcher = Matcher::new(Some(primary), legacy);
    let mut by_title: BTreeMap<String, Vec<(&Identified, &Release)>> = BTreeMap::new();
    for f in &collected.identified {
        if f.member.is_some() {
            continue; // Already containerised: leave it.
        }
        let hashes = FileHashes::new(
            f.size,
            f.hashes.crc32,
            f.hashes.md5.clone(),
            f.hashes.sha1.clone(),
        );
        let c = matcher.classify(&hashes);
        let Some(id) = verdict_release(&c.verdict) else {
            continue;
        };
        let dat = match c.tier {
            Some(crm_core::matching::Tier::Primary) => Some(primary),
            Some(crm_core::matching::Tier::Legacy) => legacy,
            None => None,
        };
        let Some(dat) = dat else { continue };
        let Some(release) = dat.release(id) else {
            continue;
        };
        let title = release
            .parsed
            .as_ref()
            .map(|p| p.title.clone())
            .unwrap_or_else(|| release.name.clone());
        by_title.entry(title).or_default().push((f, release));
    }

    let system_dir = collected
        .identified
        .first()
        .and_then(|f| f.path.parent().map(Path::to_path_buf))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "nothing to merge"))?;

    let mut report = MergeReport::default();
    let run = format!("merge-{}", crm_fs::journal::new_run_id());
    let run_dir = library.join(crm_fs::quarantine::QUARANTINE_DIR).join(&run);
    let mut manifest = crm_fs::quarantine::Manifest::load(&run_dir)
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    for (title, members) in &by_title {
        // Distinct releases only: duplicate copies of one release are a
        // verify problem, not a merge.
        let distinct: std::collections::BTreeSet<_> = members.iter().map(|(_, r)| r.id).collect();
        if distinct.len() < 2 {
            report.singletons += members.len();
            continue;
        }
        let container = system_dir.join(format!(
            "{}.zip",
            crm_core::plan::safe_file_name(title)
                .map_err(|e| std::io::Error::other(e.to_string()))?
        ));
        if container.exists() {
            continue; // Never clobber an existing container.
        }
        let tmp = system_dir.join(format!(
            "{}.zip.tmp",
            container.file_stem().unwrap_or_default().to_string_lossy()
        ));
        write_container(&tmp, members)?;
        verify_container(&tmp, members)?;
        report.merged.push(container.clone());
        if dry_run {
            std::fs::remove_file(&tmp)?;
            continue;
        }
        std::fs::rename(&tmp, &container)?;
        crm_fs::quarantine::fsync_dir(&system_dir)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        for (f, _) in members {
            let dest = crm_fs::quarantine::destination_for(&run_dir, &f.path, Some(&system_dir));
            let placed = crm_fs::quarantine::place(&f.path, &dest)
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            manifest.entries.push(crm_fs::quarantine::Entry {
                source: f.path.clone(),
                quarantined: placed
                    .strip_prefix(&run_dir)
                    .unwrap_or(&placed)
                    .to_path_buf(),
                size: std::fs::metadata(&placed).map(|m| m.len()).unwrap_or(0),
                sha1: crm_hash::file(&placed).ok().and_then(|h| h.sha1),
            });
            report.quarantined.push(placed);
        }
        manifest
            .save(&run_dir)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    Ok(report)
}

/// Write one `<title>.zip` at `tmp` from `members`, using the DAT's first
/// component name for each entry. Stored (no recompression): ROM payloads
/// are already compressed, and re-hashing is the safety check that matters.
fn write_container(tmp: &Path, members: &[(&Identified, &Release)]) -> std::io::Result<()> {
    let file = File::create(tmp)?;
    let mut zip = ZipWriter::new(file);
    for (f, release) in members {
        let entry_name = release
            .components
            .first()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| {
                f.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        zip.start_file(
            &entry_name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )?;
        let mut input = File::open(&f.path)?;
        std::io::copy(&mut input, &mut zip)?;
    }
    zip.finish()?;
    Ok(())
}

/// Re-open the container and hash every member against its source.
fn verify_container(tmp: &Path, members: &[(&Identified, &Release)]) -> std::io::Result<()> {
    let file = File::open(tmp)?;
    let mut zip = zip::ZipArchive::new(file)?;
    if zip.len() != members.len() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "container has {} members, expected {}",
                zip.len(),
                members.len()
            ),
        ));
    }
    for (f, release) in members {
        let entry_name = release
            .components
            .first()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| {
                f.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        let mut entry = zip.by_name(&entry_name).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::NotFound, format!("{entry_name}: {e}"))
        })?;
        if entry.size() != f.size {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "member {entry_name} size {} != source {}",
                    entry.size(),
                    f.size
                ),
            ));
        }
        let mut buf = Vec::with_capacity(f.size as usize);
        entry.read_to_end(&mut buf)?;
        let hashes = crm_hash::from_bytes(&buf).expect("hashing in-memory member");
        if hashes != f.hashes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("member {entry_name} does not hash like its source"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_core::dat::{Component, ComponentRole, DatGroup, DatSet, ReleaseId};
    use crm_core::naming::ParsedName;
    use crm_hash::Hashes;

    fn hashes_of(bytes: &[u8]) -> Hashes {
        crm_hash::from_bytes(bytes).unwrap()
    }

    fn release(id: u32, name: &str, title: &str, comp: &str, bytes: &[u8]) -> Release {
        let h = hashes_of(bytes);
        Release {
            id: ReleaseId(id),
            name: name.into(),
            parsed: Some(ParsedName::unknown(title)),
            components: vec![Component {
                name: comp.into(),
                role: ComponentRole::Data,
                size: Some(bytes.len() as u64),
                crc32: h.crc32,
                md5: h.md5.clone(),
                sha1: h.sha1.clone(),
                header: None,
                merged: None,
            }],
            parent_name: None,
            comment: None,
        }
    }

    #[test]
    fn merges_two_versions_into_one_zip_and_quarantines_originals() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path();
        let system_dir = library.join("library/snes");
        std::fs::create_dir_all(&system_dir).unwrap();
        let usa = b"abc";
        let eu = b"hello";
        std::fs::write(system_dir.join("game-usa.sfc"), usa).unwrap();
        std::fs::write(system_dir.join("game-eu.sfc"), eu).unwrap();
        let mut primary = Dat {
            set: DatSet::unknown(DatGroup::NoIntro),
            releases: vec![
                release(0, "Game (USA)", "Game", "game-usa.sfc", usa),
                release(1, "Game (Europe)", "Game", "game-eu.sfc", eu),
            ],
        };
        crm_dat::annotate(&mut primary);
        let collected =
            crm_identify::collect(&system_dir, &crm_identify::Options { jobs: 1 }).unwrap();

        let report = merge_system(&collected, &primary, None, library, false).unwrap();
        assert_eq!(report.merged.len(), 1, "{report:?}");
        assert_eq!(report.quarantined.len(), 2);
        assert!(report.merged[0].is_file());
        assert!(!system_dir.join("game-usa.sfc").exists());
        assert!(!system_dir.join("game-eu.sfc").exists());
        let members = crm_archive::list(&report.merged[0]).unwrap();
        assert_eq!(members.len(), 2);
        let mut names: Vec<_> = members.iter().map(|m| m.name.clone()).collect();
        names.sort();
        assert_eq!(names, vec!["game-eu.sfc", "game-usa.sfc"]);
        // Quarantine manifest records both originals.
        let run_dir = library
            .join("quarantine")
            .read_dir()
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            crm_fs::quarantine::Manifest::load(&run_dir)
                .unwrap()
                .entries
                .len(),
            2
        );
    }

    #[test]
    fn singletons_stay_loose() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path();
        let system_dir = library.join("library/snes");
        std::fs::create_dir_all(&system_dir).unwrap();
        let solo = b"abc";
        std::fs::write(system_dir.join("solo.sfc"), solo).unwrap();
        let mut primary = Dat {
            set: DatSet::unknown(DatGroup::NoIntro),
            releases: vec![release(0, "Solo (USA)", "Solo", "solo.sfc", solo)],
        };
        crm_dat::annotate(&mut primary);
        let collected =
            crm_identify::collect(&system_dir, &crm_identify::Options { jobs: 1 }).unwrap();
        let report = merge_system(&collected, &primary, None, library, false).unwrap();
        assert!(report.merged.is_empty());
        assert_eq!(report.singletons, 1);
        assert!(system_dir.join("solo.sfc").is_file());
    }

    #[test]
    fn dry_run_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path();
        let system_dir = library.join("library/snes");
        std::fs::create_dir_all(&system_dir).unwrap();
        let usa = b"abc";
        let eu = b"hello";
        std::fs::write(system_dir.join("game-usa.sfc"), usa).unwrap();
        std::fs::write(system_dir.join("game-eu.sfc"), eu).unwrap();
        let mut primary = Dat {
            set: DatSet::unknown(DatGroup::NoIntro),
            releases: vec![
                release(0, "Game (USA)", "Game", "game-usa.sfc", usa),
                release(1, "Game (Europe)", "Game", "game-eu.sfc", eu),
            ],
        };
        crm_dat::annotate(&mut primary);
        let collected =
            crm_identify::collect(&system_dir, &crm_identify::Options { jobs: 1 }).unwrap();
        let report = merge_system(&collected, &primary, None, library, true).unwrap();
        assert_eq!(report.merged.len(), 1);
        assert!(report.quarantined.is_empty());
        assert!(system_dir.join("game-usa.sfc").is_file());
        assert!(!system_dir.join("Game.zip").exists());
    }
}
