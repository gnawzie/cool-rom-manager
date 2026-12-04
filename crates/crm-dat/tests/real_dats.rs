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
    assert!(dat.parent_links().len() > 2000, "P/C links must survive parsing");
    assert_eq!(dat.set.name, "Nintendo - Super Nintendo Entertainment System (Parent-Clone)");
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
        let r = dat.releases.iter().find(|r| r.name.starts_with(name)).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(r.payload().expect("cartridge ROM must be matchable").role, crm_core::dat::ComponentRole::Data, "{name}");
    }
}

#[test]
#[ignore = "needs the local DAT corpus (poc/dats), see poc/README.md"]
fn goodtools_logiqx_dat() {
    let dat = load("OpenSNES.dat", DatGroup::GoodTools).expect("corpus");
    assert_eq!(dat.releases.len(), 24_486, "matches the PoC's validated count");
}

#[test]
#[ignore = "needs the local DAT corpus (poc/dats), see poc/README.md"]
fn redump_disc_sets_carry_roles() {
    let dat = load("redump-pc.dat", DatGroup::Redump).expect("corpus");
    assert_eq!(dat.releases.len(), 62_582);

    let multi = dat.releases.iter().find(|r| r.is_multifile()).expect("some disc sets");
    assert!(
        multi.components.iter().any(|c| c.role == ComponentRole::Cue),
        "cue sheets must be recognized as cues, got {:?}",
        multi.components.iter().map(|c| (&c.name, c.role)).collect::<Vec<_>>()
    );
    // Every multi-file release must have exactly one payload for matching.
    for r in dat.releases.iter().filter(|r| r.is_multifile()).take(500) {
        assert!(r.payload().is_some(), "no payload in {}", r.name);
    }
}