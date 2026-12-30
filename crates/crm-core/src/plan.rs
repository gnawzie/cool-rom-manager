//! Planning: the decisions that turn verdicts into file operations — and the
//! safety rules those decisions must obey (docs/01 §Safety, SR-1…SR-8).
//!
//! Pure logic: no filesystem access, no I/O. The executor in `crm-fs` supplies
//! the facts this module needs (does the destination already exist? with which
//! hash?) and this module decides what happens. That split is deliberate — the
//! rules that decide whether data gets overwritten are exactly the ones that
//! must be unit-testable without a disk.
//!
//! The rules encoded here:
//!
//! * **SR-1 never overwrite** — a destination holding *different* bytes is a
//!   refusal, not an overwrite and not a silent rename.
//! * **SR-8 idempotence** — a destination holding *identical* bytes is a no-op,
//!   so re-running an import changes nothing.
//! * **SR-7 confine writes** — destination names are sanitized and every path
//!   is checked to stay inside the library root.
//! * **FR-LEGACY-2** — GoodTools-only accepts are filed under
//!   `library/<system>/goodtools/…`, never mixed into primary names.

use std::path::{Component, Path, PathBuf};

use crate::dat::Release;
use crate::error::{Error, Result};
use crate::matching::{Classification, FileHashes, Tier};

/// Where a system's files live inside the collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// Library root, e.g. `~/collections/my-collection/library`.
    pub library: PathBuf,
    /// One system's directory name under the library root.
    pub system: String,
}

impl Layout {
    pub fn new(library: impl Into<PathBuf>, system: impl Into<String>) -> Layout {
        Layout {
            library: library.into(),
            system: system.into(),
        }
    }

    /// `library/<system>` — the root every destination for this run must be
    /// inside (SR-7).
    pub fn system_dir(&self) -> PathBuf {
        self.library.join(&self.system)
    }
}

/// Directory holding the GoodTools-only tier inside a system (FR-LEGACY-2).
pub const GOODTOOLS_DIR: &str = "goodtools";

/// Characters that are illegal or hostile in file names on at least one of the
/// three platforms we support (docs/06 §13). DAT names are ASCII by convention
/// but TOSEC/GDRM names are not, so this table is shared by the importer and
/// the exporter rather than duplicated.
const ILLEGAL: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Reduce a DAT component name to a single safe file name.
///
/// Refuses (rather than quietly repairs) anything that could escape the system
/// directory: path separators, `..`, drive-letter-looking prefixes, absolute
/// paths, control characters, or nothing at all. A DAT is input we do not
/// control, so this is a security boundary, not cosmetic tidying (SR-7).
pub fn safe_file_name(component: &str) -> Result<String> {
    let raw = component.trim();
    if raw.is_empty() {
        return Err(Error::refused("SR-7", "component name is empty"));
    }
    // Reject traversal *before* touching characters: `../../etc/passwd` must
    // never reach the character filter, which would leave "etc_passwd".
    // A backslash counts as a separator too — libraries end up on FAT/exFAT and
    // NTFS sticks, where it is one.
    if raw.contains('/') || raw.contains('\\') {
        return Err(Error::refused(
            "SR-7",
            format!("component name {component:?} is not a plain file name"),
        ));
    }
    let path = Path::new(raw);
    for c in path.components() {
        match c {
            Component::Normal(part) if part.to_string_lossy() != ".." => {}
            _ => {
                return Err(Error::refused(
                    "SR-7",
                    format!("component name {component:?} is not a plain file name"),
                ));
            }
        }
    }
    if raw.chars().any(|c| c.is_control()) {
        return Err(Error::refused(
            "SR-7",
            format!("component name {component:?} contains a control character"),
        ));
    }
    let cleaned: String = raw
        .chars()
        .map(|c| if ILLEGAL.contains(&c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']);
    if cleaned.is_empty() {
        return Err(Error::refused(
            "SR-7",
            format!("component name {component:?} has no usable characters"),
        ));
    }
    Ok(cleaned.to_string())
}

/// Destination path for one file, per FR-LIB-1 / FR-LEGACY-2.
pub fn destination(layout: &Layout, tier: Tier, file_name: &str) -> PathBuf {
    let mut dir = layout.system_dir();
    if tier == Tier::Legacy {
        dir.push(GOODTOOLS_DIR);
    }
    dir.join(file_name)
}

/// SR-7: is `candidate` inside `root`, lexically?
///
/// Lexical on purpose — this runs before anything touches the disk, and it must
/// not be fooled by a symlink that does not exist yet. Callers additionally
/// refuse to write through a symlinked destination (see `crm_fs::execute`).
pub fn is_inside(root: &Path, candidate: &Path) -> bool {
    let Ok(root) = root.canonicalize() else {
        // Root does not exist yet: compare component-wise instead.
        return inside_lexically(root, candidate);
    };
    let normalized = normalize(candidate);
    normalized.starts_with(&root)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn inside_lexically(root: &Path, candidate: &Path) -> bool {
    normalize(candidate).starts_with(normalize(root))
}

/// Hashes actually measured on disk (of a source, or of a written temp file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actual {
    pub size: u64,
    pub sha1: Option<String>,
    pub md5: Option<String>,
    pub crc32: Option<u32>,
}

/// What we expect the written bytes to be: content is identity (SR-6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expectation {
    pub size: u64,
    pub sha1: Option<String>,
    pub md5: Option<String>,
    pub crc32: Option<u32>,
}

impl Expectation {
    /// Does a freshly computed hash triple satisfy the expectation?
    ///
    /// Every field the DAT declared must agree; fields the DAT did not declare
    /// cannot be checked, so they are ignored rather than failed.
    pub fn satisfied_by(&self, actual: &Actual) -> bool {
        self.size == actual.size
            && self
                .sha1
                .as_ref()
                .is_none_or(|want| actual.sha1.as_deref() == Some(want.as_str()))
            && self
                .md5
                .as_ref()
                .is_none_or(|want| actual.md5.as_deref() == Some(want.as_str()))
            && self.crc32.is_none_or(|want| actual.crc32 == Some(want))
    }
}

/// Which container format holds a member. `crm-archive` dispatches on it;
/// everyone else only carries it along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    SevenZip,
    TarXz,
}

/// One entry inside an archive, addressable as `container!inner/path`
/// (docs/04 §6). A pure-data reference: opening the archive is I/O and
/// belongs to `crm-archive`; the planner and executor only carry the
/// address around.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMember {
    /// The archive file on disk.
    pub archive: PathBuf,
    /// The member's path inside the archive, exactly as stored.
    pub name: String,
    pub kind: ArchiveKind,
}

impl ArchiveMember {
    /// Human-readable address, e.g. `/src/pack.zip!inner/game.sfc`.
    pub fn display(&self) -> String {
        format!("{}!{}", self.archive.display(), self.name)
    }
}

/// A surveyed file, ready to be planned: what it is, where it came from, and
/// what matching decided.
///
/// Produced by discovery/identification (`crm-identify`), consumed by planning
/// (`crm-fs`). Living in core keeps the two from disagreeing about what a file
/// is, and keeps both sides free of I/O in their rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Where the bytes live: the file itself for loose content, or the
    /// `container!member` address for an archive member.
    pub source: PathBuf,
    /// Set when `source` is an archive member: the bytes must be streamed
    /// out of the archive, never read as a plain file.
    pub member: Option<ArchiveMember>,
    pub hashes: FileHashes,
    pub classification: Classification,
    /// Name of the release that matched, from the DAT that matched it.
    pub release: Option<String>,
    /// The DAT's file name for this file — the intended library name.
    pub component: Option<String>,
    /// How many files the matched release has in total (1 = a single file).
    pub components: usize,
    /// Header bytes to strip on write (FR-DAT-7), from the matched
    /// component's DAT header.
    pub strip: Option<u64>,
}

impl Candidate {
    /// Bytes we expect on disk if this candidate is filed.
    pub fn expect(&self) -> Expectation {
        Expectation {
            size: self.hashes.size,
            sha1: self.hashes.sha1.clone(),
            md5: self.hashes.md5.clone(),
            crc32: self.hashes.crc32,
        }
    }

    /// Why this file should not be filed, if it should not.
    pub fn refuse_reason(&self) -> Option<SkipReason> {
        match &self.classification.verdict {
            crate::verdict::Verdict::Unknown => Some(SkipReason::Unknown),
            crate::verdict::Verdict::BadDump { .. } => Some(SkipReason::BadDump),
            _ if self.components > 1 => Some(SkipReason::NeedsSetSupport {
                components: self.components,
            }),
            _ if self.classification.tier.is_none() => Some(SkipReason::Unknown),
            _ => None,
        }
    }
}

/// What the executor found sitting at a destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collision {
    /// Nothing there: write it.
    Absent,
    /// Something there with exactly the expected bytes (SR-8): no-op.
    Identical,
    /// Something there with *different* bytes (SR-1): refuse.
    Different,
}

/// Why a candidate is not being written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// Nothing in any DAT recognized these bytes.
    Unknown,
    /// Matched, but the DAT flags the dump as bad; not filed by default.
    BadDump,
    /// A multi-component release (disc set, merged pair): needs archive/folder
    /// support, which is a later milestone. Reported, never half-written.
    NeedsSetSupport { components: usize },
    /// The destination already holds these exact bytes.
    AlreadyPresent,
    /// The name could not be made safe, or the path would leave the library.
    UnsafeName(String),
    /// SR-1: the destination exists with *different* bytes. Never overwritten,
    /// never auto-renamed — the run reports it and leaves both files alone.
    Occupied { path: PathBuf },
}

/// One planned file operation, or an explicit no-op.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Copy `source` to `destination`, verify, then optionally release the
    /// source to quarantine.
    Write {
        source: PathBuf,
        destination: PathBuf,
        expect: Expectation,
        /// `true` only when the run's mode is `move` (docs/06 §15.1). Never
        /// set for archive members: extracting a member does not remove
        /// anything from the archive, so there is nothing to release.
        release_source: bool,
        /// Set when the bytes live inside an archive.
        member: Option<ArchiveMember>,
        /// Leading bytes to drop when writing (FR-DAT-7 header strip).
        strip: Option<u64>,
    },
    /// Deliberately does nothing; kept in the plan so the report can explain it.
    Skip { source: PathBuf, reason: SkipReason },
}

impl Step {
    pub fn source(&self) -> &Path {
        match self {
            Step::Write { source, .. } | Step::Skip { source, .. } => source,
        }
    }

    pub fn writes(&self) -> bool {
        matches!(self, Step::Write { .. })
    }
}

/// A fully decided import: what will happen and what will not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
}

impl Plan {
    pub fn writes(
        &self,
    ) -> impl Iterator<Item = (&Path, &Path, &Expectation, bool, &Option<ArchiveMember>)> + '_ {
        self.steps.iter().filter_map(|s| match s {
            Step::Write {
                source,
                destination,
                expect,
                release_source,
                member,
                ..
            } => Some((
                source.as_path(),
                destination.as_path(),
                expect,
                *release_source,
                member,
            )),
            Step::Skip { .. } => None,
        })
    }

    /// Does any step release (quarantine) its source? Those runs need explicit
    /// confirmation, however many files they touch.
    pub fn releases_sources(&self) -> bool {
        self.steps.iter().any(|s| {
            matches!(
                s,
                Step::Write {
                    release_source: true,
                    ..
                }
            )
        })
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn count_writes(&self) -> usize {
        self.steps.iter().filter(|s| s.writes()).count()
    }

    pub fn count_skips(&self) -> usize {
        self.steps.len().saturating_sub(self.count_writes())
    }
}

/// Decide one candidate's step from what the executor observed at its
/// destination. Name safety and confinement are decided earlier by
/// [`safe_file_name`] and [`is_inside`]; this is the collision policy only.
pub fn decide(
    source: PathBuf,
    destination: PathBuf,
    expect: Expectation,
    release_source: bool,
    member: Option<ArchiveMember>,
    strip: Option<u64>,
    collision: Collision,
) -> Step {
    match collision {
        Collision::Absent => Step::Write {
            source,
            destination,
            expect,
            release_source,
            member,
            strip,
        },
        // SR-8: identical bytes already filed — re-running changes nothing.
        Collision::Identical => Step::Skip {
            source,
            reason: SkipReason::AlreadyPresent,
        },
        // SR-1: different bytes at that name.
        Collision::Different => Step::Skip {
            source,
            reason: SkipReason::Occupied { path: destination },
        },
    }
}

/// The file name and role a release's payload component asks for.
///
/// Multi-component releases have no single answer, and guessing one would write
/// a partial set — so they are reported as needing set support instead.
pub fn payload_component(release: &Release) -> Option<&crate::dat::Component> {
    if release.is_multifile() {
        return None;
    }
    release.payload()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_in_a_component_name_is_refused_not_repaired() {
        // The DAT is untrusted input: these must never become writes.
        for bad in [
            "../../etc/passwd",
            "/etc/passwd",
            "..",
            ".",
            "a/../../b",
            "",
            "   ",
            "a\\b",
        ] {
            let err = safe_file_name(bad).unwrap_err();
            assert!(err.to_string().contains("SR-7"), "{bad:?} -> {err}");
        }
    }

    #[test]
    fn platform_hostile_characters_are_replaced() {
        assert_eq!(
            safe_file_name(r#"Game: "The" <v2>*?.sfc"#).unwrap(),
            "Game_ _The_ _v2___.sfc"
        );
        assert_eq!(
            safe_file_name("Cronus|Kono.sfc").unwrap(),
            "Cronus_Kono.sfc"
        );
        // Trailing dots/spaces are lost on Windows; drop them up front so the
        // library name matches what the filesystem will actually hold.
        assert_eq!(safe_file_name("Game (USA)  ").unwrap(), "Game (USA)");
        assert_eq!(
            safe_file_name("Normal (USA).sfc").unwrap(),
            "Normal (USA).sfc"
        );
    }

    #[test]
    fn control_characters_are_refused() {
        assert!(safe_file_name("Game\u{1}.sfc").is_err());
    }

    #[test]
    fn legacy_tier_files_go_to_the_goodtools_subdirectory() {
        let layout = Layout::new("/lib", "snes");
        assert_eq!(
            destination(&layout, Tier::Primary, "a.sfc"),
            Path::new("/lib/snes/a.sfc")
        );
        assert_eq!(
            destination(&layout, Tier::Legacy, "a.sfc"),
            Path::new("/lib/snes/goodtools/a.sfc")
        );
        assert_eq!(layout.system_dir(), Path::new("/lib/snes"));
    }

    #[test]
    fn confinement_accepts_children_and_rejects_escapes() {
        let root = Path::new("/lib/snes");
        assert!(is_inside(root, Path::new("/lib/snes/a.sfc")));
        assert!(is_inside(root, Path::new("/lib/snes/goodtools/a.sfc")));
        assert!(!is_inside(root, Path::new("/lib/other/a.sfc")));
        assert!(!is_inside(root, Path::new("/lib/snes/../other/a.sfc")));
        assert!(!is_inside(root, Path::new("/")));
    }

    #[test]
    fn expectation_checks_only_what_the_dat_declared() {
        let expect = Expectation {
            size: 10,
            sha1: Some("aa".into()),
            md5: None,
            crc32: None,
        };
        let actual = |size: u64, sha1: Option<&str>| Actual {
            size,
            sha1: sha1.map(str::to_string),
            md5: None,
            crc32: None,
        };
        assert!(expect.satisfied_by(&actual(10, Some("aa"))));
        assert!(!expect.satisfied_by(&actual(10, Some("bb"))));
        assert!(!expect.satisfied_by(&actual(11, Some("aa"))));
        // Nothing to verify against, so anything with the right size passes:
        // the DAT simply declared no hashes.
        let weak = Expectation {
            size: 10,
            sha1: None,
            md5: None,
            crc32: None,
        };
        assert!(weak.satisfied_by(&actual(10, Some("zz"))));
        assert!(!weak.satisfied_by(&actual(11, Some("zz"))));
    }

    #[test]
    fn identical_bytes_are_a_no_op_and_different_bytes_are_refused() {
        let expect = Expectation {
            size: 1,
            sha1: None,
            md5: None,
            crc32: None,
        };
        let src = PathBuf::from("/src/a.sfc");
        let dest = PathBuf::from("/lib/snes/a.sfc");

        let step = decide(
            src.clone(),
            dest.clone(),
            expect.clone(),
            false,
            None,
            None,
            Collision::Absent,
        );
        assert!(step.writes());

        // SR-8
        let step = decide(
            src.clone(),
            dest.clone(),
            expect.clone(),
            false,
            None,
            None,
            Collision::Identical,
        );
        assert_eq!(
            step,
            Step::Skip {
                source: src.clone(),
                reason: SkipReason::AlreadyPresent
            }
        );

        // SR-1: different content at the name — a refusal, never an overwrite.
        let src2 = src.clone();
        let step = decide(
            src2,
            dest.clone(),
            expect,
            false,
            None,
            None,
            Collision::Different,
        );
        assert_eq!(
            step,
            Step::Skip {
                source: src,
                reason: SkipReason::Occupied { path: dest }
            }
        );
    }

    #[test]
    fn only_move_mode_releases_sources() {
        let expect = Expectation {
            size: 1,
            sha1: None,
            md5: None,
            crc32: None,
        };
        let mut plan = Plan::default();
        plan.steps.push(decide(
            "/s/a".into(),
            "/lib/snes/a".into(),
            expect.clone(),
            false,
            None,
            None,
            Collision::Absent,
        ));
        assert!(!plan.releases_sources());
        assert_eq!(plan.count_writes(), 1);

        plan.steps.push(decide(
            "/s/b".into(),
            "/lib/snes/b".into(),
            expect,
            true,
            None,
            None,
            Collision::Absent,
        ));
        assert!(plan.releases_sources());
        assert_eq!(plan.count_writes(), 2);
        assert_eq!(plan.count_skips(), 0);
    }

    #[test]
    fn multi_component_releases_have_no_single_payload() {
        fn rel(components: &[&str]) -> Release {
            Release {
                id: crate::dat::ReleaseId(0),
                name: "x".into(),
                parsed: None,
                components: components
                    .iter()
                    .enumerate()
                    .map(|(n, name)| crate::dat::Component {
                        name: (*name).into(),
                        role: crate::dat::ComponentRole::Data,
                        size: Some(1),
                        crc32: None,
                        md5: None,
                        sha1: Some(format!("sha-{n}")),
                        header: None,
                        merged: None,
                    })
                    .collect(),
                parent_name: None,
                comment: None,
            }
        }
        assert!(payload_component(&rel(&["a.sfc"])).is_some());
        // A disc set must never be written as "just one of its files".
        assert!(payload_component(&rel(&["a.cue", "a.bin"])).is_none());
    }
}
