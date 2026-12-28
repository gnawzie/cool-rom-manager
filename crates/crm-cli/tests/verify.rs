//! End-to-end: `crm verify` re-hashes the library and re-matches it
//! against the config-resolved DATs. Clean libraries pass; corruption,
//! unknowns, and missing releases fail with a non-zero exit.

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
  <header><name>Test System</name></header>
  <game name="Test Game (USA)">
    <rom name="test.sfc" size="3" crc="352441c2" md5="900150983cd24fb0d6963f7d28e17f72" sha1="a9993e364706816aba3e25717850c26c9cd0d89d"/>
  </game>
  <game name="Absent Game (USA)">
    <rom name="absent.sfc" size="3" crc="11111111" md5="00000000000000000000000000000000" sha1="0000000000000000000000000000000000000000"/>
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

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("collection");
        std::fs::create_dir_all(root.join("dats")).unwrap();
        std::fs::create_dir_all(root.join("input")).unwrap();
        std::fs::write(root.join("config.toml"), CONFIG).unwrap();
        std::fs::write(root.join("dats/nointro-snes.dat"), primary_dat()).unwrap();
        std::fs::write(root.join("dats/goodtools-snes.dat"), legacy_dat()).unwrap();
        std::fs::write(root.join("input/test.sfc"), b"abc").unwrap();
        // The library as import would leave it: primary file + legacy file.
        std::fs::create_dir_all(root.join("library/snes")).unwrap();
        std::fs::write(root.join("library/snes/test.sfc"), b"abc").unwrap();
        std::fs::write(root.join("library/snes/hello.txt"), b"hello").unwrap();
        Fixture { _dir: dir, root }
    }

    fn verify(&self, extra: &[&Path]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_crm"));
        cmd.arg("--collection").arg(&self.root);
        cmd.args(["verify", "--system", "snes"]);
        cmd.args(extra);
        cmd.output().unwrap()
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}

#[test]
fn missing_release_fails() {
    let f = Fixture::new();
    let out = f.verify(&[]);
    // The DAT lists a second release (absent.sfc) the library lacks.
    assert!(!out.status.success());
    assert!(stdout(&out).contains("missing     1"), "{}", stdout(&out));
}

#[test]
fn corrupted_file_is_a_mismatch_not_an_unknown() {
    let f = Fixture::new();
    // Right name, wrong bytes: the file claims test.sfc but hashes differ.
    std::fs::write(f.root.join("library/snes/test.sfc"), b"xyz").unwrap();
    let out = f.verify(&[]);
    assert!(!out.status.success());
    let out_text = stdout(&out);
    assert!(out_text.contains("mismatched  1"), "{out_text}");
    assert!(out_text.contains("(named test.sfc)"), "{out_text}");
}

#[test]
fn strict_refuses_legacy_only_files() {
    let f = Fixture::new();
    // hello.txt matches only the legacy tier: fine by default, not strict.
    let out = f.verify(&[Path::new("--strict")]);
    assert!(!out.status.success());
    assert!(stdout(&out).contains("legacy-only 1"), "{}", stdout(&out));
}
