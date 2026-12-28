//! End-to-end: `crm merge` repacks two loose versions of one game into a
//! single `<title>.zip` and releases the originals into quarantine.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CONFIG: &str = r#"
[general]
library = "library"

[[source]]
path = "input"

[systems.snes]
primary = { group = "nointro" }
merge = true
"#;

const PRIMARY: &str = r#"<?xml version="1.0"?>
<datafile>
  <header><name>Test System</name></header>
  <game name="Game (USA) (En)">
    <rom name="game-usa.sfc" size="3" crc="352441c2" md5="900150983cd24fb0d6963f7d28e17f72" sha1="a9993e364706816aba3e25717850c26c9cd0d89d"/>
  </game>
  <game name="Game (Europe) (En,Fr,De)">
    <rom name="game-eu.sfc" size="5" crc="36322368" md5="5d41402abc4b2a76b9719d911017c592" sha1="aaf4c61ddcc5e8a2dabede0f3b482cd6aeba82c"/>
  </game>
  <game name="Solo (USA)">
    <rom name="solo.sfc" size="3" crc="352441c2" md5="900150983cd24fb0d6963f7d28e17f72" sha1="a9993e364706816aba3e25717850c26c9cd0d89d"/>
  </game>
</datafile>
"#;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("collection");
        std::fs::create_dir_all(root.join("dats")).unwrap();
        std::fs::create_dir_all(root.join("library/snes")).unwrap();
        std::fs::write(root.join("config.toml"), CONFIG).unwrap();
        std::fs::write(root.join("dats/nointro-snes.dat"), PRIMARY).unwrap();
        std::fs::write(root.join("library/snes/game-usa.sfc"), b"abc").unwrap();
        std::fs::write(root.join("library/snes/game-eu.sfc"), b"hello").unwrap();
        Fixture { _dir: dir, root }
    }

    fn merge(&self, extra: &[&Path]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_crm"));
        cmd.arg("--collection").arg(&self.root);
        cmd.args(["merge", "--system", "snes"]);
        cmd.args(extra);
        cmd.output().unwrap()
    }
}

#[test]
fn two_versions_become_one_zip_and_originals_quarantine() {
    let f = Fixture::new();
    let out = f.merge(&[]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(f.root.join("library/snes/Game.zip").is_file());
    assert!(!f.root.join("library/snes/game-usa.sfc").exists());
    assert!(!f.root.join("library/snes/game-eu.sfc").exists());
    // Originals are preserved under quarantine, not deleted (FR-LIB-4).
    let quarantined: Vec<_> = std::fs::read_dir(f.root.join("library/quarantine"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("merge-"))
        .collect();
    assert_eq!(quarantined.len(), 1);
    let run = quarantined[0].path();
    assert!(run.join("game-usa.sfc").is_file());
    assert!(run.join("game-eu.sfc").is_file());
}

#[test]
fn dry_run_changes_nothing() {
    let f = Fixture::new();
    let out = f.merge(&[Path::new("--dry-run")]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(f.root.join("library/snes/game-usa.sfc").is_file());
    assert!(!f.root.join("library/snes/Game.zip").exists());
    assert!(!f.root.join("library/quarantine").exists());
}
