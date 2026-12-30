//! Command implementations. Pure dispatch into library crates.
//!
//! Nothing here decides *what* a file is or *what to do* with it: discovery is
//! [`crm_fs`], identification is [`crm_identify`], and classification is
//! [`crm_core::matching`]. The CLI's job ends at aggregation and rendering.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use crm_core::config::{Config, SourceMode};
use crm_core::dat::{Dat, DatGroup, HashIndex, ReleaseId};
use crm_core::matching::{
    missing_releases, verdict_release, Classification, FileHashes, Matcher, Tier,
};
use crm_core::plan::{Layout, SkipReason, Step};
use crm_core::verdict::Verdict;

/// `crm dat info`: parse a DAT and report what the matching stage would see.
pub fn dat_info(path: &Path, group: &str, examples: usize) -> anyhow::Result<()> {
    let file = std::fs::File::open(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let mut dat = crm_dat::load(file, group_of(group))?;
    // Annotation is a separate, repeatable pass over the parsed DAT.
    crm_dat::annotate(&mut dat);

    let idx = HashIndex::build(&dat);
    let indexed = dat
        .releases
        .len()
        .saturating_sub(idx.unindexed_releases().count());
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
    let titled = dat
        .releases
        .iter()
        .filter(|r| r.parsed.as_ref().is_some_and(|p| !p.title.is_empty()))
        .count();
    let regional = dat
        .releases
        .iter()
        .filter(|r| r.parsed.as_ref().is_some_and(|p| !p.regions.is_empty()))
        .count();
    let bad = dat
        .releases
        .iter()
        .filter(|r| r.parsed.as_ref().is_some_and(|p| p.bad_dump))
        .count();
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
            println!(
                "        title={:?} regions={:?} devstatus={:?} disc={:?} bad={} bios={}",
                p.title, p.regions, p.devstatus, p.disc, p.bad_dump, p.bios
            );
            if !p.additional.is_empty() {
                println!("        kept as-is: {:?}", p.additional);
            }
        }
    }
    Ok(())
}

/// `crm sources`: list every source the config knows about — input
/// directories, per-system DAT groups, DAT files on disk, and image /
/// metadata providers. Read-only: the config is loaded and validated, but
/// nothing is fetched, hashed, or written.
///
/// The config path resolves as: `--config`, else `<collection>/config.toml`
/// when `--collection` is given, else `./config.toml`.
pub fn sources(config: Option<&Path>, collection: Option<&Path>) -> anyhow::Result<()> {
    let config_path = resolve_config_path(config, collection);
    let cfg = Config::load(&config_path)?;

    println!("sources (from {})", config_path.display());
    println!("  library   {}", cfg.general.library.display());

    println!("\ninput sources");
    for src in &cfg.sources {
        let mut line = format!("  {}  mode={}", src.path.display(), mode_name(src.mode));
        if !src.systems.is_empty() {
            line.push_str(&format!("  systems=[{}]", src.systems.join(", ")));
        }
        if let Some(strict) = &src.strict_dat {
            line.push_str(&format!("  strict_dat={strict}"));
        }
        println!("{line}");
    }

    println!("\ndat sources");
    if cfg.systems.is_empty() {
        println!("  (none configured)");
    }
    for (id, sys) in &cfg.systems {
        let mut parts = Vec::new();
        if let Some(p) = &sys.primary {
            parts.push(format!(
                "primary={}{}",
                p.group,
                dat_suffix(p.dat.as_deref())
            ));
        }
        if let Some(l) = &sys.legacy {
            parts.push(format!(
                "legacy={}{}",
                l.group,
                if l.enabled { "" } else { "(disabled)" }
            ));
        }
        println!("  {id}  {}", parts.join(" "));
    }

    // DAT files on disk next to the config. The format is sniffed from the
    // first bytes; the group is deliberately not guessed — it is declared
    // by the user (see `crm dat info --group`).
    let dats_dir = config_path
        .parent()
        .map(|d| d.join("dats"))
        .unwrap_or_else(|| PathBuf::from("dats"));
    println!("\ndat files ({})", dats_dir.display());
    match std::fs::read_dir(&dats_dir) {
        Ok(entries) => {
            let mut files: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file())
                .collect();
            files.sort();
            if files.is_empty() {
                println!("  (no DAT files)");
            }
            for file in files {
                let size = std::fs::metadata(&file)
                    .map(|m| m.len())
                    .unwrap_or_default();
                println!(
                    "  {}  {size} bytes, {}",
                    file.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    sniff_format(&file)
                );
            }
        }
        Err(_) => println!("  (no dats/ directory next to the config)"),
    }

    println!("\nimage & metadata providers");
    for provider in &cfg.art.providers {
        println!("  {provider}");
    }
    Ok(())
}

fn mode_name(mode: SourceMode) -> &'static str {
    match mode {
        SourceMode::Copy => "copy",
        SourceMode::Move => "move",
    }
}

fn dat_suffix(dat: Option<&str>) -> String {
    match dat {
        Some(d) => format!(":{d}"),
        None => String::new(),
    }
}

/// Sniff a DAT's format from its first bytes (enough for the XML prolog /
/// `<datafile` and the CLRMamePro header). "unknown" rather than a guess.
fn sniff_format(path: &Path) -> &'static str {
    use std::io::Read;
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return "unknown",
    };
    let mut head = vec![0u8; 8192];
    let n = file.read(&mut head).unwrap_or(0);
    match crm_dat::sniff::Format::of(&head[..n]) {
        crm_dat::sniff::Format::LogiqxXml => "logiqx-xml",
        crm_dat::sniff::Format::CmproText => "cmpro",
        crm_dat::sniff::Format::Rdb => "rdb",
        crm_dat::sniff::Format::Unknown => "unknown",
    }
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
        let hashes = FileHashes::new(
            f.size,
            f.hashes.crc32,
            f.hashes.md5.clone(),
            f.hashes.sha1.clone(),
        );
        let c = matcher.classify(&hashes);
        let hit = verdict_release(&c.verdict);
        if c.tier == Some(Tier::Primary) {
            matched.extend(hit);
        }
        // Resolve the name from the DAT that actually matched: a legacy hit is
        // a GoodTools release name, not a No-Intro one.
        let release = hit
            .and_then(|id| tier_dat(&matcher, &c).and_then(|d| d.release(id)))
            .map(|r| r.name.clone());
        rows.push(Row {
            path: f.path.clone(),
            size: f.size,
            classification: c,
            release,
        });
    }

    render(path, &primary, &collected, &rows, &matcher, &matched, &view)?;
    if let Some(csv) = csv {
        write_csv(csv, &rows)?;
    }
    Ok(())
}

/// `crm verify`: re-hash the library's system directory and re-match it
/// against the system's DATs. Read-only — reports ok / legacy-only /
/// mismatched / unknown / missing and fails (non-zero) on anything but a
/// clean report. DATs resolve exactly as `scan`/`import` do, via
/// [`resolve_dats`].
///
/// `strict` refuses legacy-only files too: every file must match the
/// primary DAT.
#[allow(clippy::too_many_arguments)]
pub fn verify(
    dat: &Path,
    group: &str,
    legacy_dat: Option<(&Path, &str)>,
    system: &str,
    library: &Path,
    strict: bool,
    jobs: usize,
) -> anyhow::Result<()> {
    let primary = load_dat(dat, group)?;
    let legacy = match legacy_dat {
        Some((p, g)) => Some(load_dat(p, g)?),
        None => None,
    };
    let layout = Layout::new(library, system);
    let system_dir = layout.system_dir();
    if !system_dir.is_dir() {
        return Err(anyhow::anyhow!(
            "no library directory for system {system:?}: {} (import first?)",
            system_dir.display()
        ));
    }
    let collected = crm_identify::collect(&system_dir, &crm_identify::Options { jobs })?;
    let mut report = crm_store::verify::verify(&collected.identified, &primary, legacy.as_ref());
    report.errors = collected.errors;
    for d in &collected.walk_errors {
        eprintln!("crm: cannot read {}: {}", d.path.display(), d.reason);
    }

    println!(
        "verify {}/{} against {}",
        library.display(),
        system,
        dat.display()
    );
    println!("  ok          {}", report.ok);
    if legacy.is_some() {
        println!("  legacy-only {}", report.legacy_only);
    }
    println!("  mismatched  {}", report.mismatched.len());
    println!("  unknown     {}", report.unknown.len());
    println!("  missing     {}", report.missing.len());
    for m in &report.mismatched {
        println!("  ! {} (named {})", m.path.display(), m.claimed);
    }
    for path in &report.unknown {
        println!("  ? {}", path.display());
    }
    for release in &report.missing {
        println!("  - missing: {}", release.name);
    }
    for path in &report.errors {
        println!("  ! cannot hash {}", path.display());
    }
    let clean = report.is_clean() && (!strict || report.legacy_only == 0);
    if clean {
        println!("  clean");
        Ok(())
    } else {
        Err(anyhow::anyhow!("verify found problems"))
    }
}

/// `crm export`: project the system's library into a fresh directory,
/// filtered and one version per game. DATs resolve exactly as `scan` /
/// `import` / `verify` do, via [`resolve_dats`]; the library comes from
/// `--library` or the config. Export reads only the system directory —
/// never quarantine (FR-EXP-4).
#[allow(clippy::too_many_arguments)]
pub fn export(
    dat: &Path,
    group: &str,
    legacy_dat: Option<(&Path, &str)>,
    system: &str,
    library: &Path,
    dest: &Path,
    filter: crm_store::export::Filter,
    prefs: crm_store::export::Preferences,
    dry_run: bool,
    jobs: usize,
) -> anyhow::Result<()> {
    let primary = load_dat(dat, group)?;
    let legacy = match legacy_dat {
        Some((p, g)) => Some(load_dat(p, g)?),
        None => None,
    };
    let layout = Layout::new(library, system);
    let system_dir = layout.system_dir();
    if !system_dir.is_dir() {
        return Err(anyhow::anyhow!(
            "no library directory for system {system:?}: {} (import first?)",
            system_dir.display()
        ));
    }
    let collected = crm_identify::collect(&system_dir, &crm_identify::Options { jobs })?;
    let report = crm_store::export::export(
        &collected,
        &primary,
        legacy.as_ref(),
        &filter,
        &prefs,
        dest,
        dry_run,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!(
        "export {}/{} -> {}",
        library.display(),
        system,
        dest.display()
    );
    for path in &report.written {
        println!("  {}", path.display());
    }
    for title in &report.skipped {
        println!("  skipped (no version matches): {title}");
    }
    println!(
        "  {} file(s){}",
        report.written.len(),
        if dry_run { " (dry run)" } else { "" }
    );
    Ok(())
}

/// `crm merge`: repack multi-version titles in the system's library
/// directory into one `<title>.zip` each (FR-LIB-3). Containers are
/// re-hashed before originals are released into quarantine (never
/// deleted). DATs resolve exactly as `scan`/`import`/`verify` do.
#[allow(clippy::too_many_arguments)]
pub fn merge(
    dat: &Path,
    group: &str,
    legacy_dat: Option<(&Path, &str)>,
    system: &str,
    library: &Path,
    dry_run: bool,
    jobs: usize,
) -> anyhow::Result<()> {
    let primary = load_dat(dat, group)?;
    let legacy = match legacy_dat {
        Some((p, g)) => Some(load_dat(p, g)?),
        None => None,
    };
    let layout = Layout::new(library, system);
    let system_dir = layout.system_dir();
    if !system_dir.is_dir() {
        return Err(anyhow::anyhow!(
            "no library directory for system {system:?}: {} (import first?)",
            system_dir.display()
        ));
    }
    let collected = crm_identify::collect(&system_dir, &crm_identify::Options { jobs })?;
    let report =
        crm_store::merge::merge_system(&collected, &primary, legacy.as_ref(), library, dry_run)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!("merge {}/{} (merge = true)", library.display(), system);
    for path in &report.merged {
        println!("  merged -> {}", path.display());
    }
    for path in &report.quarantined {
        println!("  quarantined {}", path.display());
    }
    println!(
        "  {} container(s), {} singleton file(s) left loose{}",
        report.merged.len(),
        report.singletons,
        if dry_run { " (dry run)" } else { "" }
    );
    Ok(())
}

/// `crm convert`: convert one disk image to CHD (chdman) or RVZ
/// (dolphin-tool). Tool locations come from `--chdman`/`--dolphin-tool`,
/// else `[convert]` in the config, else PATH. The conversion runs in the
/// scratch dir and is verified before it is renamed into place; the
/// source is left untouched (releasing it is import's quarantine job).
#[allow(clippy::too_many_arguments)]
pub fn convert(
    source: &Path,
    dest: &Path,
    target: crm_convert::Target,
    kind: Option<crm_convert::ChdKind>,
    tool_override: Option<&Path>,
    config: Option<&Path>,
    collection: Option<&Path>,
    scratch: Option<&Path>,
) -> anyhow::Result<()> {
    let configured = match config_or_none(config, collection)? {
        Some((cfg, _)) => match target {
            crm_convert::Target::Chd => cfg.convert.chdman,
            crm_convert::Target::Rvz => cfg.convert.dolphin_tool,
        },
        None => None,
    };
    let tool = crm_convert::find_tool(target.tool_name(), tool_override.or(configured.as_deref()))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{} not found (looked in the configured path, then PATH) — install it or set [convert] in the config",
                target.tool_name()
            )
        })?;
    let scratch = scratch
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let out = crm_convert::convert(
        source,
        dest,
        target,
        kind.unwrap_or_else(|| crm_convert::ChdKind::for_path(source)),
        &tool,
        &scratch,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!(
        "converted {} -> {} (via {})",
        source.display(),
        out.display(),
        tool.path.display()
    );
    Ok(())
}

/// `crm art fetch`: artwork for a DAT's entries from libretro-thumbnails.
/// Entry names drive the lookup; files land in
/// `<library>/<system>/artwork/{box,logo,screenshot,title}/`.
pub fn art_fetch(
    system: &str,
    dat: &Path,
    group: &str,
    kinds: &[String],
    library: Option<&Path>,
) -> anyhow::Result<()> {
    let kinds: Vec<crm_providers::art::ArtKind> = if kinds.is_empty() {
        crm_providers::art::ArtKind::all().to_vec()
    } else {
        kinds
            .iter()
            .map(|k| {
                crm_providers::art::ArtKind::parse(k).ok_or_else(|| {
                    anyhow::anyhow!("unknown --kind {k:?} (box, logo, screenshot, title)")
                })
            })
            .collect::<Result<_, _>>()?
    };
    let file = std::fs::File::open(dat).map_err(|e| anyhow::anyhow!("{}: {e}", dat.display()))?;
    let parsed = crm_dat::load(file, group_of(group))
        .map_err(|e| anyhow::anyhow!("{}: {e}", dat.display()))?;
    let names: Vec<String> = parsed.releases.iter().map(|r| r.name.clone()).collect();
    let slug: String = system
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let art_dir = library
        .unwrap_or_else(|| Path::new("."))
        .join(&slug)
        .join("artwork");
    let repo = crm_providers::art::repo_for(system);
    let report = crm_providers::art::fetch_art(&repo, &names, &kinds, &art_dir)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!(
        "{repo}: {} fetched, {} cached, {} missing ({} entries)",
        report.fetched.len(),
        report.cached.len(),
        report.missing.len(),
        names.len()
    );
    Ok(())
}

/// `crm dat update`: fetch a DAT from Redump or the libretro-database
/// mirror and install it in the dats directory (docs/03 §9). The fetched
/// DAT is parsed before install; a stale one is refused and the previous
/// file is kept as `*.dat.old`.
pub fn dat_update(
    redump: Option<String>,
    libretro: Option<String>,
    dat_dir: Option<&Path>,
    config: Option<&Path>,
    collection: Option<&Path>,
) -> anyhow::Result<()> {
    let source = match (redump, libretro) {
        (Some(code), None) => crm_providers::Source::Redump { code },
        (None, Some(official_name)) => crm_providers::Source::Libretro { official_name },
        _ => {
            return Err(anyhow::anyhow!(
                "pass exactly one of --redump <code> or --libretro <official system name>"
            ));
        }
    };
    let dat_dir = match dat_dir {
        Some(dir) => dir.to_path_buf(),
        None => match config_or_none(config, collection)? {
            Some((_, config_dir)) => config_dir.join("dats"),
            None => {
                return Err(anyhow::anyhow!(
                    "--dat-dir is required (or pass --config/--collection) for crm dat update"
                ));
            }
        },
    };
    let scratch = std::env::temp_dir().join("crm-dat-update");
    let report =
        crm_providers::fetch(&source, &dat_dir, &scratch).map_err(|e| anyhow::anyhow!("{e}"))?;
    println!(
        "installed {} ({} releases{})",
        report.installed.display(),
        report.releases,
        report
            .version
            .as_deref()
            .map(|v| format!(", version {v}"))
            .unwrap_or_default()
    );
    if let Some(previous) = &report.previous {
        println!("  previous kept as {}", previous.display());
    }
    Ok(())
}

/// Parse `--mode`: `copy` (the default) or `move`. Anything else is a loud
/// error rather than a silent fallthrough to copy.
pub fn parse_mode(s: &str) -> anyhow::Result<SourceMode> {
    match s.to_ascii_lowercase().as_str() {
        "copy" => Ok(SourceMode::Copy),
        "move" => Ok(SourceMode::Move),
        other => Err(anyhow::anyhow!(
            "unknown --mode {other:?}: expected `copy` or `move`"
        )),
    }
}

/// `crm import`: survey a source, render a plan, and — unless `--dry-run` —
/// execute it through the journaled executor. Copy is the default; `--mode
/// move` releases sources into quarantine only after verification, and always
/// requires `--yes` (docs/01 SR-2/SR-3).
// One parameter per clap field, mirroring the Scan dispatch; grouping them
// into a struct would only move the plumbing, not remove it.
#[allow(clippy::too_many_arguments)]
pub fn import(
    path: &Path,
    dat_path: &Path,
    group: &str,
    legacy_dat: Option<(&Path, &str)>,
    system: &str,
    library: &Path,
    mode: SourceMode,
    dry_run: bool,
    yes: bool,
    jobs: usize,
    post: &crm_fs::execute::PostProcess,
) -> anyhow::Result<()> {
    let primary = load_dat(dat_path, group)?;
    let legacy = match legacy_dat {
        Some((p, g)) => Some(load_dat(p, g)?),
        None => None,
    };
    let matcher = Matcher::new(Some(&primary), legacy.as_ref());

    let inventory = crm_identify::survey::run(path, &matcher, &crm_identify::Options { jobs })?;
    let layout = Layout::new(library, system);
    let system_dir = layout.system_dir();
    // Creating the system directory is a write, so a dry run skips it; the
    // plan then confines destinations lexically (see plan::is_inside).
    if !dry_run {
        crm_fs::prepare::check_system_dir(&system_dir)?;
    }
    // Canonicalize once the library exists: `is_inside` compares against the
    // canonicalized root, so destinations built from a relative `--library`
    // would otherwise be refused as "escaping" (and the journal/executor
    // would record two different spellings of the same paths).
    let layout = crm_fs::prepare::absolute(&layout);
    let system_dir = layout.system_dir();
    let plan = crm_fs::prepare::build(&layout, &system_dir, mode, &inventory.candidates)?;

    let writes = plan.count_writes();
    let bytes: u64 = plan.writes().map(|(_, _, expect, _, _)| expect.size).sum();
    let releasing = plan
        .writes()
        .filter(|(_, _, _, release, _)| *release)
        .count();
    println!(
        "import {} -> {}/{}",
        path.display(),
        library.display(),
        system
    );
    println!(
        "  mode      {}",
        if mode == SourceMode::Move {
            "move"
        } else {
            "copy"
        }
    );
    println!(
        "  plan      {writes} to write ({bytes} bytes), {} skipped",
        plan.count_skips()
    );
    if releasing > 0 {
        println!("  release   {releasing} source(s) into quarantine after verification");
    }
    for reason in skip_breakdown(&plan) {
        println!("    skipped: {reason}");
    }
    for d in &inventory.walk_errors {
        eprintln!("crm: cannot read {}: {}", d.path.display(), d.reason);
    }
    for p in &inventory.errors {
        eprintln!("crm: cannot hash {}", p.display());
    }
    if plan.is_empty() {
        println!("  nothing to import");
        return Ok(());
    }

    // Only a plan that would actually release sources needs confirmation:
    // a move whose destinations are all already present releases nothing.
    if releasing > 0 && crm_fs::execute::needs_confirmation(mode, &plan) && !dry_run && !yes {
        return Err(anyhow::anyhow!(
            "this run would release {releasing} source(s) into quarantine; re-run with --yes to confirm, or --dry-run to preview"
        ));
    }

    if dry_run {
        crm_fs::execute::apply(
            &plan,
            &layout.library,
            &system_dir,
            &crm_fs::journal::new_run_id(),
            Some(path),
            true,
        )?;
        return Ok(());
    }

    let run = crm_fs::journal::new_run_id();
    let mut report =
        crm_fs::execute::apply(&plan, &layout.library, &system_dir, &run, Some(path), false)?;
    crm_fs::execute::finalize(&mut report, post);
    println!("  committed {} file(s)", report.committed.len());
    println!(
        "  released  {} source(s) into quarantine",
        report.released.len()
    );
    for (source, reason) in &report.failed {
        eprintln!("crm: failed {}: {reason}", source.display());
    }
    println!("  journal   {}", report.journal.display());
    if !report.failed.is_empty() {
        return Err(anyhow::anyhow!(
            "{} write(s) failed; the rest committed — see the journal",
            report.failed.len()
        ));
    }
    Ok(())
}

/// Skip reasons grouped by kind, for the plan summary.
fn skip_breakdown(plan: &crm_core::plan::Plan) -> Vec<String> {
    use std::collections::BTreeMap;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for step in &plan.steps {
        if let Step::Skip { reason, .. } = step {
            let label = match reason {
                SkipReason::Unknown => "unknown (no DAT match)".to_string(),
                SkipReason::BadDump => "bad dump".to_string(),
                SkipReason::NeedsSetSupport { components } => {
                    format!("multi-file set ({components} components)")
                }
                SkipReason::AlreadyPresent => "already present".to_string(),
                SkipReason::UnsafeName(_) => "unsafe name".to_string(),
                SkipReason::Occupied { .. } => "destination occupied".to_string(),
            };
            *counts.entry(label).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .map(|(label, n)| format!("{label}: {n}"))
        .collect()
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
    let primary_hits = rows
        .iter()
        .filter(|r| tier_of(r) == Some(Tier::Primary))
        .count();
    let legacy_hits = rows
        .iter()
        .filter(|r| tier_of(r) == Some(Tier::Legacy))
        .count();
    let bad_dumps = rows
        .iter()
        .filter(|r| matches!(r.classification.verdict, Verdict::BadDump { .. }))
        .count();
    let unknown = rows
        .iter()
        .filter(|r| r.classification.tier.is_none())
        .count();

    println!("scan {}", root.display());
    println!(
        "  primary    {}",
        describe(matcher.primary().unwrap_or(primary))
    );
    match matcher.legacy() {
        Some(d) => println!("  legacy     {}", describe(d)),
        None => println!("  legacy     (none)"),
    }

    println!(
        "  files      {} hashed, {} unreadable",
        rows.len(),
        collected.errors.len()
    );
    println!("    matched     {primary_hits} primary, {legacy_hits} legacy-only");
    if primary_hits + legacy_hits < rows.len() {
        println!(
            "    unmatched   {}",
            rows.len() - primary_hits - legacy_hits
        );
    }
    if bad_dumps > 0 {
        println!("    bad dumps   {bad_dumps}");
    }
    println!("    unknown     {unknown} (reported, never an error)");

    // Have/missing for the primary DAT: the accounting that actually matters.
    let matchable = primary
        .releases
        .len()
        .saturating_sub(primary.unhashable_count());
    let have = primary
        .releases
        .iter()
        .filter(|r| matched.contains(&r.id))
        .count();
    let missing = missing_releases(primary, matched);
    println!(
        "  releases   {} ({} matchable)",
        primary.releases.len(),
        matchable
    );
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
        let unknown_rows: Vec<&Row> = rows
            .iter()
            .filter(|r| r.classification.tier.is_none())
            .collect();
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
    format!(
        "{} [{}] {}",
        dat.set.name,
        dat.set.group,
        dat.set.version.as_deref().unwrap_or("?")
    )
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
            other => {
                return Err(anyhow::anyhow!(
                    "unhandled verdict {other:?} in scan report"
                ));
            }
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

/// Where the config file lives: `--config`, else `<collection>/config.toml`
/// when `--collection` is given, else `./config.toml`.
pub fn resolve_config_path(config: Option<&Path>, collection: Option<&Path>) -> PathBuf {
    match config {
        Some(p) => p.to_path_buf(),
        None => match collection {
            Some(c) => c.join("config.toml"),
            None => PathBuf::from("config.toml"),
        },
    }
}

/// Load the config when the resolved path exists. `None` means "no config
/// to consult" — callers decide whether that is fatal (DAT resolution) or
/// merely means no config-provided legacy/library (explicit flags only).
pub fn config_or_none(
    config: Option<&Path>,
    collection: Option<&Path>,
) -> anyhow::Result<Option<(Config, PathBuf)>> {
    let config_path = resolve_config_path(config, collection);
    if !config_path.is_file() {
        return Ok(None);
    }
    let cfg = Config::load(&config_path)?;
    let dir = config_path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    Ok(Some((cfg, dir)))
}

/// Resolve the DAT arguments for `scan`/`import` into concrete
/// `(path, group)` pairs, consulting the config only for what the flags
/// did not already say: an omitted `--dat` comes from the system's
/// `primary`, an omitted `--legacy-dat` from its enabled legacy tier.
/// Explicit flags always win, and an explicit `--dat` with no config on
/// disk still works exactly as before.
///
/// Returns `(primary, legacy)` where legacy is `None` when the system has
/// no enabled legacy tier (or no config was consulted).
/// A resolved DAT: its path and its declared group id.
pub type ResolvedDat = (PathBuf, String);

pub fn resolve_dats(
    dat: Option<PathBuf>,
    group: &str,
    legacy_dat: Option<ResolvedDat>,
    system: Option<&str>,
    config: Option<&Path>,
    collection: Option<&Path>,
) -> anyhow::Result<(ResolvedDat, Option<ResolvedDat>)> {
    if let (Some(dat), Some(legacy)) = (dat.clone(), legacy_dat.clone()) {
        return Ok(((dat, group.to_string()), Some(legacy)));
    }
    let loaded = config_or_none(config, collection)?;
    let Some((cfg, config_dir)) = loaded else {
        return match dat {
            Some(path) => Ok(((path, group.to_string()), None)),
            None => Err(anyhow::anyhow!(
                "--dat omitted and no config.toml found (use --config or --collection)"
            )),
        };
    };
    let Some(system) = system else {
        return Err(anyhow::anyhow!(
            "--system is required when a DAT is taken from the config"
        ));
    };
    let dats_dir = config_dir.join("dats");
    let primary = match dat {
        Some(path) => (path, group.to_string()),
        None => cfg
            .dat_file(&dats_dir, system)
            .map_err(|e| anyhow::anyhow!("{e}"))?,
    };
    let legacy = match legacy_dat {
        Some(pair) => Some(pair),
        None => cfg
            .legacy_dat_file(&dats_dir, system)
            .map_err(|e| anyhow::anyhow!("{e}"))?,
    };
    Ok((primary, legacy))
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
