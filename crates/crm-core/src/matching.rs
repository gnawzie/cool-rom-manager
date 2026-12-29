//! Matching: candidate hashes → verdicts (docs/02-architecture.md pipeline,
//! FR-DAT-4, FR-LEGACY-2).
//!
//! Pure logic over data the earlier stages already produced: no filesystem, no
//! DAT parsing, no I/O. The two-tier rule lives here so that every frontend
//! (CLI now, TUI later) classifies identically:
//!
//! 1. try the system's **primary** DAT (No-Intro/Redump) — sha1, then md5, then
//!    crc32+size (see [`crate::dat::HashIndex`]);
//! 2. if that misses, try the **legacy** (GoodTools) DAT;
//! 3. otherwise `Unknown` — report-only, never an error, never a delete.
//!
//! `Misplaced` and `Duplicate` need library state (other files, other sources),
//! so they are produced by the scan/store layer, not here.

use std::collections::HashSet;

use crate::dat::{Component, Dat, HashIndex, HashKey, Release, ReleaseId};
use crate::naming::ParsedName;
use crate::verdict::Verdict;

/// A file's identity as far as matching is concerned.
///
/// Deliberately not a path: the same bytes in two places must classify the same
/// way, and archive members (milestone 4) will produce these too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHashes {
    pub size: u64,
    pub crc32: Option<u32>,
    pub md5: Option<String>,
    pub sha1: Option<String>,
}

impl FileHashes {
    /// Build from [`crm_hash::Hashes`] without that crate depending on core.
    pub fn new(size: u64, crc32: Option<u32>, md5: Option<String>, sha1: Option<String>) -> Self {
        FileHashes {
            size,
            crc32,
            md5,
            sha1,
        }
    }
}

/// Which DAT tier produced a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// The modern DAT for this system (No-Intro, Redump, …).
    Primary,
    /// The legacy GoodTools fallback (FR-LEGACY-2 step 2).
    Legacy,
}

/// What matching concluded about one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub verdict: Verdict,
    /// Which tier matched, if any.
    pub tier: Option<Tier>,
    /// Which hash produced the hit — reports need this ("how did it match?").
    pub key: Option<HashKey>,
}

impl Classification {
    pub fn unknown() -> Classification {
        Classification {
            verdict: Verdict::Unknown,
            tier: None,
            key: None,
        }
    }

    pub fn matched(&self) -> bool {
        self.tier.is_some()
    }
}

struct TierIndex<'a> {
    dat: &'a Dat,
    index: HashIndex<'a>,
}

/// A matcher over one system's DATs: a required-or-optional primary plus an
/// optional legacy tier.
pub struct Matcher<'a> {
    primary: Option<TierIndex<'a>>,
    legacy: Option<TierIndex<'a>>,
}

impl<'a> Matcher<'a> {
    pub fn new(primary: Option<&'a Dat>, legacy: Option<&'a Dat>) -> Matcher<'a> {
        Matcher {
            primary: primary.map(|d| TierIndex {
                index: HashIndex::build(d),
                dat: d,
            }),
            legacy: legacy.map(|d| TierIndex {
                index: HashIndex::build(d),
                dat: d,
            }),
        }
    }

    pub fn primary(&self) -> Option<&Dat> {
        self.primary.as_ref().map(|t| t.dat)
    }

    pub fn legacy(&self) -> Option<&Dat> {
        self.legacy.as_ref().map(|t| t.dat)
    }

    /// Classify one file against primary, then legacy.
    pub fn classify(&self, hashes: &FileHashes) -> Classification {
        if let Some(hit) = self.lookup(&self.primary, hashes) {
            let (release, key) = hit;
            return Classification {
                verdict: verdict_for(self.primary.as_ref().unwrap().dat, release, false),
                tier: Some(Tier::Primary),
                key: Some(key),
            };
        }
        if let Some(hit) = self.lookup(&self.legacy, hashes) {
            let (release, key) = hit;
            return Classification {
                // A legacy-tier hit is GoodTools-only by definition (FR-LEGACY-2
                // step 2): the modern DAT did not recognize these bytes.
                verdict: verdict_for(self.legacy.as_ref().unwrap().dat, release, true),
                tier: Some(Tier::Legacy),
                key: Some(key),
            };
        }
        Classification::unknown()
    }

    fn lookup(
        &self,
        tier: &Option<TierIndex<'a>>,
        hashes: &FileHashes,
    ) -> Option<(ReleaseId, HashKey)> {
        let tier = tier.as_ref()?;
        let hit = tier.index.lookup(
            hashes.sha1.as_deref(),
            hashes.md5.as_deref(),
            hashes.crc32,
            Some(hashes.size),
        )?;
        // Several DAT entries can share bytes (regional re-releases, hacks that
        // reuse a ROM). Prefer one whose declared size equals the file's, which
        // is the only disambiguation available without reading the file again.
        let release = hit
            .releases
            .iter()
            .copied()
            .find(|id| {
                tier.dat
                    .release(*id)
                    .is_some_and(|r| r.components.iter().any(|c| size_agrees(c, hashes)))
            })
            .unwrap_or(hit.releases[0]);
        Some((release, hit.key))
    }
}

/// Does the component's declared size agree with what we measured?
///
/// The hash already matched; size is only a tie-breaker between DAT entries
/// that share bytes.
fn size_agrees(c: &Component, hashes: &FileHashes) -> bool {
    c.size == Some(hashes.size)
}

/// A match is `Have`, unless the DAT itself flags the dump as bad.
///
/// Depends on the name pass having run (`Release::parsed`); without it a known
/// bad dump is indistinguishable from a good one, so annotate before matching.
fn verdict_for(dat: &Dat, release: ReleaseId, legacy: bool) -> Verdict {
    let bad = dat
        .release(release)
        .and_then(|r| r.parsed.as_ref())
        .map(|p: &ParsedName| p.bad_dump)
        .unwrap_or(false);
    if bad {
        return Verdict::BadDump { release };
    }
    if legacy {
        Verdict::GoodtoolsOnly { release }
    } else {
        Verdict::Have {
            release,
            via: dat.set.group.clone(),
        }
    }
}

/// Releases in `dat` that no file matched (FR-DAT-6 have/missing reports).
///
/// Unhashable DAT entries (nodump) are excluded: they cannot be had or missed.
pub fn missing_releases<'d>(dat: &'d Dat, have: &HashSet<ReleaseId>) -> Vec<&'d Release> {
    dat.releases
        .iter()
        .filter(|r| r.payload().is_some() && !have.contains(&r.id))
        .collect()
}

/// The release a verdict points at, for reporting.
pub fn verdict_release(v: &Verdict) -> Option<ReleaseId> {
    match v {
        Verdict::Have { release, .. }
        | Verdict::GoodtoolsOnly { release }
        | Verdict::BadDump { release }
        | Verdict::Misplaced { release, .. }
        | Verdict::Duplicate { of: release } => Some(*release),
        Verdict::Unknown => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dat::{Component, ComponentRole, DatGroup, DatSet};
    use crate::naming::ParsedName;

    fn release(id: u32, name: &str, sha1: &str, size: u64, bad_dump: bool) -> Release {
        Release {
            id: ReleaseId(id),
            name: name.into(),
            parsed: Some(ParsedName {
                bad_dump,
                ..ParsedName::unknown(name)
            }),
            components: vec![Component {
                name: format!("{name}.sfc"),
                role: ComponentRole::Data,
                size: Some(size),
                crc32: None,
                md5: None,
                sha1: Some(sha1.into()),
                header: None,
                merged: None,
            }],
            parent_name: None,
            comment: None,
        }
    }

    fn dat(group: DatGroup, releases: Vec<Release>) -> Dat {
        Dat {
            set: DatSet::unknown(group),
            releases,
        }
    }

    fn hashes(sha1: &str, size: u64) -> FileHashes {
        FileHashes {
            size,
            crc32: None,
            md5: None,
            sha1: Some(sha1.into()),
        }
    }

    #[test]
    fn primary_hit_is_have() {
        let primary = dat(
            DatGroup::NoIntro,
            vec![release(0, "Super Metroid (USA)", "aa", 100, false)],
        );
        let m = Matcher::new(Some(&primary), None);
        let c = m.classify(&hashes("aa", 100));
        assert!(matches!(
            c.verdict,
            Verdict::Have {
                release: ReleaseId(0),
                via: DatGroup::NoIntro
            }
        ));
        assert_eq!(c.tier, Some(Tier::Primary));
        assert_eq!(c.key, Some(HashKey::Sha1));
        assert!(c.matched());
    }

    #[test]
    fn legacy_tier_is_only_consulted_when_primary_misses() {
        let primary = dat(
            DatGroup::NoIntro,
            vec![release(0, "Super Metroid (USA)", "aa", 100, false)],
        );
        let legacy = dat(
            DatGroup::GoodTools,
            vec![release(0, "Super Metroid (U) [!]", "bb", 100, false)],
        );
        let m = Matcher::new(Some(&primary), Some(&legacy));

        // A file only GoodTools knows about lands in the legacy tier.
        let c = m.classify(&hashes("bb", 100));
        assert!(matches!(
            c.verdict,
            Verdict::GoodtoolsOnly {
                release: ReleaseId(0)
            }
        ));
        assert_eq!(c.tier, Some(Tier::Legacy));

        // A file both know about is reported as a primary match: the modern DAT
        // wins the name and the have/missing accounting (FR-LEGACY-3).
        let c = m.classify(&hashes("aa", 100));
        assert!(matches!(c.verdict, Verdict::Have { .. }));
        assert_eq!(c.tier, Some(Tier::Primary));
    }

    #[test]
    fn a_known_bad_dump_is_never_reported_as_have() {
        let primary = dat(
            DatGroup::NoIntro,
            vec![release(0, "Zelda (USA) [b]", "aa", 100, true)],
        );
        let m = Matcher::new(Some(&primary), None);
        assert!(matches!(
            m.classify(&hashes("aa", 100)).verdict,
            Verdict::BadDump {
                release: ReleaseId(0)
            }
        ));
    }

    #[test]
    fn unknown_is_a_verdict_not_an_error() {
        let primary = dat(
            DatGroup::NoIntro,
            vec![release(0, "Super Metroid (USA)", "aa", 100, false)],
        );
        let m = Matcher::new(Some(&primary), None);
        let c = m.classify(&hashes("zz", 100));
        assert_eq!(c.verdict, Verdict::Unknown);
        assert!(!c.matched());
        assert_eq!(c.key, None);
    }

    #[test]
    fn no_dats_at_all_is_unknown_not_a_panic() {
        let m = Matcher::new(None, None);
        assert_eq!(m.classify(&hashes("aa", 1)).verdict, Verdict::Unknown);
        assert!(m.primary().is_none());
    }

    #[test]
    fn ambiguous_bytes_prefer_the_release_whose_size_agrees() {
        // Two entries share a sha1; only one declares the size we measured.
        let primary = dat(
            DatGroup::NoIntro,
            vec![
                release(0, "Game (Japan)", "aa", 64, false),
                release(1, "Game (USA)", "aa", 128, false),
            ],
        );
        let m = Matcher::new(Some(&primary), None);
        let c = m.classify(&hashes("aa", 128));
        assert!(matches!(
            c.verdict,
            Verdict::Have {
                release: ReleaseId(1),
                ..
            }
        ));
    }

    #[test]
    fn missing_excludes_entries_that_cannot_be_matched() {
        let mut d = dat(
            DatGroup::NoIntro,
            vec![
                release(0, "Have Me", "aa", 100, false),
                release(1, "Miss Me", "bb", 100, false),
            ],
        );
        d.releases.push(Release {
            id: ReleaseId(2),
            name: "Nodump".into(),
            parsed: Some(ParsedName::unknown("Nodump")),
            components: vec![Component {
                name: "unknown.sfc".into(),
                role: ComponentRole::Data,
                size: None,
                crc32: None,
                md5: None,
                sha1: None,
                header: None,
                merged: None,
            }],
            parent_name: None,
            comment: None,
        });

        let have: HashSet<ReleaseId> = [ReleaseId(0)].into_iter().collect();
        let missing = missing_releases(&d, &have);
        assert_eq!(
            missing.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["Miss Me"]
        );
    }

    #[test]
    fn verdict_release_extracts_the_id() {
        assert_eq!(
            verdict_release(&Verdict::Have {
                release: ReleaseId(3),
                via: DatGroup::NoIntro
            }),
            Some(ReleaseId(3))
        );
        assert_eq!(verdict_release(&Verdict::Unknown), None);
    }
}
