//! End-to-end: `crm scan` / `crm import` take their DATs from the config
//! when `--dat` / `--legacy-dat` are omitted. Resolution is by the
//! `<group>-<system>` filename convention in `dats/` next to the config.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CONFIG: &str = r#"
[general]
library = "library"

[[source]]
path = "input"

[systems.snes]
primary = { group = "nointro" }
legacy = { group = "goodtools", enabled = true }
"#;

fn primary_dat() -> &'static str {
    r#"<?xml version="1.0"?>
<datafile>
  <header><name>Test System</name><version>20261201-000000</version></header>
  <game name="Test Game (USA)">
    <rom name="test.sfc" size="3" crc="352441c2" md5="900150983cd24fb0d6963f7d28e17f72" sha1="a9993e364706816aba3e25717850c26c9cd0d89d"/>
  </game>
</datafile>
"#
}

fn legacy_dat() -> &'static str {
    r#"<?xml version="1.0"?>
<datafile>
  <header><name>GoodTools - Test System</name></header>
  <game name="Hello (World) [!]">
    <rom name="hello.txt" size="5" crc="36322368" md5="5d41402abc4b2a76b9719d911017c592"/>
  </game>
</datafile>
"#
}

struct Collection {
    // Kept alive for the whole test; never read directly.
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Collection {
    fn new() -> Collection {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("collection");
        std::fs::create_dir_all(root.join("dats")).unwrap();
        std::fs::create_dir_all(root.join("input")).unwrap();
        std::fs::write(root.join("config.toml"), CONFIG).unwrap();
        std::fs::write(root.join("dats/nointro-snes.dat"), primary_dat()).unwrap();
        std::fs::write(root.join("dats/goodtools-snes.dat"), legacy_dat()).unwrap();
        std::fs::write(root.join("input/test.sfc"), b"abc").unwrap();
        std::fs::write(root.join("input/hello.txt"), b"hello").unwrap();
        Collection { _dir: dir, root }
    }

    fn run(&self, args: &[&Path]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_crm"));
        cmd.arg("--collection").arg(&self.root);
        cmd.args(args);
        cmd.output().unwrap()
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}
fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

#[test]
fn scan_takes_both_dats_from_the_config() {
    let c = Collection::new();
    let out = c.run(&[
        Path::new("scan"),
        c.root.join("input").as_path(),
        Path::new("--system"),
        Path::new("snes"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("matched     1 primary, 1 legacy-only"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn import_dry_run_takes_dats_and_library_from_the_config() {
    let c = Collection::new();
    let out = c.run(&[
        Path::new("import"),
        c.root.join("input").as_path(),
        Path::new("--system"),
        Path::new("snes"),
        Path::new("--dry-run"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(!stdout(&out).is_empty(), "dry run should print a plan");
    // A dry run writes nothing, not even the library directory.
    assert!(!c.root.join("library").exists());
}

#[test]
fn scan_without_system_and_without_dat_fails_loudly() {
    let c = Collection::new();
    let out = c.run(&[Path::new("scan"), c.root.join("input").as_path()]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("--system is required"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn explicit_dat_still_works_without_any_config() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(input.join("test.sfc"), b"abc").unwrap();
    let dat = dir.path().join("primary.xml");
    std::fs::write(&dat, primary_dat()).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .args([
            "scan",
            input.to_str().unwrap(),
            "--dat",
            dat.to_str().unwrap(),
            "--group",
            "nointro",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout(&out).contains("matched     1 primary"),
        "{}",
        stdout(&out)
    );
}
