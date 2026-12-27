//! End-to-end: `crm sources` lists input sources, DAT groups, DAT files on
//! disk, and image/metadata providers from a config file. Read-only.

use std::path::{Path, PathBuf};
use std::process::Command;

const CONFIG: &str = r#"
[general]
library = "library"

[[source]]
path = "S:/dirty/imports-2026"
systems = ["snes", "gb"]
strict_dat = "snes"
mode = "copy"

[[source]]
path = "/mnt/old"
mode = "move"

[systems.snes]
primary = { group = "nointro", dat = "No-Intro - SNES" }
legacy = { group = "goodtools", enabled = true }

[systems.gb]
primary = { group = "nointro" }

[art]
providers = ["libretro-thumbnails", "screenscraper"]
"#;

fn collection() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("collection");
    std::fs::create_dir_all(root.join("dats")).unwrap();
    std::fs::write(root.join("config.toml"), CONFIG).unwrap();
    std::fs::write(
        root.join("dats/No-Intro - SNES.dat"),
        "<?xml version=\"1.0\"?>\n<datafile><header><name>SNES</name></header></datafile>\n",
    )
    .unwrap();
    std::fs::write(
        root.join("dats/legacy.cmpro"),
        "clrmamepro ( name \"x\" )\n",
    )
    .unwrap();
    std::fs::write(root.join("dats/notes.txt"), "not a DAT").unwrap();
    (dir, root)
}

fn run(args: &[&Path]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn sources_lists_every_kind_from_the_collection_config() {
    let (_dir, root) = collection();

    let (ok, out, err) = run(&[
        Path::new("--collection"),
        root.as_path(),
        Path::new("sources"),
    ]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("sources (from"), "{out}");
    // Input sources.
    assert!(out.contains("S:/dirty/imports-2026"), "{out}");
    assert!(out.contains("mode=copy"), "{out}");
    assert!(out.contains("systems=[snes, gb]"), "{out}");
    assert!(out.contains("strict_dat=snes"), "{out}");
    assert!(out.contains("/mnt/old"), "{out}");
    assert!(out.contains("mode=move"), "{out}");
    // Per-system DAT groups.
    assert!(out.contains("primary=nointro:No-Intro - SNES"), "{out}");
    assert!(out.contains("legacy=goodtools"), "{out}");
    assert!(out.contains("gb"), "{out}");
    // DAT files on disk, format sniffed not guessed.
    assert!(out.contains("No-Intro - SNES.dat"), "{out}");
    assert!(out.contains("logiqx-xml"), "{out}");
    assert!(out.contains("legacy.cmpro"), "{out}");
    assert!(out.contains("cmpro"), "{out}");
    assert!(out.contains("notes.txt"), "{out}");
    assert!(out.contains("unknown"), "{out}");
    // Image / metadata providers.
    assert!(out.contains("libretro-thumbnails"), "{out}");
    assert!(out.contains("screenscraper"), "{out}");
}

#[test]
fn sources_accepts_an_explicit_config_path() {
    let (_dir, root) = collection();
    let other = root.join("elsewhere.toml");
    std::fs::write(
        &other,
        "[[source]]\npath = \"/only\"\n[systems.gb]\nprimary = { group = \"redump\" }\n",
    )
    .unwrap();

    let (ok, out, err) = run(&[Path::new("sources"), Path::new("--config"), other.as_path()]);
    assert!(ok, "stderr: {err}");
    assert!(out.contains("/only"), "{out}");
    assert!(out.contains("primary=redump"), "{out}");
    assert!(!out.contains("S:/dirty"), "{out}");
}

#[test]
fn sources_without_a_config_is_a_clear_failure() {
    let dir = tempfile::tempdir().unwrap();
    let (ok, _out, err) = run(&[Path::new("--collection"), dir.path(), Path::new("sources")]);
    assert!(!ok);
    assert!(err.contains("config.toml"), "{err}");
}
