//! End-to-end: `crm export` picks one version per game (1G1R) into a
//! fresh directory, filtered by region and preference order.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CONFIG: &str = r#"
[general]
library = "library"

[[source]]
path = "input"

[systems.snes]
primary = { group = "nointro" }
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
        // The library as import would leave it: both versions present.
        std::fs::write(root.join("library/snes/game-usa.sfc"), b"abc").unwrap();
        std::fs::write(root.join("library/snes/game-eu.sfc"), b"hello").unwrap();
        Fixture { _dir: dir, root }
    }

    fn export(&self, dest: &Path, extra: &[&Path]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_crm"));
        cmd.arg("--collection").arg(&self.root);
        cmd.args(["export", "--system", "snes", "--dest"]);
        cmd.arg(dest);
        cmd.args(extra);
        cmd.output().unwrap()
    }
}

#[test]
fn region_filter_picks_only_the_wanted_version() {
    let f = Fixture::new();
    let dest = f.root.join("out");
    let out = f.export(&dest, &[Path::new("--region"), Path::new("USA")]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dest.join("game-usa.sfc").is_file());
    assert!(!dest.join("game-eu.sfc").exists());
}

#[test]
fn priority_picks_usa_without_a_region_filter() {
    let f = Fixture::new();
    let dest = f.root.join("out");
    let out = f.export(&dest, &[]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dest.join("game-usa.sfc").is_file());
    assert!(!dest.join("game-eu.sfc").exists());
}

#[test]
fn non_empty_destination_is_refused() {
    let f = Fixture::new();
    let dest = f.root.join("out");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("keep.txt"), b"mine").unwrap();
    let out = f.export(&dest, &[]);
    assert!(!out.status.success());
    assert!(dest.join("keep.txt").is_file());
}
