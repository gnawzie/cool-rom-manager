//! Integration test against *real* DAT files (not in git — see poc/README.md).
//!
//! Skipped quietly when the corpus is absent, so a fresh clone still builds and
//! tests green. Set `CRM_DAT_DIR` to point elsewhere; run explicitly with:
//!
//! ```text
//! CRM_DAT_DIR=$PWD/poc/dats cargo test -p crm-dat --test real_dats -- --ignored
//! ```
//!
//! Why this exists: unit fixtures prove the parser handles the shapes we know
//! about; these files prove it handles the shapes that actually exist, at the
//! sizes that actually occur (a 50 MB Redump DAT is 62,582 releases).

use std::path::{Path, PathBuf};

use crm_core::dat::{ComponentRole, DatGroup};

fn dat_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("CRM_DAT_DIR") {
        return Some(PathBuf::from(dir));
    }
    // crates/crm-dat -> repo root -> poc/dats
    let candidate = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../poc/dats");
    candidate.is_dir().then_some(candidate)
}

fn load(name: &str, group: DatGroup) -> Option<crm_core::dat::Dat> {
    let dir = dat_dir()?;
    let path = dir.join(name);
    if !path.exists() {
        eprintln!("skipping {name}: not present");
        return None;
    }
    let file = std::fs::File::open(&path).expect("open DAT");
    Some(crm_dat::load(file, group).unwrap_or_else(|e| panic!("{name}: {e}")))
}

#[test]
#[ignore = "needs the local DAT corpus (poc/dats), see poc/README.md"]
fn no_intro_parent_clone_dat() {
    let dat = load("nointro-snes-pc.dat", DatGroup::NoIntro).expect("corpus");
    // Counts recorded from the Python PoC (poc/README.md): the Rust parser must
    // agree with it, or one of the two is wrong about the format.
    assert_eq!(dat.releases.len(), 4110);
    assert!(
        dat.parent_links().len() > 2000,
        "P/C links must survive parsing"
    );
    assert_eq!(
        dat.set.name,
        "Nintendo - Super Nintendo Entertainment System (Parent-Clone)"
    );
}

#[test]
#[ignore = "needs the local DAT corpus (poc/dats), see poc/README.md"]
fn libretro_cmpro_dat() {
    let dat = load("nointro-2600-libretro.dat", DatGroup::Libretro).expect("corpus");
    assert_eq!(dat.releases.len(), 901);
    // clrmamepro mirrors carry no parent/clone links (docs/03 §2) — so a
    // non-zero count here would mean we invented them.
    assert!(dat.parent_links().is_empty());
    // Every entry in this mirror carries hashes. (An earlier revision of this
    // assertion expected 3 "unhashable" — that was the role-inference bug where
    // cartridge ROMs named "Stellar Track" and "Track and Field" were filed as
    // disc tracks and dropped out of the hash index. Lone files are ROMs.)
    assert_eq!(dat.unhashable_count(), 0);
    for name in ["Stellar Track (USA)", "Track and Field (USA)"] {
        let r = dat
            .releases
            .iter()
            .find(|r| r.name.starts_with(name))
            .unwrap_or_else(|| panic!("{name}"));
        assert_eq!(
            r.payload().expect("cartridge ROM must be matchable").role,
            crm_core::dat::ComponentRole::Data,
            "{name}"
        );
    }
}

#[test]
#[ignore = "needs the local DAT corpus (poc/dats), see poc/README.md"]
fn goodtools_logiqx_dat() {
    let dat = load("OpenSNES.dat", DatGroup::GoodTools).expect("corpus");
    assert_eq!(
        dat.releases.len(),
        24_486,
        "matches the PoC's validated count"
    );
}

#[test]
#[ignore = "needs the local DAT corpus (poc/dats), see poc/README.md"]
fn redump_disc_sets_carry_roles() {
    let dat = load("redump-pc.dat", DatGroup::Redump).expect("corpus");
    assert_eq!(dat.releases.len(), 62_582);

    let multi = dat
        .releases
        .iter()
        .find(|r| r.is_multifile())
        .expect("some disc sets");
    assert!(
        multi
            .components
            .iter()
            .any(|c| c.role == ComponentRole::Cue),
        "cue sheets must be recognized as cues, got {:?}",
        multi
            .components
            .iter()
            .map(|c| (&c.name, c.role))
            .collect::<Vec<_>>()
    );
    // Every multi-file release must have exactly one payload for matching.
    for r in dat.releases.iter().filter(|r| r.is_multifile()).take(500) {
        assert!(r.payload().is_some(), "no payload in {}", r.name);
    }
}
/// Naming coverage over the whole corpora (see `naming` module docs).
///
/// Unit fixtures prove individual shapes; these prove there is no *systematic*
/// mapping gap across 92k real release names.
#[cfg(test)]
mod naming {
    use std::collections::BTreeMap;

    use crm_core::dat::{Dat, DatGroup};
    use crm_core::naming::{Devstatus, ParsedName};

    const CORPUS: &[(&str, DatGroup)] = &[
        ("nointro-snes-pc.dat", DatGroup::NoIntro),
        ("nointro-2600-libretro.dat", DatGroup::Libretro),
        ("OpenSNES.dat", DatGroup::GoodTools),
        ("redump-pc.dat", DatGroup::Redump),
    ];

    fn load(name: &str, group: DatGroup) -> Dat {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../poc/dats")
            .join(name);
        let f = std::fs::File::open(&dir).unwrap_or_else(|e| panic!("{name}: {e}"));
        crm_dat::load(f, group).unwrap()
    }

    fn annotated(name: &str, group: DatGroup) -> Dat {
        let mut dat = load(name, group);
        crm_dat::annotate(&mut dat);
        dat
    }

    /// Region words that must never survive as an unmapped `additional` field.
    const REGION_WORDS: &[&str] = &[
        "usa",
        "japan",
        "europe",
        "world",
        "worldwide",
        "uk",
        "australia",
        "canada",
        "asia",
        "korea",
        "china",
        "sweden",
        "finland",
        "netherlands",
        "germany",
        "france",
        "spain",
        "italy",
        "poland",
        "russia",
        "portugal",
        "brazil",
    ];

    const DEVSTATUS_WORDS: &[&str] = &[
        "beta",
        "proto",
        "prototype",
        "demo",
        "sample",
        "unl",
        "unlicensed",
        "aftermarket",
        "hack",
        "homebrew",
        "trained",
        "pirate",
    ];

    fn stats(dat: &Dat) -> String {
        let n = dat.releases.len();
        let titled = dat
            .releases
            .iter()
            .filter(|r| !parsed(r).title.is_empty())
            .count();
        let regions = dat
            .releases
            .iter()
            .filter(|r| !parsed(r).regions.is_empty())
            .count();
        let mut dev: BTreeMap<String, usize> = BTreeMap::new();
        for r in &dat.releases {
            *dev.entry(format!("{:?}", parsed(r).devstatus)).or_default() += 1;
        }
        format!(
            "{n} releases: titled {titled}, regions {regions}, bios {}, bad_dump {}, devstatus {dev:?}",
            dat.releases.iter().filter(|r| parsed(r).bios).count(),
            dat.releases.iter().filter(|r| parsed(r).bad_dump).count(),
        )
    }

    fn parsed(r: &crm_core::dat::Release) -> &ParsedName {
        r.parsed.as_ref().expect("annotate() ran")
    }

    #[test]
    #[ignore = "needs the local DAT corpus (poc/dats)"]
    fn every_name_yields_a_title() {
        for (file, group) in CORPUS {
            let dat = annotated(file, group.clone());
            for r in &dat.releases {
                assert!(
                    !parsed(r).title.trim().is_empty(),
                    "{file}: {} lost its title",
                    r.name
                );
            }
        }
    }

    #[test]
    #[ignore = "needs the local DAT corpus (poc/dats)"]
    fn regions_are_mapped_not_leaked() {
        for (file, group) in CORPUS {
            let dat = annotated(file, group.clone());
            let mut leaks: Vec<String> = Vec::new();
            for r in &dat.releases {
                for a in &parsed(r).additional {
                    if REGION_WORDS.contains(&a.to_ascii_lowercase().trim()) {
                        leaks.push(format!("{}: {}", r.name, a));
                    }
                }
            }
            assert!(
                leaks.is_empty(),
                "{file}: unmapped region fields: {:?}",
                &leaks[..leaks.len().min(10)]
            );
        }
    }

    #[test]
    #[ignore = "needs the local DAT corpus (poc/dats)"]
    fn additional_fields_are_deliberate_records_not_misses() {
        // An `additional` entry may be a devstatus word only when the release
        // already had one ("(Aftermarket) (Unl)") or carries a qualifier
        // ("(Beta 2)", "(Demo-CD)"). Anything else is a mapping gap.
        for (file, group) in CORPUS {
            let dat = annotated(file, group.clone());
            let mut gaps: Vec<String> = Vec::new();
            for r in &dat.releases {
                let p = parsed(r);
                for a in &p.additional {
                    let key = a.to_ascii_lowercase();
                    let bare = key.trim_matches(|c: char| !c.is_alphabetic());
                    if !DEVSTATUS_WORDS.contains(&bare) {
                        continue;
                    }
                    let collision = p.devstatus != Devstatus::Unknown;
                    let qualified = a.chars().any(|c| c.is_ascii_digit()) || a.contains(['-', '_']);
                    if !collision && !qualified {
                        gaps.push(format!("{}: {}", r.name, a));
                    }
                }
            }
            assert!(
                gaps.is_empty(),
                "{file}: devstatus-looking fields left unmapped: {:?}",
                &gaps[..gaps.len().min(10)]
            );
        }
    }

    #[test]
    #[ignore = "needs the local DAT corpus (poc/dats)"]
    fn coverage_is_where_the_ecosystem_says_it_should_be() {
        let snes = annotated("nointro-snes-pc.dat", DatGroup::NoIntro);
        let s = stats(&snes);
        // 4101/4110 No-Intro SNES releases carry a region.
        let with_region = snes
            .releases
            .iter()
            .filter(|r| !parsed(r).regions.is_empty())
            .count();
        assert!(with_region * 100 / snes.releases.len() >= 99, "{s}");

        let redump = annotated("redump-pc.dat", DatGroup::Redump);
        let discs = redump
            .releases
            .iter()
            .filter(|r| parsed(r).disc.is_some())
            .count();
        assert!(discs > 15_000, "{}", stats(&redump));

        // GoodTools: hacks dominate the long tail, and known-bad dumps are a
        // real population, not a rounding error.
        let good = annotated("OpenSNES.dat", DatGroup::GoodTools);
        let aftermarket = good
            .releases
            .iter()
            .filter(|r| parsed(r).devstatus == Devstatus::Aftermarket)
            .count();
        let bad = good.releases.iter().filter(|r| parsed(r).bad_dump).count();
        assert!(aftermarket > 10_000, "{}", stats(&good));
        assert!(bad > 1_000, "{}", stats(&good));
    }

    #[test]
    #[ignore = "needs the local DAT corpus (poc/dats)"]
    fn annotate_is_idempotent() {
        let mut dat = load("nointro-2600-libretro.dat", DatGroup::Libretro);
        crm_dat::annotate(&mut dat);
        let once: Vec<String> = dat
            .releases
            .iter()
            .map(|r| format!("{:?}", r.parsed))
            .collect();
        crm_dat::annotate(&mut dat);
        let twice: Vec<String> = dat
            .releases
            .iter()
            .map(|r| format!("{:?}", r.parsed))
            .collect();
        assert_eq!(
            once, twice,
            "re-annotating after a DAT update must be stable"
        );
    }
}
