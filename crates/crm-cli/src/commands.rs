//! Command implementations. Pure dispatch into library crates.

use std::path::Path;

use crm_core::dat::{DatGroup, HashIndex};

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

fn group_of(s: &str) -> DatGroup {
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