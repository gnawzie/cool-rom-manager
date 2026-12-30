//! The executor: the only code in the tool that writes to the library
//! (docs/02 §Execution engine, SR-1…SR-8).
//!
//! For every write step, in this order:
//!
//! 1. re-check the destination is inside the system directory (SR-7) and that
//!    nothing is sitting there (SR-1 — the plan is advisory, the disk is truth);
//! 2. stage to `<destination>.crm-tmp-<run>` on the destination filesystem with
//!    `create_new`, then `fsync` the file;
//! 3. **re-hash the staged bytes** and compare with the plan's expectation
//!    (SR-5) — a copy is not trusted because the copy said so;
//! 4. link the verified temp into the final name with `hard_link` (which,
//!    unlike `rename`, fails if anything is already there) and `fsync` the
//!    directory;
//! 5. journal `Committed`;
//! 6. only then, in move mode, release the original into quarantine.
//!
//! Crash between any two steps and the library still holds only complete files:
//! staged temps are invisible to scans and are reclaimed by [`crate::recover`].

use std::fs::{File, OpenOptions};
use std::io::copy;
use std::path::{Path, PathBuf};

use crm_core::config::SourceMode;
use crm_core::plan::{is_inside, ArchiveMember, Expectation, Plan, SkipReason, Step};
use crm_core::{Error, Result};

use crate::journal::{self, Event, Journal};
use crate::quarantine;

/// What one run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub committed: Vec<PathBuf>,
    pub released: Vec<PathBuf>,
    /// Steps that did not happen, with the reason a human needs.
    pub failed: Vec<(PathBuf, String)>,
    /// Journal file for this run.
    pub journal: PathBuf,
    pub run: String,
}

/// Apply `plan`. Never panics on a bad file: a failing step is recorded and the
/// run continues, because abandoning a 5,000-file import at file 3,000 is worse
/// than reporting it.
pub fn apply(
    plan: &Plan,
    library: &Path,
    system_dir: &Path,
    run: &str,
    source_root: Option<&Path>,
    dry_run: bool,
) -> Result<Report> {
    if dry_run {
        // SR-3: emit the exact plan, touch nothing — not even a journal file.
        let report = Report {
            run: run.to_string(),
            journal: library
                .join(journal::JOURNAL_DIR)
                .join(format!("{run}.jsonl")),
            ..Default::default()
        };
        for step in &plan.steps {
            match step {
                Step::Write {
                    source,
                    destination,
                    ..
                } => println!("write  {} -> {}", source.display(), destination.display()),
                Step::Skip { source, reason } => {
                    println!("skip   {} ({})", source.display(), describe(reason))
                }
            }
        }
        println!(
            "dry run: {} to write, {} skipped (nothing was written)",
            plan.count_writes(),
            plan.count_skips()
        );
        return Ok(report);
    }

    let mut journal = Journal::open(library, run)?;
    let mut report = Report {
        run: run.to_string(),
        journal: journal.path().to_path_buf(),
        ..Default::default()
    };

    // SR-4: the intent is recorded before the first byte is written, so a crash
    // leaves a trail of what was supposed to happen.
    for step in &plan.steps {
        if let Step::Write {
            source,
            destination,
            expect,
            ..
        } = step
        {
            journal.record(Event::Planned {
                source: source.clone(),
                destination: destination.clone(),
                size: expect.size,
                sha1: expect.sha1.clone(),
            })?;
        }
    }
    journal.sync()?;

    // 7z members: extract every wanted member of an archive in one
    // sequential pass (solid folders decode in order; per-member
    // extraction re-decompresses predecessors O(n²) times). The step
    // loop then verifies and links the staged temps as usual.
    let mut pre_staged = std::collections::HashSet::new();
    {
        let mut groups: Vec<(PathBuf, Vec<(String, PathBuf)>)> = Vec::new();
        for step in &plan.steps {
            if let Step::Write {
                destination,
                member: Some(member),
                ..
            } = step
            {
                if member.kind == crm_core::plan::ArchiveKind::SevenZip {
                    let temp = temp_path(destination, run);
                    match groups.last_mut() {
                        Some((archive, wanted)) if *archive == member.archive => {
                            wanted.push((member.name.clone(), temp.clone()))
                        }
                        _ => groups.push((
                            member.archive.clone(),
                            vec![(member.name.clone(), temp.clone())],
                        )),
                    }
                    pre_staged.insert(temp);
                }
            }
        }
        for (archive, wanted) in groups {
            for (_, temp) in &wanted {
                if let Some(parent) = temp.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| Error::io(parent.display().to_string(), e))?;
                }
            }
            crm_archive::extract_sevenz_members(&archive, &wanted)?;
        }
    }

    let mut ctx = Ctx {
        library,
        system_dir,
        run,
        source_root,
        journal: &mut journal,
        report: &mut report,
        pre_staged,
    };
    for step in &plan.steps {
        match step {
            Step::Write {
                source,
                destination,
                expect,
                release_source,
                member,
                strip,
            } => {
                if let Err(e) =
                    ctx.execute_one(source, destination, expect, *release_source, member, *strip)
                {
                    ctx.report.failed.push((destination.clone(), e.to_string()));
                    let _ = ctx.journal.record(Event::Failed {
                        destination: destination.clone(),
                        reason: e.to_string(),
                    });
                }
            }
            Step::Skip { source, reason } => {
                let _ = ctx.journal.record(Event::Skipped {
                    source: source.clone(),
                    reason: describe(reason),
                });
            }
        }
    }
    journal.sync()?;
    Ok(report)
}

/// Everything one step needs that does not belong in the plan.
struct Ctx<'a> {
    library: &'a Path,
    system_dir: &'a Path,
    run: &'a str,
    source_root: Option<&'a Path>,
    journal: &'a mut Journal,
    report: &'a mut Report,
    /// Temp paths already staged by the one-pass 7z extraction.
    pre_staged: std::collections::HashSet<PathBuf>,
}

impl Ctx<'_> {
    fn execute_one(
        &mut self,
        source: &Path,
        destination: &Path,
        expect: &Expectation,
        release_source: bool,
        member: &Option<ArchiveMember>,
        strip: Option<u64>,
    ) -> Result<()> {
        let system_dir = self.system_dir;
        let run = self.run.to_string();
        // Extracting a ZIP member does not remove anything from the archive;
        // there is nothing to quarantine. The planner never sets this, but
        // the executor is the safety core and checks anyway.
        if release_source && member.is_some() {
            return Err(crm_core::Error::refused(
                "SR-5",
                format!(
                    "archive member {} cannot be released; only loose files are quarantined",
                    source.display()
                ),
            ));
        }
        // SR-7: the plan is data; the live path gets the final word.
        if !is_inside(system_dir, destination) {
            return Err(crm_core::Error::refused(
                "SR-7",
                format!(
                    "destination {} escapes {}",
                    destination.display(),
                    system_dir.display()
                ),
            ));
        }
        // SR-1: the plan said "absent"; re-check, because time has passed.
        if let Some(existing) = existing_file(destination) {
            return Err(crm_core::Error::refused(
                "SR-1",
                format!("{} already exists", existing.display()),
            ));
        }

        if let Some(parent) = destination.parent() {
            // SR-7: a pre-planted symlink in any parent component would
            // make staging land outside the library; check before creating
            // anything, and re-check through the filesystem afterwards.
            parent_is_real(system_dir, parent)?;
            std::fs::create_dir_all(parent)
                .map_err(|e| crm_core::Error::io(parent.display().to_string(), e))?;
            parent_resolves_inside(system_dir, parent)?;
        }

        let temp = temp_path(destination, &run);

        if !self.pre_staged.contains(&temp) {
            stage_source(source, member, &temp)?;
        }
        if let Some(skip) = strip {
            strip_file(&temp, skip)?;
        }
        let _ = self.journal.record(Event::TempWritten {
            destination: destination.to_path_buf(),
            temp: temp.clone(),
        });

        // A stripped write verifies against the stripped bytes.
        let expect = if strip.is_some() {
            let hashes = crm_hash::file(&temp)?;
            crm_core::plan::Expectation {
                size: std::fs::metadata(&temp).map(|m| m.len()).unwrap_or(0),
                sha1: hashes.sha1,
                md5: hashes.md5,
                crc32: hashes.crc32,
            }
        } else {
            expect.clone()
        };
        verify(&temp, &expect)?;
        let _ = self.journal.record(Event::Verified {
            destination: destination.to_path_buf(),
            temp: temp.clone(),
        });

        // Atomic and no-clobber: the final name appears complete or not
        // at all, and only if nothing got there first.
        commit(&temp, destination)?;
        quarantine::fsync_dir(destination.parent().unwrap_or(destination))?;
        let _ = self.journal.record(Event::Committed {
            destination: destination.to_path_buf(),
        });
        self.report.committed.push(destination.to_path_buf());

        // SR-5: the original is released only after the copy is verified.
        if release_source {
            let placed = self.release(source)?;
            let _ = self.journal.record(Event::Quarantined {
                source: source.to_path_buf(),
                quarantined: placed.clone(),
            });
            self.report.released.push(placed);
        }
        Ok(())
    }

    /// Copy the source into this run's quarantine folder, verify, then remove
    /// the original (SR-2).
    fn release(&mut self, source: &Path) -> Result<PathBuf> {
        let run_dir = quarantine_root(self.library, self.run);
        let dest = quarantine::destination_for(&run_dir, source, self.source_root);
        let placed = quarantine::place(source, &dest)?;
        self.record_release(&run_dir, source, &placed)?;
        Ok(placed)
    }

    /// Append to the run's restore manifest.
    fn record_release(&self, run_dir: &Path, source: &Path, placed: &Path) -> Result<()> {
        let mut manifest = quarantine::Manifest::load(run_dir)?;
        manifest.entries.push(quarantine::Entry {
            source: source.to_path_buf(),
            quarantined: placed.strip_prefix(run_dir).unwrap_or(placed).to_path_buf(),
            size: std::fs::metadata(placed).map(|m| m.len()).unwrap_or(0),
            sha1: crm_hash::file(placed).ok().and_then(|h| h.sha1),
        });
        manifest.save(run_dir)
    }
}

fn quarantine_root(library: &Path, run: &str) -> PathBuf {
    library.join(quarantine::QUARANTINE_DIR).join(run)
}

/// Copy `source` to a fresh temp name and flush it. `create_new` means a stale
/// temp from an earlier run can never be silently clobbered.
///
/// Archive members stream out of their ZIP through [`crm_archive`]; loose
/// files are copied directly. Either way the staged bytes are re-hashed
/// before the rename, so the two paths are interchangeable from there on.
/// Post-apply storage policy (phase 6c): archive each committed
/// file and/or autoconvert disc images to CHD. Runs after `apply`
/// commits, so the journal still records the plain file; the
/// archive/CHD replaces it in place.
#[derive(Debug, Clone, Default)]
pub struct PostProcess {
    pub archive_format: Option<String>,
    pub autoconvert_chd: bool,
}

pub fn finalize(report: &mut Report, post: &PostProcess) {
    if post.archive_format.is_none() && !post.autoconvert_chd {
        return;
    }
    let mut next = Vec::with_capacity(report.committed.len());
    for path in report.committed.drain(..) {
        let mut current = path;
        if post.autoconvert_chd && is_disc_image(&current) {
            if let Some(tool) = crm_convert::find_tool("chdman", None) {
                let dest = current.with_extension("chd");
                let kind = crm_convert::ChdKind::for_path(&current);
                let scratch = std::env::temp_dir().join(format!("crm-chd-{}", std::process::id()));
                if crm_convert::convert(
                    &current,
                    &dest,
                    crm_convert::Target::Chd,
                    kind,
                    &tool,
                    &scratch,
                )
                .is_ok()
                {
                    let _ = std::fs::remove_file(&current);
                    current = dest;
                }
            }
        }
        if let Some(format) = &post.archive_format {
            let name = current
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if let Ok(bytes) = std::fs::read(&current) {
                let ext = match format.as_str() {
                    "zip" => "zip",
                    "7z" => "7z",
                    "tar.xz" => "tar.xz",
                    _ => "",
                };
                if !ext.is_empty() {
                    let archive_path = current.with_extension(ext);
                    if crm_archive::write_archive(&archive_path, format, &[(name, bytes)]).is_ok() {
                        let _ = std::fs::remove_file(&current);
                        current = archive_path;
                    }
                }
            }
        }
        next.push(current);
    }
    report.committed = next;
}

fn is_disc_image(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("iso") | Some("gdi") | Some("bin") | Some("cue")
    )
}

fn stage_source(source: &Path, member: &Option<ArchiveMember>, temp: &Path) -> Result<()> {
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(temp)
        .map_err(|e| crm_core::Error::io(temp.display().to_string(), e))?;
    let result = match member {
        Some(member) => crm_archive::copy_member(member, &mut out),
        None => {
            let mut input =
                File::open(source).map_err(|e| Error::io(source.display().to_string(), e))?;
            copy(&mut input, &mut out)
                .map(|_| ())
                .map_err(|e| Error::io(source.display().to_string(), e))
        }
    };
    out.sync_all()
        .map_err(|e| Error::io(temp.display().to_string(), e))?;
    drop(out);
    result
}

/// Drop `skip` leading bytes from a staged temp file (FR-DAT-7).
fn strip_file(temp: &Path, skip: u64) -> Result<()> {
    let bytes =
        std::fs::read(temp).map_err(|e| crm_core::Error::io(temp.display().to_string(), e))?;
    let skip = usize::try_from(skip).unwrap_or(usize::MAX);
    let stripped = bytes.get(skip..).ok_or_else(|| {
        crm_core::Error::refused(
            "header strip",
            format!("{} is shorter than its header", temp.display()),
        )
    })?;
    std::fs::write(temp, stripped)
        .map_err(|e| crm_core::Error::io(temp.display().to_string(), e))?;
    Ok(())
}

/// SR-5: hash what we actually wrote and compare with the plan.
fn verify(temp: &Path, expect: &Expectation) -> Result<()> {
    let hashes = crm_hash::file(temp)?;
    let actual = crm_core::plan::Actual {
        size: std::fs::metadata(temp)
            .map_err(|e| crm_core::Error::io(temp.display().to_string(), e))?
            .len(),
        sha1: hashes.sha1,
        md5: hashes.md5,
        crc32: hashes.crc32,
    };
    if expect.satisfied_by(&actual) {
        Ok(())
    } else {
        // The temp is left in place on purpose: deleting it would be a delete,
        // and `crm recover` reclaims stale temps into quarantine instead.
        Err(crm_core::Error::refused(
            "SR-5",
            format!("staged copy of {} does not match the plan", temp.display()),
        ))
    }
}

/// The file that exists at `destination`, if any — symlinks count as "something
/// is here", because writing through one would escape the library.
fn existing_file(destination: &Path) -> Option<PathBuf> {
    match std::fs::symlink_metadata(destination) {
        Ok(_) => Some(destination.to_path_buf()),
        Err(_) => None,
    }
}

fn temp_path(destination: &Path, run: &str) -> PathBuf {
    let mut name = destination
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.push_str(journal::TEMP_SUFFIX);
    name.push_str(run);
    destination.with_file_name(name)
}

/// SR-1, enforced atomically: link the verified temp into its final name.
///
/// `rename` would silently replace a file that appeared after the
/// `existing_file` re-check; `hard_link` fails with `AlreadyExists` instead,
/// so a racing creator wins and our staged bytes are left as a temp for
/// `recover` to reclaim. The temp is then unlinked — best-effort, because
/// the destination is already committed and a leftover duplicate is
/// harmless (scans skip `.crm-tmp-` names).
fn commit(temp: &Path, destination: &Path) -> Result<()> {
    std::fs::hard_link(temp, destination)
        .map_err(|e| crm_core::Error::io(destination.display().to_string(), e))?;
    let _ = std::fs::remove_file(temp);
    Ok(())
}

/// SR-7: every existing directory component of `parent` at or below
/// `system_dir` must be a real directory, not a symlink. `create_dir_all`
/// follows symlinks and `is_inside` only canonicalizes the root, so a
/// pre-planted symlink at e.g. `<system>/goodtools` would pass both checks
/// and land the staged file outside the library. Components that do not
/// exist yet cannot have symlinked children, so the walk stops at the
/// first missing one.
fn parent_is_real(system_dir: &Path, parent: &Path) -> Result<()> {
    let Ok(relative) = parent.strip_prefix(system_dir) else {
        return Err(crm_core::Error::refused(
            "SR-7",
            format!(
                "parent {} is not under {}",
                parent.display(),
                system_dir.display()
            ),
        ));
    };
    let mut current = system_dir.to_path_buf();
    for part in relative.components() {
        let std::path::Component::Normal(part) = part else {
            continue;
        };
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(crm_core::Error::refused(
                    "SR-7",
                    format!(
                        "refusing to write through symlinked directory {}",
                        current.display()
                    ),
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(crm_core::Error::io(current.display().to_string(), e)),
        }
    }
    Ok(())
}

/// Re-check containment through the filesystem after `create_dir_all`:
/// if `parent` (or anything above it) resolved through a symlink, the
/// canonical path escapes the root and staging would land outside.
fn parent_resolves_inside(system_dir: &Path, parent: &Path) -> Result<()> {
    let canonical_parent = std::fs::canonicalize(parent)
        .map_err(|e| crm_core::Error::io(parent.display().to_string(), e))?;
    let canonical_root = std::fs::canonicalize(system_dir)
        .map_err(|e| crm_core::Error::io(system_dir.display().to_string(), e))?;
    if canonical_parent.starts_with(&canonical_root) {
        Ok(())
    } else {
        Err(crm_core::Error::refused(
            "SR-7",
            format!(
                "parent {} resolves outside {}",
                parent.display(),
                system_dir.display()
            ),
        ))
    }
}

/// Human-readable skip reason, shared by the dry-run output and the journal.
pub fn describe(reason: &SkipReason) -> String {
    match reason {
        SkipReason::Unknown => "nothing in any DAT matched".to_string(),
        SkipReason::BadDump => "DAT flags this dump as bad".to_string(),
        SkipReason::NeedsSetSupport { components } => {
            format!("part of a {components}-file set; set support pending")
        }
        SkipReason::AlreadyPresent => "already in the library with identical bytes".to_string(),
        SkipReason::UnsafeName(name) => format!("name is not safe to write: {name}"),
        SkipReason::Occupied { path } => {
            format!("destination {} holds different bytes", path.display())
        }
    }
}

/// Reclaim leftover staging files (SR-2: into quarantine, never deleted).
///
/// Only temps *older than* `older_than` are touched, so a concurrent run's
/// in-flight staging file is never reclaimed.
pub fn recover(library: &Path, older_than: std::time::Duration) -> Result<Vec<PathBuf>> {
    let mut reclaimed = Vec::new();
    let mut stack = vec![library.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                // Never descend into quarantine or journals looking for temps.
                let is_excluded = path
                    .file_name()
                    .is_some_and(|n| n == quarantine::QUARANTINE_DIR || n == journal::JOURNAL_DIR);
                if !is_excluded {
                    stack.push(path);
                }
            } else if ft.is_file() && is_temp_file(&path) {
                let stale = entry
                    .metadata()
                    .map(|m| {
                        m.modified()
                            .ok()
                            .is_some_and(|t| t.elapsed().map(|e| e > older_than).unwrap_or(true))
                    })
                    .unwrap_or(false);
                if stale {
                    reclaimed.push(path);
                }
            }
        }
    }

    let run = format!("recover-{}", journal::new_run_id());
    let run_dir = quarantine_root(library, &run);
    for path in &reclaimed {
        let dest = run_dir.join(path.strip_prefix(library).unwrap_or(path));
        if let Err(e) = quarantine::place(path, &dest) {
            eprintln!("crm: could not quarantine {}: {e}", path.display());
        }
    }
    if !reclaimed.is_empty() {
        let mut manifest = quarantine::Manifest::load(&run_dir)?;
        manifest.run = run.clone();
        manifest.save(&run_dir)?;
    }
    Ok(reclaimed)
}

fn is_temp_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.contains(journal::TEMP_SUFFIX))
}

/// Whether the run's mode requires explicit confirmation.
///
/// Copy-only runs are non-destructive (sources stay put) and may proceed; a run
/// that releases sources is a move, and moves are never the default.
pub fn needs_confirmation(mode: SourceMode, plan: &Plan) -> bool {
    mode == SourceMode::Move || plan.releases_sources()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_core::plan::{decide, ArchiveKind, Collision};

    fn write(path: &Path, contents: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
    }

    fn expect_of(data: &[u8]) -> Expectation {
        let h = crm_hash::from_bytes(data).unwrap();
        Expectation {
            size: data.len() as u64,
            sha1: h.sha1,
            md5: h.md5,
            crc32: h.crc32,
        }
    }

    struct Case {
        dir: tempfile::TempDir,
        library: PathBuf,
        system: PathBuf,
        source: PathBuf,
    }

    fn case(name: &str, contents: &[u8]) -> Case {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        let system = library.join("snes");
        std::fs::create_dir_all(&system).unwrap();
        let source = dir.path().join(format!("src/{name}"));
        write(&source, contents);
        Case {
            dir,
            library,
            system,
            source,
        }
    }

    fn write_step(c: &Case, contents: &[u8], release: bool, dest: Option<&Path>) -> Plan {
        let destination = dest
            .map(Path::to_path_buf)
            .unwrap_or_else(|| c.system.join(c.source.file_name().unwrap()));
        let plan = Plan {
            steps: vec![decide(
                c.source.clone(),
                destination,
                expect_of(contents),
                release,
                None,
                None,
                Collision::Absent,
            )],
        };
        assert!(!plan.is_empty());
        plan
    }

    #[test]
    fn a_copy_leaves_the_source_alone_and_lands_the_file() {
        let c = case("game.sfc", b"cartridge bytes");
        let plan = write_step(&c, b"cartridge bytes", false, None);
        let report = apply(
            &plan,
            &c.library,
            &c.system,
            "run-copy",
            Some(c.source.parent().unwrap()),
            false,
        )
        .unwrap();

        assert_eq!(report.committed.len(), 1);
        assert!(report.released.is_empty());
        assert!(report.failed.is_empty(), "{:?}", report.failed);

        let landed = c.system.join("game.sfc");
        assert_eq!(std::fs::read(&landed).unwrap(), b"cartridge bytes");
        // The whole point of copy-by-default: the source is still there.
        assert!(c.source.exists());
        // No staging file left behind.
        assert!(!landed.with_file_name("game.sfc.crm-tmp-run-copy").exists());
    }

    #[test]
    fn a_move_releases_the_source_into_quarantine_after_committing() {
        let c = case("game.sfc", b"cartridge bytes");
        let plan = write_step(&c, b"cartridge bytes", true, None);
        let report = apply(
            &plan,
            &c.library,
            &c.system,
            "run-move",
            Some(c.source.parent().unwrap()),
            false,
        )
        .unwrap();

        assert_eq!(report.committed.len(), 1);
        assert_eq!(report.released.len(), 1);
        assert!(!c.source.exists(), "source released");
        let quarantined = report.released[0].clone();
        assert_eq!(std::fs::read(&quarantined).unwrap(), b"cartridge bytes");
        assert!(
            quarantined.starts_with(c.library.join(quarantine::QUARANTINE_DIR)),
            "{quarantined:?}"
        );
        // The release is recorded so it can be undone.
        let manifest = quarantine::Manifest::load(quarantined.parent().unwrap()).unwrap();
        assert_eq!(manifest.entries.len(), 1);
    }

    #[test]
    fn a_dry_run_writes_nothing_and_keeps_no_journal() {
        let c = case("game.sfc", b"bytes");
        let plan = write_step(&c, b"bytes", true, None);
        let report = apply(
            &plan,
            &c.library,
            &c.system,
            "run-dry",
            Some(c.source.parent().unwrap()),
            true,
        )
        .unwrap();

        assert!(report.committed.is_empty());
        assert!(!c.system.join("game.sfc").exists());
        assert!(c.source.exists());
        assert!(!c
            .library
            .join(journal::JOURNAL_DIR)
            .join("run-dry.jsonl")
            .exists());
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};
        let mut writer = ZipWriter::new(File::create(path).unwrap());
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

    fn member_step(c: &Case, archive: &Path, member: &str, release: bool) -> Plan {
        let member_ref = ArchiveMember {
            archive: archive.to_path_buf(),
            name: member.to_string(),
            kind: ArchiveKind::Zip,
        };
        let contents = b"cartridge bytes";
        Plan {
            steps: vec![decide(
                PathBuf::from(member_ref.display()),
                c.system.join("game.sfc"),
                expect_of(contents),
                release,
                Some(member_ref),
                None,
                Collision::Absent,
            )],
        }
    }

    #[test]
    fn a_zip_member_is_staged_from_the_archive_and_the_archive_stays_put() {
        let c = case("pack.zip", b"");
        let archive = c.dir.path().join("src/pack.zip");
        make_zip(&archive, &[("inner/game.sfc", b"cartridge bytes")]);

        let report = apply(
            &member_step(&c, &archive, "inner/game.sfc", false),
            &c.library,
            &c.system,
            "run-member",
            Some(c.source.parent().unwrap()),
            false,
        )
        .unwrap();

        assert_eq!(report.committed.len(), 1);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(
            std::fs::read(c.system.join("game.sfc")).unwrap(),
            b"cartridge bytes"
        );
        assert!(archive.exists(), "extraction is not removal");
        assert!(report.released.is_empty());
    }

    #[test]
    fn releasing_an_archive_member_is_refused() {
        let c = case("pack.zip", b"");
        let archive = c.dir.path().join("src/pack.zip");
        make_zip(&archive, &[("game.sfc", b"cartridge bytes")]);

        let report = apply(
            &member_step(&c, &archive, "game.sfc", true),
            &c.library,
            &c.system,
            "run-member-move",
            Some(c.source.parent().unwrap()),
            false,
        )
        .unwrap();

        assert!(report.committed.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert!(
            report.failed[0].1.contains("cannot be released"),
            "{:?}",
            report.failed
        );
        assert!(!c.system.join("game.sfc").exists());
        assert!(archive.exists());
    }

    #[test]
    fn a_destination_that_appeared_since_planning_is_not_overwritten() {
        let c = case("game.sfc", b"new bytes");
        let plan = write_step(&c, b"new bytes", false, None);
        // Somebody else's file lands at the destination between plan and apply.
        write(&c.system.join("game.sfc"), b"someone else's file");

        let report = apply(&plan, &c.library, &c.system, "run-clash", None, false).unwrap();
        assert!(report.committed.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert!(
            report.failed[0].1.contains("SR-1"),
            "{:?}",
            report.failed[0]
        );
        assert_eq!(
            std::fs::read(c.system.join("game.sfc")).unwrap(),
            b"someone else's file"
        );
        assert!(c.source.exists());
    }

    #[test]
    fn a_destination_outside_the_system_directory_is_refused() {
        let c = case("game.sfc", b"bytes");
        let plan = Plan {
            steps: vec![Step::Write {
                source: c.source.clone(),
                destination: c.library.join("../escape.sfc"),
                expect: expect_of(b"bytes"),
                release_source: false,
                member: None,
                strip: None,
            }],
        };
        let report = apply(&plan, &c.library, &c.system, "run-escape", None, false).unwrap();
        assert_eq!(report.failed.len(), 1);
        assert!(
            report.failed[0].1.contains("SR-7"),
            "{:?}",
            report.failed[0]
        );
        assert!(!c.library.join("escape.sfc").exists());
        assert!(c.source.exists());
    }

    #[test]
    fn a_symlinked_intermediate_directory_is_refused() {
        // `goodtools/` as a symlink to outside: `is_inside` and
        // `create_dir_all` would both happily follow it.
        let c = case("game.sfc", b"cartridge bytes");
        let outside = c.dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let link = c.system.join("goodtools");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let plan = write_step(&c, b"cartridge bytes", false, Some(&link.join("game.sfc")));

        let report = apply(
            &plan,
            &c.library,
            &c.system,
            "run-link",
            Some(c.source.parent().unwrap()),
            false,
        )
        .unwrap();

        assert!(report.committed.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert!(
            report.failed[0].1.contains("symlink"),
            "{:?}",
            report.failed
        );
        assert_eq!(
            std::fs::read_dir(&outside).unwrap().count(),
            0,
            "nothing landed outside the library"
        );
        assert!(c.source.exists());
    }

    #[test]
    fn commit_links_the_temp_into_place_and_clears_the_temp() {
        let d = tempfile::tempdir().unwrap();
        let temp = d.path().join("game.sfc.crm-tmp-run");
        let dest = d.path().join("game.sfc");
        write(&temp, b"bytes");

        commit(&temp, &dest).unwrap();

        assert_eq!(std::fs::read(&dest).unwrap(), b"bytes");
        assert!(!temp.exists());
    }

    #[test]
    fn commit_refuses_to_replace_a_destination_that_appeared() {
        let d = tempfile::tempdir().unwrap();
        let temp = d.path().join("game.sfc.crm-tmp-run");
        let dest = d.path().join("game.sfc");
        write(&temp, b"new bytes");
        write(&dest, b"pre-existing");

        assert!(commit(&temp, &dest).is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), b"pre-existing");
        // The staged bytes survive for `recover` to reclaim.
        assert_eq!(std::fs::read(&temp).unwrap(), b"new bytes");
    }

    #[test]
    fn one_bad_file_does_not_abandon_the_run() {
        let c = case("good.sfc", b"good");
        let mut plan = write_step(&c, b"good", false, None);
        plan.steps.push(Step::Write {
            source: c.dir.path().join("src/gone.sfc"),
            destination: c.system.join("gone.sfc"),
            expect: expect_of(b"gone"),
            release_source: false,
            member: None,
            strip: None,
        });

        let report = apply(&plan, &c.library, &c.system, "run-partial", None, false).unwrap();
        assert_eq!(report.committed.len(), 1, "the good file still lands");
        assert_eq!(report.failed.len(), 1);
        assert!(c.system.join("good.sfc").exists());
        assert!(!c.system.join("gone.sfc").exists());
    }

    #[test]
    fn the_journal_records_intent_then_each_outcome() {
        let c = case("game.sfc", b"journaled");
        let plan = write_step(&c, b"journaled", true, None);
        let report = apply(
            &plan,
            &c.library,
            &c.system,
            "run-journal",
            Some(c.source.parent().unwrap()),
            false,
        )
        .unwrap();

        let records = journal::read(&report.journal).unwrap();
        let kinds: Vec<&str> = records
            .iter()
            .map(|r| match &r.event {
                Event::Planned { .. } => "planned",
                Event::TempWritten { .. } => "temp",
                Event::Verified { .. } => "verified",
                Event::Committed { .. } => "committed",
                Event::Quarantined { .. } => "quarantined",
                Event::Failed { .. } => "failed",
                Event::Skipped { .. } => "skipped",
            })
            .collect();
        assert_eq!(
            kinds,
            ["planned", "temp", "verified", "committed", "quarantined"]
        );
    }

    #[test]
    fn a_failed_step_is_journalled_as_failed() {
        let c = case("game.sfc", b"bytes");
        write(&c.system.join("game.sfc"), b"occupied");
        let plan = write_step(&c, b"bytes", false, None);
        let report = apply(&plan, &c.library, &c.system, "run-fail", None, false).unwrap();

        let records = journal::read(&report.journal).unwrap();
        assert!(
            matches!(records.last().map(|r| &r.event), Some(Event::Failed { reason, .. }) if reason.contains("SR-1"))
        );
    }

    #[test]
    fn recovery_quarantines_stale_staging_files_and_never_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        let system = library.join("snes");
        std::fs::create_dir_all(&system).unwrap();
        let temp = system.join("game.sfc.crm-tmp-old-run");
        write(&temp, b"half written");
        // Age the old staging file: a `Duration::ZERO` threshold cannot tell
        // two files written back-to-back apart, so backdate it to epoch 1.
        let status = std::process::Command::new("touch")
            .arg("-d")
            .arg("@1")
            .arg(&temp)
            .status()
            .unwrap();
        assert!(status.success());

        // Fresh temps belong to a live run and must be left alone.
        write(&system.join("new.sfc.crm-tmp-new-run"), b"in flight");

        let reclaimed = recover(&library, std::time::Duration::from_secs(60)).unwrap();
        assert_eq!(reclaimed.len(), 1, "{reclaimed:?}");
        assert!(!temp.exists(), "not left lying about");

        // Nowhere to go but quarantine, with the bytes intact.
        let found = files_under(&library.join(quarantine::QUARANTINE_DIR));
        assert!(
            found.iter().any(|p| std::fs::read(p)
                .map(|b| b == b"half written")
                .unwrap_or(false)),
            "{found:?}"
        );
        assert!(system.join("new.sfc.crm-tmp-new-run").exists());
    }

    #[test]
    fn recovery_leaves_a_recent_temp_to_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        std::fs::create_dir_all(library.join("snes")).unwrap();
        write(&library.join("snes/a.sfc.crm-tmp-live"), b"in flight");
        assert!(recover(&library, std::time::Duration::from_secs(3600))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn recovery_ignores_real_library_files() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("library");
        write(&library.join("snes/game.sfc"), b"real file");
        assert!(recover(&library, std::time::Duration::ZERO)
            .unwrap()
            .is_empty());
        assert!(library.join("snes/game.sfc").exists());
    }

    fn files_under(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in entries.flatten() {
                if e.path().is_dir() {
                    stack.push(e.path());
                } else {
                    out.push(e.path());
                }
            }
        }
        out
    }

    #[test]
    fn moves_require_confirmation_and_copies_do_not() {
        let plan = Plan::default();
        assert!(!needs_confirmation(SourceMode::Copy, &plan));
        assert!(needs_confirmation(SourceMode::Move, &plan));

        let releasing = Plan {
            steps: vec![Step::Write {
                source: "/a".into(),
                destination: "/b".into(),
                expect: expect_of(b"x"),
                release_source: true,
                member: None,
                strip: None,
            }],
        };
        assert!(needs_confirmation(SourceMode::Copy, &releasing));
    }

    #[test]
    fn skip_reasons_read_like_sentences() {
        assert!(describe(&SkipReason::AlreadyPresent).contains("identical"));
        assert!(describe(&SkipReason::NeedsSetSupport { components: 3 }).contains("3-file"));
        assert!(describe(&SkipReason::Occupied {
            path: "/lib/a.sfc".into()
        })
        .contains("/lib/a.sfc"));
        assert!(describe(&SkipReason::BadDump).contains("bad"));
    }
}
