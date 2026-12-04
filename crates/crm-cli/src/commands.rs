//! Command implementations. Pure dispatch into library crates.

use std::path::Path;

use crm_core::dat::{DatGroup, HashIndex};

/// `crm dat info`: parse a DAT and report what the matching stage would see.
pub fn dat_info(path: &Path, group: &str) -> anyhow::Result<()> {
    let file = std::fs::File::open(path)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let dat = crm_dat::load(file, group_of(group))?;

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

    // A few examples so a human can eyeball that the parse is sane.
    for r in dat.releases.iter().take(3) {
        let names: Vec<&str> = r.components.iter().map(|c| c.name.as_str()).collect();
        println!("    - {} [{}]", r.name, names.join(", "));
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