//! Preparing an import: surveyed candidates → a [`Plan`].
//!
//! All the *rules* live in [`crm_core::plan`] and are unit-tested there; this
//! module's job is to supply the facts the rules need — chiefly "does anything
//! already sit at that destination, and if so, is it the same bytes?" — which
//! means touching the disk.
//!
//! Nothing here writes.

use std::path::{Path, PathBuf};

use crm_core::config::SourceMode;
use crm_core::matching::Tier;
use crm_core::plan::{self, Candidate, Collision, Layout, Plan, SkipReason, Step};
use crm_core::Result;

/// Build the plan for filing `candidates` into `layout`.
///
/// Order follows the plan through: writes first, skips after, each in survey
/// order, so a rendered plan reads like the directory it came from.
pub fn build(
    layout: &Layout,
    system_dir: &Path,
    mode: SourceMode,
    candidates: &[Candidate],
) -> Result<Plan> {
    let mut steps = Vec::with_capacity(candidates.len());

    for candidate in candidates {
        if let Some(reason) = candidate.refuse_reason() {
            steps.push(Step::Skip {
                source: candidate.source.clone(),
                reason,
            });
            continue;
        }

        let component = candidate.component.as_deref().unwrap_or_default();
        let name = match plan::safe_file_name(component) {
            Ok(name) => name,
            Err(e) => {
                steps.push(Step::Skip {
                    source: candidate.source.clone(),
                    reason: SkipReason::UnsafeName(e.to_string()),
                });
                continue;
            }
        };

        let tier = candidate.classification.tier.unwrap_or(Tier::Primary);
        let destination = plan::destination(layout, tier, &name);
        // SR-7: never rely on the DAT's name being well-behaved; check the path
        // we are about to write, not the name we derived.
        if !plan::is_inside(system_dir, &destination) {
            steps.push(Step::Skip {
                source: candidate.source.clone(),
                reason: SkipReason::UnsafeName(format!(
                    "{} escapes {}",
                    destination.display(),
                    system_dir.display()
                )),
            });
            continue;
        }

        // Archive members are extracted, not moved: the archive stays put
        // whatever the run mode, so a member write never releases its source.
        let release_source = mode == SourceMode::Move && candidate.member.is_none();
        let collision = observe(&destination, &candidate.expect());
        steps.push(plan::decide(
            candidate.source.clone(),
            destination,
            candidate.expect(),
            release_source,
            candidate.member.clone(),
            candidate.strip,
            collision,
        ));
    }

    Ok(Plan { steps })
}

/// What, if anything, already exists at `destination`.
///
/// A symlink or directory counts as `Different`: we never write through it and
/// never rename over it, whatever its contents.
fn observe(destination: &Path, expect: &plan::Expectation) -> Collision {
    let Ok(meta) = std::fs::symlink_metadata(destination) else {
        return Collision::Absent;
    };
    if !meta.is_file() {
        return Collision::Different;
    }
    match crm_hash::file(destination) {
        Ok(hashes) => {
            let actual = plan::Actual {
                size: meta.len(),
                sha1: hashes.sha1,
                md5: hashes.md5,
                crc32: hashes.crc32,
            };
            if expect.satisfied_by(&actual) {
                Collision::Identical
            } else {
                Collision::Different
            }
        }
        // Unreadable destination: treat as occupied rather than guess.
        Err(_) => Collision::Different,
    }
}

/// Files that would be written, for a plan summary line.
pub fn total_bytes(plan: &Plan) -> u64 {
    plan.writes().map(|(_, _, expect, _, _)| expect.size).sum()
}

/// Sanity check a library/system directory before writing: exists-or-creatable,
/// and not a symlink pointing somewhere else (SR-7).
pub fn check_system_dir(system_dir: &Path) -> Result<()> {
    match std::fs::symlink_metadata(system_dir) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(crm_core::Error::refused(
            "SR-7",
            format!("{} exists and is not a directory", system_dir.display()),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir_all(system_dir)
            .map_err(|e| crm_core::Error::io(system_dir.display().to_string(), e)),
        Err(e) => Err(crm_core::Error::io(system_dir.display().to_string(), e)),
    }
}

/// Absolute-ize a layout so journals and reports carry unambiguous paths.
pub fn absolute(layout: &Layout) -> Layout {
    let library = std::fs::canonicalize(&layout.library).unwrap_or_else(|_| layout.library.clone());
    Layout::new(library, layout.system.clone())
}

/// Convenience for callers that only have paths: `library/<system>`.
pub fn system_dir_of(layout: &Layout) -> PathBuf {
    layout.system_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_core::dat::{DatGroup, HashKey};
    use crm_core::matching::Classification;
    use crm_core::verdict::Verdict;

    fn candidate(
        source: &Path,
        contents: &[u8],
        tier: Option<Tier>,
        component: Option<&str>,
    ) -> Candidate {
        let hashes = crm_hash::from_bytes(contents).unwrap();
        let classification = match tier {
            Some(t) => Classification {
                verdict: Verdict::Have {
                    release: crm_core::dat::ReleaseId(0),
                    via: DatGroup::NoIntro,
                },
                tier: Some(t),
                key: Some(HashKey::Sha1),
            },
            None => Classification::unknown(),
        };
        Candidate {
            source: source.to_path_buf(),
            member: None,
            hashes: crm_core::matching::FileHashes::new(
                contents.len() as u64,
                hashes.crc32,
                hashes.md5,
                hashes.sha1,
            ),
            classification,
            release: Some("Game (USA)".into()),
            strip: None,
            component: component.map(str::to_string),
            components: usize::from(component.is_some()),
        }
    }

    fn layout(dir: &Path) -> (Layout, PathBuf) {
        let l = Layout::new(dir.join("library"), "snes");
        let sys = l.system_dir();
        std::fs::create_dir_all(&sys).unwrap();
        (l, sys)
    }

    #[test]
    fn unmatched_and_bad_dumps_are_skipped_with_reasons() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());

        let unknown = candidate(&dir.path().join("a.sfc"), b"a", None, Some("a.sfc"));
        let mut bad = candidate(
            &dir.path().join("b.sfc"),
            b"b",
            Some(Tier::Primary),
            Some("b.sfc"),
        );
        bad.classification.verdict = Verdict::BadDump {
            release: crm_core::dat::ReleaseId(0),
        };
        let mut set = candidate(
            &dir.path().join("c.cue"),
            b"c",
            Some(Tier::Primary),
            Some("c.cue"),
        );
        set.components = 3;

        let plan = build(&l, &sys, SourceMode::Copy, &[unknown, bad, set]).unwrap();
        assert_eq!(plan.count_writes(), 0);
        assert_eq!(plan.count_skips(), 3);
        assert!(matches!(
            plan.steps[0],
            Step::Skip {
                reason: SkipReason::Unknown,
                ..
            }
        ));
        assert!(matches!(
            plan.steps[1],
            Step::Skip {
                reason: SkipReason::BadDump,
                ..
            }
        ));
        assert!(matches!(
            plan.steps[2],
            Step::Skip {
                reason: SkipReason::NeedsSetSupport { components: 3 },
                ..
            }
        ));
    }

    #[test]
    fn legacy_tier_candidates_are_filed_under_goodtools() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());
        let source = dir.path().join("Hack (Unl).sfc");
        std::fs::write(&source, b"hack").unwrap();

        let plan = build(
            &l,
            &sys,
            SourceMode::Copy,
            &[candidate(
                &source,
                b"hack",
                Some(Tier::Legacy),
                Some("Hack (Unl).sfc"),
            )],
        )
        .unwrap();
        let (_, dest, _, release, _) = plan.writes().next().expect("one write");
        assert_eq!(*dest, sys.join("goodtools/Hack (Unl).sfc"));
        assert!(!release, "copy mode never releases sources");
    }

    #[test]
    fn move_mode_marks_every_write_for_release() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());
        let source = dir.path().join("a.sfc");
        std::fs::write(&source, b"a").unwrap();

        let plan = build(
            &l,
            &sys,
            SourceMode::Move,
            &[candidate(&source, b"a", Some(Tier::Primary), Some("a.sfc"))],
        )
        .unwrap();
        assert!(plan.releases_sources());
    }

    #[test]
    fn move_mode_extracts_archive_members_without_releasing() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());
        let archive = dir.path().join("pack.zip");
        let mut member_candidate = candidate(
            &PathBuf::from(format!("{}!game.sfc", archive.display())),
            b"abc",
            Some(Tier::Primary),
            Some("game.sfc"),
        );
        member_candidate.member = Some(crm_core::plan::ArchiveMember {
            archive: archive.clone(),
            name: "game.sfc".into(),
            kind: crm_core::plan::ArchiveKind::Zip,
        });

        let plan = build(&l, &sys, SourceMode::Move, &[member_candidate]).unwrap();
        let (_, dest, _, release, member) = plan.writes().next().expect("one write");
        assert_eq!(*dest, sys.join("game.sfc"));
        assert!(!release, "extracting a member must not release the archive");
        assert_eq!(member.as_ref().unwrap().archive, archive);
        assert!(!plan.releases_sources());
    }

    #[test]
    fn a_name_that_could_escape_is_skipped_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());
        let source = dir.path().join("a.sfc");
        let plan = build(
            &l,
            &sys,
            SourceMode::Copy,
            &[candidate(
                &source,
                b"a",
                Some(Tier::Primary),
                Some("../../escape.sfc"),
            )],
        )
        .unwrap();
        assert_eq!(plan.count_writes(), 0);
        assert!(matches!(
            plan.steps[0],
            Step::Skip {
                reason: SkipReason::UnsafeName(_),
                ..
            }
        ));
    }

    #[test]
    fn identical_bytes_already_filed_are_a_skip() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());
        let source = dir.path().join("a.sfc");
        std::fs::write(&source, b"same").unwrap();
        std::fs::write(sys.join("a.sfc"), b"same").unwrap();

        let plan = build(
            &l,
            &sys,
            SourceMode::Copy,
            &[candidate(
                &source,
                b"same",
                Some(Tier::Primary),
                Some("a.sfc"),
            )],
        )
        .unwrap();
        assert!(matches!(
            plan.steps[0],
            Step::Skip {
                reason: SkipReason::AlreadyPresent,
                ..
            }
        ));
    }

    #[test]
    fn different_bytes_at_the_name_are_a_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());
        let source = dir.path().join("a.sfc");
        std::fs::write(&source, b"new").unwrap();
        std::fs::write(sys.join("a.sfc"), b"old").unwrap();

        let plan = build(
            &l,
            &sys,
            SourceMode::Copy,
            &[candidate(
                &source,
                b"new",
                Some(Tier::Primary),
                Some("a.sfc"),
            )],
        )
        .unwrap();
        assert!(matches!(
            plan.steps[0],
            Step::Skip {
                reason: SkipReason::Occupied { .. },
                ..
            }
        ));
    }

    #[test]
    fn a_symlink_at_the_destination_is_never_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());
        let source = dir.path().join("a.sfc");
        std::fs::write(&source, b"a").unwrap();
        std::os::unix::fs::symlink("/tmp/somewhere-else.sfc", sys.join("a.sfc")).unwrap();

        let plan = build(
            &l,
            &sys,
            SourceMode::Copy,
            &[candidate(&source, b"a", Some(Tier::Primary), Some("a.sfc"))],
        )
        .unwrap();
        assert!(matches!(
            plan.steps[0],
            Step::Skip {
                reason: SkipReason::Occupied { .. },
                ..
            }
        ));
    }

    #[test]
    fn total_bytes_counts_only_writes() {
        let dir = tempfile::tempdir().unwrap();
        let (l, sys) = layout(dir.path());
        let source = dir.path().join("a.sfc");
        let plan = build(
            &l,
            &sys,
            SourceMode::Copy,
            &[
                candidate(&source, b"12345", Some(Tier::Primary), Some("a.sfc")),
                candidate(&dir.path().join("u"), b"x", None, None),
            ],
        )
        .unwrap();
        assert_eq!(total_bytes(&plan), 5);
    }

    #[test]
    fn a_symlinked_system_directory_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("elsewhere");
        std::fs::create_dir_all(&real).unwrap();
        let link = dir.path().join("library/snes");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let err = check_system_dir(&link).unwrap_err();
        assert!(err.to_string().contains("SR-7"), "{err}");
    }

    #[test]
    fn a_missing_system_directory_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("library/new-system");
        check_system_dir(&target).unwrap();
        assert!(target.is_dir());
    }
}
