//! End-to-end: `crm import` over a synthetic source against synthetic DATs.
//!
//! This proves the whole Milestone 3 pipeline rather than any one stage:
//! walk → sniff → hash → two-tier match → plan → journaled executor →
//! quarantine. The bytes are the known answers from crm-hash's tests, so a
//! wrong digest or a wrong tier shows up here as a wrong file on disk.

use std::path::PathBuf;
use std::process::{Command, Output};

/// b"abc" — known-answer digests from crm-hash's tests.
const ABC: &[u8] = b"abc";
const ABC_SHA1: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";
const ABC_MD5: &str = "900150983cd24fb0d6963f7d28e17f72";
const ABC_CRC: &str = "352441c2";

/// b"hello"
const HELLO_MD5: &str = "5d41402abc4b2a76b9719d911017c592";

fn primary_dat() -> String {
    format!(
        r#"<?xml version="1.0"?>
<datafile>
  <header>
    <name>Test System</name>
    <version>20261201-000000</version>
  </header>
  <game name="Test Game (USA)">
    <rom name="test.sfc" size="3" crc="{crc}" md5="{md5}" sha1="{sha1}"/>
  </game>
</datafile>
"#,
        crc = ABC_CRC,
        md5 = ABC_MD5,
        sha1 = ABC_SHA1
    )
}

/// Legacy DAT: knows a file the primary does not, md5-only (FR-DAT-2).
fn legacy_dat() -> String {
    format!(
        r#"<?xml version="1.0"?>
<datafile>
  <header>
    <name>GoodTools - Test System</name>
  </header>
  <game name="Hello (World) [!]">
    <rom name="hello.txt" size="5" crc="36322368" md5="{md5}"/>
  </game>
</datafile>
"#,
        md5 = HELLO_MD5
    )
}

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("nested")).unwrap();
        // Messy source names: the DAT's names must win, not the source's.
        std::fs::write(src.join("messy copy.sfc"), ABC).unwrap();
        std::fs::write(src.join("nested/hello.bin"), b"hello").unwrap();
        std::fs::write(src.join("nested/zzz.bin"), b"zzz").unwrap();

        std::fs::create_dir_all(dir.path().join("dats")).unwrap();
        std::fs::write(dir.path().join("dats/primary.xml"), primary_dat()).unwrap();
        std::fs::write(dir.path().join("dats/legacy.xml"), legacy_dat()).unwrap();
        Fixture { dir }
    }

    fn src(&self, name: &str) -> PathBuf {
        self.dir.path().join("src").join(name)
    }

    /// The library root. Deliberately *not* created: import creates it.
    fn library(&self) -> PathBuf {
        self.dir.path().join("library")
    }

    fn dat(&self, name: &str) -> PathBuf {
        self.dir.path().join("dats").join(name)
    }
}

fn import(fx: &Fixture, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_crm"))
        .arg("import")
        .arg(fx.dir.path().join("src"))
        .arg("--dat")
        .arg(fx.dat("primary.xml"))
        .arg("--group")
        .arg("custom")
        .arg("--legacy-dat")
        .arg(fx.dat("legacy.xml"))
        .arg("--system")
        .arg("snes")
        .arg("--library")
        .arg(fx.library())
        .args(extra)
        .output()
        .unwrap()
}

fn stdout(out: &Output) -> String {
    assert!(
        out.status.success(),
        "crm import failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone()).unwrap()
}

#[test]
fn dry_run_plans_and_touches_nothing() {
    let fx = Fixture::new();
    let out = stdout(&import(&fx, &["--dry-run"]));

    assert!(out.contains("2 to write"), "{out}");
    assert!(out.contains("skipped: unknown (no DAT match): 1"), "{out}");
    // Not even the library directory may appear.
    assert!(!fx.library().exists());
    assert!(fx.src("messy copy.sfc").exists());
}

#[test]
fn copy_files_under_dat_names_and_leaves_sources() {
    let fx = Fixture::new();
    let out = stdout(&import(&fx, &[]));

    assert!(out.contains("committed 2 file(s)"), "{out}");
    assert_eq!(
        std::fs::read(fx.library().join("snes/test.sfc")).unwrap(),
        ABC
    );
    // Legacy-tier files go under goodtools/, never mixed into primary names.
    assert_eq!(
        std::fs::read(fx.library().join("snes/goodtools/hello.txt")).unwrap(),
        b"hello"
    );
    assert!(!fx.library().join("snes/zzz.bin").exists());
    // Copy by default: the source tree is untouched.
    assert_eq!(std::fs::read(fx.src("messy copy.sfc")).unwrap(), ABC);
    // A journal records the run.
    let journals: Vec<_> = std::fs::read_dir(fx.library().join(".crm-journal"))
        .unwrap()
        .filter_map(|e| e.ok())
        .collect();
    assert_eq!(journals.len(), 1, "expected exactly one journal");
}

#[test]
fn a_second_import_is_a_no_op() {
    let fx = Fixture::new();
    stdout(&import(&fx, &[]));
    let out = stdout(&import(&fx, &[]));

    assert!(out.contains("0 to write"), "{out}");
    assert!(out.contains("skipped: already present: 2"), "{out}");
    assert!(out.contains("committed 0 file(s)"), "{out}");
}

#[test]
fn move_refuses_without_yes_then_releases_into_quarantine() {
    let fx = Fixture::new();
    let out = import(&fx, &["--mode", "move"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--yes"), "{err}");
    assert!(
        fx.src("messy copy.sfc").exists(),
        "refused run must not touch sources"
    );
    assert!(!fx.library().join("snes/test.sfc").exists());

    let out = stdout(&import(&fx, &["--mode", "move", "--yes"]));
    assert!(out.contains("committed 2 file(s)"), "{out}");
    assert!(out.contains("released  2 source(s)"), "{out}");
    assert!(!fx.src("messy copy.sfc").exists(), "source released");
    assert_eq!(
        std::fs::read(fx.library().join("snes/test.sfc")).unwrap(),
        ABC
    );

    // Released sources survive in quarantine under the run id, with a manifest.
    let quarantine = fx.library().join("quarantine");
    let runs: Vec<_> = std::fs::read_dir(&quarantine)
        .unwrap()
        .filter_map(|e| e.ok())
        .collect();
    assert_eq!(runs.len(), 1);
    let run_dir = runs[0].path();
    assert_eq!(std::fs::read(run_dir.join("messy copy.sfc")).unwrap(), ABC);
    assert!(run_dir.join("manifest.json").exists());
}

fn zip_only_fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::create_dir_all(dir.path().join("dats")).unwrap();
    std::fs::write(dir.path().join("dats/primary.xml"), primary_dat()).unwrap();
    std::fs::write(dir.path().join("dats/legacy.xml"), legacy_dat()).unwrap();
    let fx = Fixture { dir };
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};
    let mut writer = ZipWriter::new(std::fs::File::create(fx.src("pack.zip")).unwrap());
    for (name, data) in [
        ("messy name.sfc", ABC),
        ("nested/hello.bin", b"hello".as_slice()),
    ] {
        writer
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
    fx
}

fn sevenz_only_fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::create_dir_all(dir.path().join("dats")).unwrap();
    std::fs::write(dir.path().join("dats/primary.xml"), primary_dat()).unwrap();
    std::fs::write(dir.path().join("dats/legacy.xml"), legacy_dat()).unwrap();
    let fx = Fixture { dir };
    use sevenz_rust::{SevenZArchiveEntry, SevenZWriter};
    let mut writer = SevenZWriter::create(fx.src("pack.7z")).unwrap();
    for (i, (name, data)) in [("messy name.sfc", ABC), ("nested/hello.bin", &b"hello"[..])]
        .iter()
        .enumerate()
    {
        let src = fx.src(&format!("src-{i}"));
        std::fs::write(&src, data).unwrap();
        writer
            .push_archive_entry(
                SevenZArchiveEntry::from_path(&src, (*name).to_string()),
                Some(std::fs::File::open(&src).unwrap()),
            )
            .unwrap();
        std::fs::remove_file(&src).unwrap();
    }
    writer.finish().unwrap();
    fx
}

#[test]
fn sevenz_members_are_imported_under_dat_names_and_the_archive_stays_put() {
    let fx = sevenz_only_fixture();

    let out = stdout(&import(&fx, &["--dry-run"]));
    assert!(out.contains("2 to write"), "{out}");
    assert!(!fx.library().exists(), "dry run writes nothing");

    let out = stdout(&import(&fx, &[]));
    assert!(out.contains("committed 2 file(s)"), "{out}");
    assert_eq!(
        std::fs::read(fx.library().join("snes/test.sfc")).unwrap(),
        ABC
    );
    assert_eq!(
        std::fs::read(fx.library().join("snes/goodtools/hello.txt")).unwrap(),
        b"hello"
    );
    assert!(fx.src("pack.7z").exists(), "extraction is not removal");
}

#[test]
fn zip_members_are_imported_under_dat_names_and_the_archive_stays_put() {
    let fx = zip_only_fixture();

    let out = stdout(&import(&fx, &["--dry-run"]));
    assert!(out.contains("2 to write"), "{out}");
    assert!(!fx.library().exists(), "dry run writes nothing");

    let out = stdout(&import(&fx, &[]));
    assert!(out.contains("committed 2 file(s)"), "{out}");
    assert_eq!(
        std::fs::read(fx.library().join("snes/test.sfc")).unwrap(),
        ABC
    );
    assert_eq!(
        std::fs::read(fx.library().join("snes/goodtools/hello.txt")).unwrap(),
        b"hello"
    );
    assert!(fx.src("pack.zip").exists(), "extraction is not removal");
}

#[test]
fn a_move_of_zip_members_needs_no_confirmation() {
    let fx = zip_only_fixture();

    // Extracting members releases nothing, so even --mode move must not
    // demand --yes, and the archive must survive untouched.
    let out = stdout(&import(&fx, &["--mode", "move"]));
    assert!(out.contains("committed 2 file(s)"), "{out}");
    assert!(out.contains("released  0 source(s)"), "{out}");
    assert!(fx.src("pack.zip").exists());
}

#[test]
fn a_no_op_move_needs_no_confirmation() {
    let fx = Fixture::new();
    stdout(&import(&fx, &[]));
    // Everything is already present, so a move releases nothing and must not
    // demand --yes for a no-op.
    let out = stdout(&import(&fx, &["--mode", "move"]));
    assert!(out.contains("0 to write"), "{out}");
    assert!(fx.src("messy copy.sfc").exists());
}
