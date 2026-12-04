//! Command implementations. Pure dispatch into library crates.
//!
//! Nothing here decides *what* a file is or *what to do* with it: discovery is
//! [`crm_fs`], identification is [`crm_identify`], and classification is
//! [`crm_core::matching`]. The CLI's job ends at aggregation and rendering.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use crm_core::dat::{Dat, DatGroup, HashIndex, ReleaseId};
use crm_core::matching::{missing_releases, verdict_release, Classification, FileHashes, Matcher, Tier};
use crm_core::verdict::Verdict;

/// `crm dat info`: parse a DAT and report what the matching stage would see.
pub fn dat_info(path: &Path, group: &str, examples: usize) -> anyhow::Result<()> {
    let file = std::fs::File::open(path)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let mut dat = crm_dat::load(file, group_of(group))?;
    // Annotation is a separate, repeatable pass over the parsed DAT.
    crm_dat::annotate(&mut dat);

    let idx = HashIndex::build(&dat);
    let indexed = dat.releases.len().saturating_sub(idx.unindexed_releases().count());
    let clones = dat.parent_links().len();
    let multifile = dat.releases.iter().filter(|r| r.is_multifile()).count();

    println!("{}", path.display());
    println!("  group      {}", dat.set.group);
    println!("  name       {}", dat.set.name);
    println!(
        "  version    {}",
        dat.set.version.as_deref().unwrap_or("(none)")
    );
    if let Some(a) = &dat.set.author {
        println!("  author     {a}");
    }
    println!("  revision   {}", dat.set.revision_key());
    println!("  releases   {}", dat.releases.len());
    println!("  indexed    {indexed} (matchable by hash)");
    if let Some(rest) = dat.releases.len().checked_sub(indexed) {
        if rest > 0 {
            println!("  unhashable {rest} (nodump-style; reported, never dropped)");
        }
    }
    println!("  parent links {clones}");
    println!("  multi-file   {multifile}");

    // Name-parse coverage: how much of the DAT the naming pass understood.
    let titled = dat.releases.iter().filter(|r| r.parsed.as_ref().is_some_and(|p| !p.title.is_empty())).count();
    let regional = dat.releases.iter().filter(|r| r.parsed.as_ref().is_some_and(|p| !p.regions.is_empty())).count();
    let bad = dat.releases.iter().filter(|r| r.parsed.as_ref().is_some_and(|p| p.bad_dump)).count();
    println!("  named        {titled} (titles parsed)");
    println!("  with region  {regional}");
    if bad > 0 {
        println!("  bad dumps    {bad}");
    }

    // A few examples so a human can eyeball that both the parse and the name
    // interpretation are sane.
    for r in dat.releases.iter().take(examples) {
        let names: Vec<&str> = r.components.iter().map(|c| c.name.as_str()).collect();
        println!("    - {} [{}]", r.name, names.join(", "));
        if let Some(p) = &r.parsed {
            println!("        title={:?} regions={:?} devstatus={:?} disc={:?} bad={} bios={}", p.title, p.regions, p.devstatus, p.disc, p.bad_dump, p.bios);
            if !p.additional.is_empty() {
                println!("        kept as-is: {:?}", p.additional);
            }
        }
    }
    Ok(())
}

/// `crm scan`: classify a directory against one or two DATs. Read-only.
pub fn scan(
    path: &Path,
    dat_path: &Path,
    group: &str,
    legacy_dat: Option<(&Path, &str)>,
    jobs: usize,
    view: View,
    csv: Option<&Path>,
) -> anyhow::Result<()> {
    let primary = load_dat(dat_path, group)?;
    let legacy = match legacy_dat {
        Some((p, g)) => Some(load_dat(p, g)?),
        None => None,
    };
    let matcher = Matcher::new(Some(&primary), legacy.as_ref());

    let collected = crm_identify::collect(path, &crm_identify::Options { jobs })?;

    let mut rows: Vec<Row> = Vec::with_capacity(collected.identified.len());
    // `ReleaseId` is an index *into one DAT*, so have/missing must only be fed by
    // primary-tier hits. Feeding it legacy ids silently marks unrelated primary
    // releases as "have" — seen on a real 5k-file GoodTools set: 0 primary
    // matches reported as 949 "have".
    let mut matched: HashSet<ReleaseId> = HashSet::new();
    for f in &collected.identified {
        let hashes = FileHashes::new(f.size, f.hashes.crc32, f.hashes.md5.clone(), f.hashes.sha1.clone());
        let c = matcher.classify(&hashes);
        let hit = verdict_release(&c.verdict);
        if c.tier == Some(Tier::Primary) {
            matched.extend(hit);
        }
        // Resolve the name from the DAT that actually matched: a legacy hit is
        // a GoodTools release name, not a No-Intro one.
        let release = hit.and_then(|id| tier_dat(&matcher, &c).and_then(|d| d.release(id))).map(|r| r.name.clone());
        rows.push(Row { path: f.path.clone(), size: f.size, classification: c, release });
    }

    render(path, &primary, &collected, &rows, &matcher, &matched, &view)?;
    if let Some(csv) = csv {
        write_csv(csv, &rows)?;
    }
    Ok(())
}

/// Which optional listings the user asked for (and how long they may be).
#[derive(Debug, Clone, Copy, Default)]
pub struct View {
    pub list_missing: bool,
    pub list_unknown: bool,
    pub limit: usize,
}

/// One scanned file and what matching made of it.
struct Row {
    path: PathBuf,
    size: u64,
    classification: Classification,
    /// Name of the matched release, resolved against the matching DAT.
    release: Option<String>,
}

/// The DAT a verdict came from — needed to resolve release names and metadata.
fn tier_dat<'a>(matcher: &'a Matcher<'a>, c: &Classification) -> Option<&'a Dat> {
    match c.tier {
        Some(Tier::Primary) => matcher.primary(),
        Some(Tier::Legacy) => matcher.legacy(),
        None => None,
    }
}

fn render(
    root: &Path,
    primary: &Dat,
    collected: &crm_identify::Collected,
    rows: &[Row],
    matcher: &Matcher<'_>,
    matched: &HashSet<ReleaseId>,
    view: &View,
) -> anyhow::Result<()> {
    let tier_of = |r: &Row| r.classification.tier;
    let primary_hits = rows.iter().filter(|r| tier_of(r) == Some(Tier::Primary)).count();
    let legacy_hits = rows.iter().filter(|r| tier_of(r) == Some(Tier::Legacy)).count();
    let bad_dumps = rows.iter().filter(|r| matches!(r.classification.verdict, Verdict::BadDump { .. })).count();
    let unknown = rows.iter().filter(|r| r.classification.tier.is_none()).count();

    println!("scan {}", root.display());
    println!("  primary    {}", describe(matcher.primary().unwrap_or(primary)));
    match matcher.legacy() {
        Some(d) => println!("  legacy     {}", describe(d)),
        None => println!("  legacy     (none)"),
    }

    println!("  files      {} hashed, {} archive(s) deferred, {} unreadable",
        rows.len(),
        collected.deferred.len(),
        collected.errors.len());
    println!("    matched     {primary_hits} primary, {legacy_hits} legacy-only");
    if primary_hits + legacy_hits < rows.len() {
        println!("    unmatched   {}", rows.len() - primary_hits - legacy_hits);
    }
    if bad_dumps > 0 {
        println!("    bad dumps   {bad_dumps}");
    }
    println!("    unknown     {unknown} (reported, never an error)");
    if !collected.deferred.is_empty() {
        println!("    archives    deferred until archive support lands");
    }

    // Have/missing for the primary DAT: the accounting that actually matters.
    let matchable = primary.releases.len().saturating_sub(primary.unhashable_count());
    let have = primary.releases.iter().filter(|r| matched.contains(&r.id)).count();
    let missing = missing_releases(primary, matched);
    println!("  releases   {} ({} matchable)", primary.releases.len(), matchable);
    println!("    have        {have}");
    println!("    missing     {}", missing.len());

    for d in &collected.walk_errors {
        eprintln!("crm: cannot read {}: {}", d.path.display(), d.reason);
    }
    for p in &collected.errors {
        eprintln!("crm: cannot hash {}", p.display());
    }

    if view.list_missing && !missing.is_empty() {
        println!("\nmissing (up to {} of {})", view.limit, missing.len());
        for r in missing.iter().take(view.limit) {
            println!("  - {}", r.name);
        }
    }
    if view.list_unknown {
        let unknown_rows: Vec<&Row> = rows.iter().filter(|r| r.classification.tier.is_none()).collect();
        if !unknown_rows.is_empty() {
            println!("\nunknown (up to {} of {})", view.limit, unknown_rows.len());
            for r in unknown_rows.iter().take(view.limit) {
                println!("  - {} ({} bytes)", r.path.display(), r.size);
            }
        }
    }
    Ok(())
}

fn describe(dat: &Dat) -> String {
    format!("{} [{}] {}", dat.set.name, dat.set.group, dat.set.version.as_deref().unwrap_or("?"))
}

fn write_csv(path: &Path, rows: &[Row]) -> anyhow::Result<()> {
    let mut w = std::io::BufWriter::new(
        std::fs::File::create(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?,
    );
    writeln!(w, "path,size,verdict,tier,release")?;
    for r in rows {
        let release = r.release.as_deref().unwrap_or_default();
        let tier = match r.classification.tier {
            Some(Tier::Primary) => "primary",
            Some(Tier::Legacy) => "legacy",
            None => "",
        };
        let verdict = match &r.classification.verdict {
            Verdict::Have { .. } => "have",
            Verdict::GoodtoolsOnly { .. } => "goodtools_only",
            Verdict::BadDump { .. } => "bad_dump",
            Verdict::Unknown => "unknown",
            other => return Err(anyhow::anyhow!("unhandled verdict {other:?} in scan report")),
        };
        writeln!(
            w,
            "{},{},{},{},{}",
            csv_field(&r.path.to_string_lossy()),
            r.size,
            verdict,
            tier,
            csv_field(release)
        )?;
    }
    Ok(())
}

/// Minimal CSV quoting: paths and DAT names contain commas and quotes.
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn load_dat(path: &Path, group: &str) -> anyhow::Result<Dat> {
    let file = std::fs::File::open(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let mut dat = crm_dat::load(std::io::BufReader::new(file), group_of(group))?;
    // Bad-dump verdicts come from parsed names, so annotate before matching.
    crm_dat::annotate(&mut dat);
    Ok(dat)
}

pub(crate) fn group_of(s: &str) -> DatGroup {
    match s.to_ascii_lowercase().as_str() {
        "nointro" | "no-intro" => DatGroup::NoIntro,
        "redump" => DatGroup::Redump,
        "tosec" => DatGroup::Tosec,
        "goodtools" | "good" => DatGroup::GoodTools,
        "libretro" => DatGroup::Libretro,
        other => DatGroup::Custom(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_names_map_case_insensitively() {
        assert_eq!(group_of("NoIntro"), DatGroup::NoIntro);
        assert_eq!(group_of("good"), DatGroup::GoodTools);
        assert_eq!(group_of("mystery"), DatGroup::Custom("mystery".into()));
    }
}