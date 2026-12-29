//! Library verification (Milestone 5): re-hash what is in the library and
//! re-match it against the system's DATs.
//!
//! Four outcomes per file, plus the DAT-side view:
//!
//! * **ok** — matched a primary release by hash.
//! * **legacy-only** — matched only the legacy (GoodTools) tier.
//! * **mismatched** — no hash matched, but the file's name *is* a DAT
//!   component name: right name, wrong bytes (corruption, a re-dump, or a
//!   file swapped in by hand).
//! * **unknown** — no hash and no name match: not in either DAT.
//!
//! On the DAT side, hashable primary releases no file matched are
//! **missing**; nodump-style entries (no payload hash) are never missing,
//! they cannot be had or missed. Read-only: this module hashes and reports,
//! it never writes.

use std::collections::HashSet;
use std::path::PathBuf;

use crm_core::dat::{Dat, Release, ReleaseId};
use crm_core::matching::{missing_releases, verdict_release, FileHashes, Matcher, Tier};
use crm_identify::Identified;

/// One file whose bytes do not match the DAT release its name claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub path: PathBuf,
    /// The DAT component name the file's name matched.
    pub claimed: String,
}

/// The result of verifying one system's library directory.
#[derive(Debug, Clone, Default)]
pub struct VerifyReport {
    /// Files matched against the primary DAT.
    pub ok: usize,
    /// Files matched only against the legacy DAT.
    pub legacy_only: usize,
    /// Right name, wrong bytes.
    pub mismatched: Vec<Mismatch>,
    /// No hash match and no name match.
    pub unknown: Vec<PathBuf>,
    /// Hashable primary releases no file matched.
    pub missing: Vec<Release>,
    /// Files that existed but could not be hashed.
    pub errors: Vec<PathBuf>,
}

impl VerifyReport {
    /// Anything wrong enough to fail a CI-style check: a mismatch, an
    /// unknown file, a hash error, or a missing release.
    pub fn is_clean(&self) -> bool {
        self.mismatched.is_empty()
            && self.unknown.is_empty()
            && self.missing.is_empty()
            && self.errors.is_empty()
    }
}

/// Verify `identified` (already hashed) against `primary` and an optional
/// `legacy` tier. Only primary-tier hits mark a release as had.
pub fn verify(identified: &[Identified], primary: &Dat, legacy: Option<&Dat>) -> VerifyReport {
    let matcher = Matcher::new(Some(primary), legacy);
    let names = component_names(primary, legacy);
    let mut have: HashSet<ReleaseId> = HashSet::new();
    let mut report = VerifyReport::default();

    for f in identified {
        let hashes = FileHashes::new(
            f.size,
            f.hashes.crc32,
            f.hashes.md5.clone(),
            f.hashes.sha1.clone(),
        );
        let c = matcher.classify(&hashes);
        match c.tier {
            Some(Tier::Primary) => {
                report.ok += 1;
                if let Some(id) = verdict_release(&c.verdict) {
                    have.insert(id);
                }
            }
            Some(Tier::Legacy) => report.legacy_only += 1,
            None => match claimed_name(f, &names) {
                Some(claimed) => report.mismatched.push(Mismatch {
                    path: f.path.clone(),
                    claimed,
                }),
                None => report.unknown.push(f.path.clone()),
            },
        }
    }
    report.missing = missing_releases(primary, &have)
        .into_iter()
        .cloned()
        .collect();
    report
}

/// Every component name in either DAT, lowercased, for name matching.
fn component_names(primary: &Dat, legacy: Option<&Dat>) -> HashSet<String> {
    let mut names = HashSet::new();
    for dat in [Some(primary), legacy].into_iter().flatten() {
        for release in &dat.releases {
            for component in &release.components {
                names.insert(component.name.to_ascii_lowercase());
            }
        }
    }
    names
}

/// The DAT component name this file claims, if its display name matches one.
/// Archive members claim by their in-archive name; loose files by file name.
fn claimed_name(f: &Identified, names: &HashSet<String>) -> Option<String> {
    let display = match &f.member {
        Some(member) => member.name.clone(),
        None => f
            .path
            .as_path()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())?,
    };
    let base = std::path::Path::new(&display)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())?;
    let lower = base.to_ascii_lowercase();
    names.contains(&lower).then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_core::dat::{Component, ComponentRole, DatSet};
    use crm_hash::Hashes;
    use crm_identify::Format;

    fn dat(mut releases: Vec<Release>) -> Dat {
        for (i, release) in releases.iter_mut().enumerate() {
            release.id = ReleaseId(i as u32);
        }
        Dat {
            set: DatSet::unknown(crm_core::dat::DatGroup::NoIntro),
            releases,
        }
    }

    fn release(name: &str, component: Component) -> Release {
        Release {
            id: ReleaseId(0),
            name: name.into(),
            parsed: None,
            components: vec![component],
            parent_name: None,
            comment: None,
        }
    }

    fn component(name: &str, crc: u32) -> Component {
        Component {
            name: name.into(),
            role: ComponentRole::Data,
            size: Some(3),
            crc32: Some(crc),
            md5: None,
            sha1: None,
            header: None,
            merged: None,
        }
    }

    fn identified(path: &str, crc: u32) -> Identified {
        Identified {
            path: PathBuf::from(path),
            member: None,
            size: 3,
            hashes: Hashes {
                crc32: Some(crc),
                md5: None,
                sha1: None,
            },
            format: Format::Other,
        }
    }

    #[test]
    fn ok_legacy_mismatch_unknown_and_missing() {
        let primary = dat(vec![
            release("Game (USA)", component("game.sfc", 0x352441c2)),
            release("Other (USA)", component("other.sfc", 0x11111111)),
        ]);
        let legacy = dat(vec![release(
            "Legacy Game",
            component("legacy.sfc", 0x22222222),
        )]);
        let files = vec![
            identified("lib/game.sfc", 0x352441c2),   // ok
            identified("lib/legacy.sfc", 0x22222222), // legacy-only
            identified("lib/other.sfc", 0xdeadbeef),  // mismatch: name, wrong crc
            identified("lib/stray.sfc", 0x33333333),  // unknown
        ];
        let report = verify(&files, &primary, Some(&legacy));
        assert_eq!(report.ok, 1);
        assert_eq!(report.legacy_only, 1);
        assert_eq!(
            report.mismatched,
            vec![Mismatch {
                path: PathBuf::from("lib/other.sfc"),
                claimed: "other.sfc".into(),
            }]
        );
        assert_eq!(report.unknown, vec![PathBuf::from("lib/stray.sfc")]);
        assert_eq!(report.missing.len(), 1);
        assert_eq!(report.missing[0].name, "Other (USA)");
        assert!(!report.is_clean());
    }

    #[test]
    fn clean_when_everything_matches() {
        let primary = dat(vec![release(
            "Game (USA)",
            component("game.sfc", 0x352441c2),
        )]);
        let report = verify(&[identified("lib/game.sfc", 0x352441c2)], &primary, None);
        assert!(report.is_clean());
        assert_eq!(report.ok, 1);
    }
}
