//! Canonical DAT model (docs/03-dat-ecosystem.md §7).
//!
//! Every DAT group (No-Intro, Redump, TOSEC, GoodTools, Libretro, custom) parses
//! into *this* one representation. Nothing downstream knows which group a DAT
//! came from except where a group-specific rule genuinely applies (the
//! primary/legacy tiering, FR-LEGACY-2).
//!
//! Identity rules worth remembering:
//!
//! * A **release**'s identity = (DAT revision, DAT entry).
//! * A **physical thing**'s identity = the hash set of its components.
//!   Cross-group joins happen through hashes, never through names.
//! * Display names are canonicalized elsewhere (the primary DAT's name wins;
//!   other groups' names are aliases) — see docs/03 §7.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::naming::ParsedName;

/// Which DAT ecosystem a file came from. Drives parsing quirks, naming rules
/// and the primary/legacy tiering — nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DatGroup {
    NoIntro,
    Redump,
    Tosec,
    GoodTools,
    Libretro,
    /// User-supplied DAT whose group we could not (or need not) determine.
    Custom(String),
}

impl DatGroup {
    pub fn as_str(&self) -> &str {
        match self {
            DatGroup::NoIntro => "nointro",
            DatGroup::Redump => "redump",
            DatGroup::Tosec => "tosec",
            DatGroup::GoodTools => "goodtools",
            DatGroup::Libretro => "libretro",
            DatGroup::Custom(s) => s,
        }
    }
}

impl fmt::Display for DatGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One DAT file, as declared by its own header.
///
/// `name` is the header's official system name — e.g.
/// "Nintendo - Super Nintendo Entertainment System" — which becomes the
/// library directory / display-name default (docs/02-architecture.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatSet {
    pub group: DatGroup,
    pub name: String,
    pub description: Option<String>,
    pub version: Option<String>,
    pub author: Option<String>,
    pub date: Option<String>,
    pub homepage: Option<String>,
    pub comment: Option<String>,
}

impl DatSet {
    /// Header fields absent from a DAT default to "unknown", never to a
    /// plausible-looking guess: the name becomes the library directory.
    pub fn unknown(group: DatGroup) -> Self {
        DatSet {
            group,
            name: String::new(),
            description: None,
            version: None,
            author: None,
            date: None,
            homepage: None,
            comment: None,
        }
    }

    /// Stable string identifying *this revision* of a DAT. Used for state-DB
    /// keys (FR-DAT-3) and reports; two DATs with the same group+name but a
    /// different version are different revisions.
    pub fn revision_key(&self) -> String {
        format!(
            "{}:{}:{}",
            self.group,
            self.name,
            self.version.as_deref().unwrap_or("?")
        )
    }
}

/// What a component file is *for* inside a multi-file release. Disc sets are
/// moved, verified and converted as units, so the role matters (docs/02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComponentRole {
    /// The main data track / the ROM itself.
    Data,
    Cue,
    Gdi,
    Track,
    /// Sub-channel data (`*.sub`, Redump SBI-style companions).
    Sub,
    /// Encryption/signing key file (e.g. Dreamcast GD key).
    Key,
}

/// Header information (FR-DAT-7). Some systems circulate both headered and
/// headerless dumps; No-Intro publishes header-detection XMLs that
/// `crm-identify` consumes. The DAT records the header, not the payload.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Header {
    pub name: Option<String>,
    pub size: Option<u64>,
    pub crc32: Option<u32>,
}

/// One file a release is made of.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Component {
    pub name: String,
    pub role: ComponentRole,
    pub size: Option<u64>,
    pub crc32: Option<u32>,
    /// Lowercase hex, fixed width (32 for md5, 40 for sha1) or `None`.
    pub md5: Option<String>,
    pub sha1: Option<String>,
    pub header: Option<Header>,
    /// CLRMamePro `merge` flag: this component is a merged-rom-set part.
    pub merged: Option<bool>,
}

impl Component {
    /// True when this component carries at least one hash we can index.
    ///
    /// Deliberately role-agnostic: Redump disc sets hash their cue sheet *and*
    /// every track individually, and all of those are legitimate lookup keys.
    /// Restricting the index to `Data` components makes disc systems
    /// unmatchable — a bug this crate's real-DAT test caught.
    pub fn is_matchable(&self) -> bool {
        self.sha1.is_some() || self.md5.is_some() || self.crc32.is_some()
    }
}

/// Index-assigned handle for a release inside one [`Dat`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ReleaseId(pub u32);

/// One game/version release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub id: ReleaseId,
    /// Raw name exactly as the DAT writes it, e.g.
    /// `Super Metroid (USA, Europe) (En,Fr,De)`.
    pub name: String,
    /// Filled in by the naming pass (see [`crate::naming`]); `None` until then.
    pub parsed: Option<ParsedName>,
    pub components: Vec<Component>,
    /// Parent as *written in the DAT* (`cloneof` / `romof`), i.e. a name.
    /// Resolved to a [`ReleaseId`] by [`Dat::parent_links`].
    pub parent_name: Option<String>,
    pub comment: Option<String>,
}

impl Release {
    /// The component that represents this release when it is matched as a
    /// single file: the `Data` component for cartridge releases, else the cue
    /// sheet, else the first hashed component.
    ///
    /// This is a *reporting/identification* convenience, not the matching rule:
    /// a disc release is identified by its whole set (docs/04-file-formats.md),
    /// and `HashIndex` covers every hashed component regardless. Returns `None`
    /// only for entries with no hashes at all (nodump-style).
    pub fn payload(&self) -> Option<&Component> {
        fn first(r: &Release, role: ComponentRole) -> Option<&Component> {
            r.components
                .iter()
                .find(|c| c.role == role && c.is_matchable())
        }
        first(self, ComponentRole::Data)
            .or_else(|| first(self, ComponentRole::Cue))
            .or_else(|| self.components.iter().find(|c| c.is_matchable()))
    }

    /// Multi-component (disc-style) release, where several files travel together.
    pub fn is_multifile(&self) -> bool {
        self.components.len() > 1
    }
}

/// A parsed DAT: header + releases. `ReleaseId(i)` indexes `releases[i]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dat {
    pub set: DatSet,
    pub releases: Vec<Release>,
}

impl Dat {
    pub fn new(set: DatSet) -> Self {
        Dat {
            set,
            releases: Vec::new(),
        }
    }

    pub fn release(&self, id: ReleaseId) -> Option<&Release> {
        self.releases.get(id.0 as usize)
    }

    /// Releases whose parent link resolves, as (clone, parent).
    ///
    /// Unresolvable parent names are *reported, not fatal* (a P/C DAT that lost
    /// its parent, or a partial excerpt): merge decisions simply fall back to
    /// treating those releases as standalone.
    pub fn parent_links(&self) -> Vec<(ReleaseId, ReleaseId)> {
        let by_name: HashMap<&str, ReleaseId> = self
            .releases
            .iter()
            .map(|r| (r.name.as_str(), r.id))
            .collect();
        self.releases
            .iter()
            .filter_map(|r| {
                let parent = r.parent_name.as_deref()?;
                let pid = by_name.get(parent).copied()?;
                (pid != r.id).then_some((r.id, pid))
            })
            .collect()
    }

    /// Number of releases with no payload hash at all (nodump-ish entries).
    pub fn unhashable_count(&self) -> usize {
        self.releases
            .iter()
            .filter(|r| r.payload().is_none())
            .count()
    }
}

/// Which hash produced a hit. Reported so the CLI can say *how* something
/// matched — the PoC's most useful observation was that No-Intro matches were
/// raw-byte hits and that header-strip variants never fired (poc/README.md §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HashKey {
    Sha1,
    Md5,
    Crc32Size,
}

impl fmt::Display for HashKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            HashKey::Sha1 => "sha1",
            HashKey::Md5 => "md5",
            HashKey::Crc32Size => "crc32+size",
        };
        f.write_str(s)
    }
}

/// A successful index lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit<'a> {
    /// Zero or more releases share this hash (hacks/overdumps reuse bytes).
    pub releases: &'a [ReleaseId],
    pub key: HashKey,
}

/// Flat hash index over one DAT — the whole matching strategy.
///
/// Precedence mirrors FR-DAT-2: sha1, then md5, then crc32+size. No fuzzy name
/// logic in the hot path: the PoC showed flat hash lookup matched everything
/// that should match, on a real 11k-file corpus.
#[derive(Debug)]
pub struct HashIndex<'a> {
    dat: &'a Dat,
    by_sha1: HashMap<String, Vec<ReleaseId>>,
    by_md5: HashMap<String, Vec<ReleaseId>>,
    by_crc_size: HashMap<(u32, u64), Vec<ReleaseId>>,
}

impl<'a> HashIndex<'a> {
    pub fn build(dat: &'a Dat) -> Self {
        let mut idx = HashIndex {
            dat,
            by_sha1: HashMap::new(),
            by_md5: HashMap::new(),
            by_crc_size: HashMap::new(),
        };
        for r in &dat.releases {
            for c in r.components.iter().filter(|c| c.is_matchable()) {
                if let Some(h) = &c.sha1 {
                    idx.by_sha1.entry(h.clone()).or_default().push(r.id);
                }
                if let Some(h) = &c.md5 {
                    idx.by_md5.entry(h.clone()).or_default().push(r.id);
                }
                if let (Some(crc), Some(size)) = (c.crc32, c.size) {
                    idx.by_crc_size.entry((crc, size)).or_default().push(r.id);
                }
            }
        }
        idx
    }

    /// Best available lookup for a file we have hashed (partially at most).
    ///
    /// Note the deliberate absence of prefix/overdump handling: an overdump is
    /// longer than any DAT'd size and is expected to land in the GoodTools
    /// tier instead (poc/README.md "Known simplifications").
    pub fn lookup(
        &self,
        sha1: Option<&str>,
        md5: Option<&str>,
        crc32: Option<u32>,
        size: Option<u64>,
    ) -> Option<Hit<'_>> {
        if let Some(s) = sha1 {
            if let Some(hits) = self.by_sha1.get(s) {
                return Some(Hit {
                    releases: hits,
                    key: HashKey::Sha1,
                });
            }
        }
        if let Some(m) = md5 {
            if let Some(hits) = self.by_md5.get(m) {
                return Some(Hit {
                    releases: hits,
                    key: HashKey::Md5,
                });
            }
        }
        if let (Some(crc), Some(size)) = (crc32, size) {
            if let Some(hits) = self.by_crc_size.get(&(crc, size)) {
                return Some(Hit {
                    releases: hits,
                    key: HashKey::Crc32Size,
                });
            }
        }
        None
    }

    pub fn dat(&self) -> &'a Dat {
        self.dat
    }

    /// Releases indexed with no payload hash — reported, never silently dropped.
    pub fn unindexed_releases(&self) -> impl Iterator<Item = &Release> {
        self.dat.releases.iter().filter(|r| r.payload().is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp(name: &str, size: u64, sha1: &str, crc: u32, md5: &str) -> Component {
        Component {
            name: name.into(),
            role: ComponentRole::Data,
            size: Some(size),
            crc32: Some(crc),
            md5: Some(md5.into()),
            sha1: Some(sha1.into()),
            header: None,
            merged: None,
        }
    }

    fn fixture() -> Dat {
        let mut dat = Dat::new(DatSet::unknown(DatGroup::NoIntro));
        dat.set.name = "Nintendo - Super Nintendo Entertainment System".into();
        dat.set.version = Some("20240317-070131".into());
        for (name, parent, sha) in [
            ("Super Metroid (USA, Europe)", None, "a1"),
            (
                "Super Metroid (Japan)",
                Some("Super Metroid (USA, Europe)"),
                "a2",
            ),
            ("Super Metroid (USA) [b]", None, "a3"),
        ] {
            dat.releases.push(Release {
                id: ReleaseId(dat.releases.len() as u32),
                name: name.into(),
                parsed: None,
                components: vec![comp("Super Metroid.sfc", 1_000_000, sha, 0xABCD_1234, "m1")],
                parent_name: parent.map(Into::into),
                comment: None,
            });
        }
        // A nodump-style entry: no hashes at all.
        dat.releases.push(Release {
            id: ReleaseId(dat.releases.len() as u32),
            name: "Some Unreleased Game".into(),
            parsed: None,
            components: vec![Component {
                name: "unknown.bin".into(),
                size: None,
                crc32: None,
                md5: None,
                sha1: None,
                role: ComponentRole::Data,
                header: None,
                merged: None,
            }],
            parent_name: None,
            comment: None,
        });
        dat
    }

    #[test]
    fn revision_key_distinguishes_versions() {
        let dat = fixture();
        assert_eq!(
            dat.set.revision_key(),
            "nointro:Nintendo - Super Nintendo Entertainment System:20240317-070131"
        );
    }

    #[test]
    fn lookup_precedence_is_sha1_then_md5_then_crc_size() {
        let dat = fixture();
        let idx = HashIndex::build(&dat);

        // sha1 present: wins even though md5/crc are also available.
        let hit = idx
            .lookup(Some("a2"), Some("m1"), Some(0xABCD_1234), Some(1_000_000))
            .unwrap();
        assert_eq!(hit.key, HashKey::Sha1);
        assert_eq!(
            dat.release(hit.releases[0]).unwrap().name,
            "Super Metroid (Japan)"
        );

        // No sha1: md5 matches all three releases that share it.
        let hit = idx.lookup(None, Some("m1"), None, None).unwrap();
        assert_eq!(hit.key, HashKey::Md5);
        assert_eq!(hit.releases.len(), 3);

        // Only crc+size: still resolves.
        let hit = idx
            .lookup(None, None, Some(0xABCD_1234), Some(1_000_000))
            .unwrap();
        assert_eq!(hit.key, HashKey::Crc32Size);
        assert_eq!(hit.releases.len(), 3);

        assert!(idx.lookup(None, None, None, None).is_none());
        assert!(idx.lookup(Some("nope"), None, None, None).is_none());
    }

    #[test]
    fn crc_without_size_is_not_a_key() {
        // A DAT with crc but no size must not produce a matchable component:
        // a bare crc32 collides far too often to be an identity.
        let mut dat = fixture();
        dat.releases[0].components[0].size = None;
        let mut trimmed = dat.clone();
        trimmed.releases.truncate(1);
        let idx = HashIndex::build(&trimmed);
        assert!(idx.lookup(None, None, Some(0xABCD_1234), None).is_none());
        assert_eq!(idx.unindexed_releases().count(), 0);
    }

    #[test]
    fn parent_links_resolve_by_name_and_skip_broken_ones() {
        let dat = fixture();
        let links = dat.parent_links();
        assert_eq!(links, vec![(ReleaseId(1), ReleaseId(0))]);

        let mut broken = fixture();
        broken.releases[1].parent_name = Some("Game That Is Not Here".into());
        assert!(broken.parent_links().is_empty());
    }

    #[test]
    fn nodump_entries_are_counted_not_dropped() {
        let dat = fixture();
        assert_eq!(dat.unhashable_count(), 1);
        let idx = HashIndex::build(&dat);
        assert_eq!(idx.unindexed_releases().count(), 1);
    }
}
#[cfg(test)]
mod disc_tests {
    use super::*;

    /// A Redump-style disc set: cue + tracks, every component hashed.
    fn disc_set() -> Release {
        let comp = |name: &str, role: ComponentRole| Component {
            name: name.into(),
            role,
            size: Some(1),
            crc32: Some(7),
            md5: None,
            sha1: Some(format!("sha-{name}")),
            header: None,
            merged: None,
        };
        Release {
            id: ReleaseId(0),
            name: "Some Game (Japan) (Disc 1)".into(),
            parsed: None,
            components: vec![
                comp("Some Game.cue", ComponentRole::Cue),
                comp("Some Game (Track 01).bin", ComponentRole::Track),
                comp("Some Game (Track 02).bin", ComponentRole::Track),
            ],
            parent_name: None,
            comment: None,
        }
    }

    #[test]
    fn every_hashed_component_is_indexed_including_cues_and_tracks() {
        let mut dat = Dat::new(DatSet::unknown(DatGroup::Redump));
        dat.releases.push(disc_set());
        let idx = HashIndex::build(&dat);
        for want in ["sha-Some Game.cue", "sha-Some Game (Track 01).bin"] {
            let hit = idx
                .lookup(Some(want), None, None, None)
                .expect("cue/track hashes must be indexed");
            assert_eq!(hit.releases.len(), 1);
        }
        assert_eq!(dat.unhashable_count(), 0);
    }

    #[test]
    fn disc_release_reports_its_cue_sheet_as_payload() {
        let r = disc_set();
        assert_eq!(r.payload().unwrap().role, ComponentRole::Cue);
        assert!(r.is_multifile());
    }

    #[test]
    fn a_release_without_any_hash_has_no_payload() {
        let mut r = disc_set();
        for c in &mut r.components {
            c.sha1 = None;
            c.crc32 = None;
        }
        assert!(r.payload().is_none());
    }
}
