//! Export engine (Milestone 6, FR-EXP-1..4): project the library out for
//! emulation use — filtered, one version per game (1G1R), into a fresh
//! directory.
//!
//! Filters run against [`ParsedName`], never raw strings, so a No-Intro
//! `(USA, Europe) (En,Fr,De)` and a GoodTools `(U)` release filter
//! identically. Selection is by configured preference order (region, then
//! language, then revision), then name — the same rules the merge feature
//! will use.
//!
//! Exports read only the system's library directory: quarantine is never
//! consulted (FR-EXP-4).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use crm_core::dat::{Dat, Release, ReleaseId};
use crm_core::matching::{verdict_release, FileHashes, Matcher, Tier};
use crm_core::naming::{Devstatus, Lang, ParsedName, Region};
use crm_identify::{Collected, Identified};

/// What an export keeps. Empty region/language lists mean "all".
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub regions: Vec<Region>,
    pub langs: Vec<Lang>,
    /// Devstatuses to drop (FR-EXP-2). Bad dumps and BIOSes are dropped
    /// unless `include_bios` / `trusted_only` say otherwise.
    pub exclude: Vec<Devstatus>,
    pub include_bios: bool,
    /// Drop only trusted dumps: `bad_dump` markers are always excluded.
    pub trusted_only: bool,
    /// Include legacy-tier (GoodTools) releases.
    pub goodtools: bool,
}

impl Filter {
    /// Does this parsed release survive the filter?
    pub fn matches(&self, parsed: &ParsedName) -> bool {
        if self.trusted_only && parsed.bad_dump {
            return false;
        }
        if !parsed.export_candidate(&self.exclude, self.include_bios) {
            return false;
        }
        if !self.regions.is_empty() && !self.regions.iter().any(|r| parsed.regions.contains(r)) {
            return false;
        }
        // Language lists are omitted by No-Intro when a release has a
        // single language, so an empty list cannot be rejected on a
        // --lang filter: only reject when the release *declares* languages
        // and none of them is wanted.
        if !self.langs.is_empty()
            && !parsed.languages.is_empty()
            && !self.langs.iter().any(|l| parsed.languages.contains(l))
        {
            return false;
        }
        true
    }
}

/// Preference order for 1G1R selection: highest priority first.
#[derive(Debug, Clone)]
pub struct Preferences {
    pub region_priority: Vec<Region>,
    pub language_priority: Vec<Lang>,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            region_priority: ["USA", "World", "Europe", "Japan"]
                .iter()
                .map(|s| Region::parse(s))
                .collect(),
            language_priority: ["en", "fr", "de", "es", "it", "ja"]
                .iter()
                .filter_map(|s| Lang::parse(s))
                .collect(),
        }
    }
}

/// Rank a release for 1G1R: (region rank, language rank, revision, name).
/// Lower is better; unranked regions/languages rank after every listed one.
fn rank(
    parsed: &ParsedName,
    prefs: &Preferences,
) -> (usize, usize, std::cmp::Reverse<u32>, String) {
    let region_rank = parsed
        .regions
        .iter()
        .filter_map(|r| prefs.region_priority.iter().position(|p| p == r))
        .min()
        .unwrap_or(usize::MAX);
    let lang_rank = parsed
        .languages
        .iter()
        .filter_map(|l| prefs.language_priority.iter().position(|p| p == l))
        .min()
        .unwrap_or(usize::MAX);
    let revision = parsed
        .revision
        .as_deref()
        .and_then(|rev| rev.split_whitespace().last())
        .and_then(|last| last.parse::<u32>().ok())
        .unwrap_or(0);
    (
        region_rank,
        lang_rank,
        std::cmp::Reverse(revision),
        parsed.title.clone(),
    )
}

/// 1G1R: pick one release from `candidates` (all versions of one game).
/// Returns `None` when the filter drops every version.
pub fn select<'a>(
    candidates: &[&'a Release],
    filter: &Filter,
    prefs: &Preferences,
) -> Option<&'a Release> {
    candidates
        .iter()
        .filter(|r| {
            r.parsed
                .as_ref()
                .is_some_and(|parsed| filter.matches(parsed))
        })
        .min_by_key(|r| {
            let parsed = r.parsed.as_ref().expect("filtered above");
            rank(parsed, prefs)
        })
        .copied()
}

/// What an export wrote (or would write, on a dry run).
#[derive(Debug, Clone, Default)]
pub struct ExportReport {
    /// Destination paths, in title order.
    pub written: Vec<PathBuf>,
    /// Titles with no version surviving the filter.
    pub skipped: Vec<String>,
}

/// Export `collected` (the system library directory, already hashed)
/// into `dest`, which must be new or empty (FR-EXP-1).
pub fn export(
    collected: &Collected,
    primary: &Dat,
    legacy: Option<&Dat>,
    filter: &Filter,
    prefs: &Preferences,
    dest: &Path,
    dry_run: bool,
) -> std::io::Result<ExportReport> {
    if dest.exists() {
        let mut entries = std::fs::read_dir(dest)?;
        if entries.next().is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("export target {} is not empty", dest.display()),
            ));
        }
    }
    if !dry_run {
        std::fs::create_dir_all(dest)?;
    }
    let matcher = Matcher::new(Some(primary), legacy);
    // Group every matched file by release, then by title (1G1R).
    let mut by_release: BTreeMap<ReleaseId, Vec<&Identified>> = BTreeMap::new();
    let mut release_of: BTreeMap<ReleaseId, &Release> = BTreeMap::new();
    for f in &collected.identified {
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
        if c.tier == Some(Tier::Legacy) && !filter.goodtools {
            continue;
        }
        let Some(release) = tier_dat(&matcher, &c).and_then(|d| d.release(id)) else {
            continue;
        };
        by_release.entry(id).or_default().push(f);
        release_of.insert(id, release);
    }

    let mut by_title: BTreeMap<String, Vec<&Release>> = BTreeMap::new();
    for release in release_of.values() {
        let title = release
            .parsed
            .as_ref()
            .map(|p| p.title.clone())
            .unwrap_or_else(|| release.name.clone());
        by_title.entry(title).or_default().push(*release);
    }

    let mut report = ExportReport::default();
    for (title, candidates) in &by_title {
        let Some(winner) = select(candidates, filter, prefs) else {
            report.skipped.push(title.clone());
            continue;
        };
        for f in by_release.get(&winner.id).into_iter().flatten() {
            let out_name = export_name(f);
            let out = dest.join(&out_name);
            report.written.push(out.clone());
            if dry_run {
                continue;
            }
            copy_file(f, &out)?;
        }
    }
    Ok(report)
}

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

/// Destination file name: the archive member's name, else the file's name.
fn export_name(f: &Identified) -> String {
    if let Some(member) = &f.member {
        return Path::new(&member.name)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| member.name.clone());
    }
    f.path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".to_string())
}

fn copy_file(f: &Identified, out: &Path) -> std::io::Result<()> {
    let mut target = File::create(out)?;
    if let Some(member) = &f.member {
        let mut buf = Vec::new();
        crm_archive::copy_member(member, &mut buf)
            .map_err(|e| std::io::Error::other(format!("{}: {e}", member.display())))?;
        target.write_all(&buf)?;
    } else {
        std::io::copy(&mut File::open(&f.path)?, &mut target)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_core::dat::{Component, ComponentRole, ReleaseId};

    fn parsed(title: &str, regions: &[&str], langs: &[&str], revision: Option<&str>) -> ParsedName {
        let mut p = ParsedName::unknown(title);
        p.regions = regions.iter().map(|r| Region::parse(r)).collect();
        p.languages = langs.iter().filter_map(|l| Lang::parse(l)).collect();
        p.revision = revision.map(str::to_string);
        p.devstatus = Devstatus::Retail;
        p
    }

    fn release(name: &str, parsed: ParsedName) -> Release {
        Release {
            id: ReleaseId(0),
            name: name.into(),
            parsed: Some(parsed),
            components: vec![Component {
                name: format!("{name}.sfc"),
                role: ComponentRole::Data,
                size: Some(3),
                crc32: Some(1),
                md5: None,
                sha1: None,
                header: None,
                merged: None,
            }],
            parent_name: None,
            comment: None,
        }
    }

    #[test]
    fn region_filter_and_priority_pick_one() {
        let usa = release("Game (USA) (En)", parsed("Game", &["USA"], &["en"], None));
        let europe = release(
            "Game (Europe) (En,Fr,De)",
            parsed("Game", &["Europe"], &["en", "fr", "de"], None),
        );
        let filter = Filter {
            regions: vec![Region::Usa],
            ..Filter::default()
        };
        assert_eq!(
            select(&[&usa, &europe], &filter, &Preferences::default()).map(|r| r.name.as_str()),
            Some("Game (USA) (En)")
        );
    }

    #[test]
    fn priority_beats_input_order() {
        let europe = release(
            "Game (Europe) (En)",
            parsed("Game", &["Europe"], &["en"], None),
        );
        let usa = release("Game (USA) (En)", parsed("Game", &["USA"], &["en"], None));
        let filter = Filter::default();
        assert_eq!(
            select(&[&europe, &usa], &filter, &Preferences::default()).map(|r| r.name.as_str()),
            Some("Game (USA) (En)")
        );
    }

    #[test]
    fn revision_breaks_ties() {
        let rev1 = release(
            "Game (USA) (Rev 1)",
            parsed("Game", &["USA"], &["en"], Some("Rev 1")),
        );
        let rev2 = release(
            "Game (USA) (Rev 2)",
            parsed("Game", &["USA"], &["en"], Some("Rev 2")),
        );
        let filter = Filter::default();
        assert_eq!(
            select(&[&rev1, &rev2], &filter, &Preferences::default()).map(|r| r.name.as_str()),
            Some("Game (USA) (Rev 2)")
        );
    }

    #[test]
    fn proto_excluded_by_default_exclude() {
        let mut p = parsed("Game", &["USA"], &["en"], None);
        p.devstatus = Devstatus::Proto;
        let proto = release("Game (USA) (Proto)", p);
        let filter = Filter {
            exclude: vec![Devstatus::Proto, Devstatus::Beta],
            ..Filter::default()
        };
        assert!(select(&[&proto], &filter, &Preferences::default()).is_none());
    }

    #[test]
    fn empty_language_list_survives_lang_filter() {
        // No-Intro omits the language field for single-language releases.
        let r = release("Game (USA)", parsed("Game", &["USA"], &[], None));
        let filter = Filter {
            langs: vec![Lang::parse("en").unwrap()],
            ..Filter::default()
        };
        assert!(select(&[&r], &filter, &Preferences::default()).is_some());
    }
}
