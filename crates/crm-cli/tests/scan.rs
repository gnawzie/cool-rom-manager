//! End-to-end: `crm scan` over a synthetic collection against synthetic DATs.
//!
//! This is the test that proves the *pipeline* works rather than any one stage:
//! walk → sniff → hash → two-tier match → report. The bytes are the known
//! answers from crm-hash's tests, so a wrong digest or a wrong tier shows up
//! here as a wrong count instead of a silent mismatch.

use std::path::Path;
use std::process::Command;

/// b"abc" — digests are the known-answer values from crm-hash's tests, so the
/// fixture DATs and the fixture files can never drift apart.
const ABC: &[u8] = b"abc";
const ABC_SHA1: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";
const ABC_MD5: &str = "900150983cd24fb0d6963f7d28e17f72";
const ABC_CRC: &str = "352441c2";

/// b"hello"
const HELLO_MD5: &str = "5d41402abc4b2a76b9719d911017c592";

/// A No-Intro-shaped primary DAT: one game we "have", one we do not.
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
  <game name="Absent Game (USA)">
    <rom name="absent.sfc" size="3" crc="00000001" md5="11111111111111111111111111111111" sha1="2222222222222222222222222222222222222222"/>
  </game>
</datafile>
"#,
        crc = ABC_CRC,
        md5 = ABC_MD5,
        sha1 = ABC_SHA1
    )
}

/// GoodTools-style legacy DAT: knows a file the modern DAT rejects.
///
/// The first entry is deliberately *not* the one that matches, so its
/// `ReleaseId(0)` collides with the primary DAT's "Test Game": if have/missing
/// were ever fed legacy ids, "have" would wrongly become 2.
/// The matching entry carries only md5, exercising the md5 fallback (FR-DAT-2).
fn legacy_dat() -> String {
    format!(
        r#"<?xml version="1.0"?>
<datafile>
  <header>
    <name>GoodTools - Test System</name>
  </header>
  <game name="Nothing Here (World) [b]">
    <rom name="nothing.sfc" size="3" crc="00000002" md5="33333333333333333333333333333333" sha1="4444444444444444444444444444444444444444"/>
  </game>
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
        std::fs::create_dir_all(dir.path().join("dats")).unwrap();
        let root = dir.path().join("collect");
        std::fs::create_dir_all(root.join("nested")).unwrap();

        std::fs::write(root.join("test.sfc"), ABC).unwrap();
        // Only the legacy DAT knows this one.
        std::fs::write(root.join("nested/hello.txt"), b"hello").unwrap();
        // Nothing knows this one.
        std::fs::write(root.join("nested/zzz.bin"), b"zzz").unwrap();
        // Magic bytes but no real header: an unreadable archive is an
        // error for that file only, never a reason to drop the scan.
        std::fs::write(
            root.join("pack.7z"),
            [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c, 9, 9],
        )
        .unwrap();

        std::fs::write(dir.path().join("dats/primary.xml"), primary_dat()).unwrap();
        std::fs::write(dir.path().join("dats/legacy.xml"), legacy_dat()).unwrap();
        Fixture { dir }
    }

    /// Path inside the scanned collection.
    fn collect(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join("collect").join(name)
    }

    /// Path to a DAT (kept out of the scanned tree).
    fn dat(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join("dats").join(name)
    }
}

fn scan(fx: &Fixture, args: &[&Path]) -> anyhow::Result<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .arg("scan")
        .arg(fx.collect("."))
        .arg("--dat")
        .arg(fx.dat("primary.xml"))
        .arg("--group")
        .arg("custom")
        .arg("--legacy-dat")
        .arg(fx.dat("legacy.xml"))
        .args(args)
        .output()?;
    assert!(
        out.status.success(),
        "crm scan failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn scan_reports_have_legacy_unknown_and_missing() {
    let fx = Fixture::new();
    let out = scan(&fx, &[Path::new("--missing")]).unwrap();

    // Primary tier: the one file the modern DAT knows.
    assert!(
        out.contains("matched     1 primary, 1 legacy-only"),
        "{out}"
    );
    // Nothing matched, so it is reported, never an error.
    assert!(out.contains("unknown     1"), "{out}");
    // The unreadable archive is reported, not hashed and not "unknown".
    assert!(out.contains("3 hashed, 1 unreadable"), "{out}");
    // Have/missing accounting for the primary DAT.
    assert!(out.contains("have        1"), "{out}");
    assert!(out.contains("missing     1"), "{out}");
    // The legacy match must not be counted against the primary DAT's releases:
    // `ReleaseId` is per-DAT, so only primary hits fill primary gaps.
    assert!(!out.contains("have        2"), "{out}");
    assert!(out.contains("Absent Game (USA)"), "{out}");
}

#[test]
fn without_a_legacy_dat_the_legacy_file_is_unknown() {
    let fx = Fixture::new();
    // Same scan, but the legacy DAT is not supplied at all.
    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .arg("scan")
        .arg(fx.collect("."))
        .arg("--dat")
        .arg(fx.dat("primary.xml"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.contains("matched     1 primary, 0 legacy-only"),
        "{out}"
    );
    assert!(out.contains("unknown     2"), "{out}");
    assert!(out.contains("legacy     (none)"), "{out}");
}

#[test]
fn csv_carries_the_per_file_verdicts() {
    let fx = Fixture::new();
    let csv_path = std::env::temp_dir().join("crm-scan-test.csv");
    let _ = std::fs::remove_file(&csv_path);
    let csv_arg = std::ffi::OsString::from(csv_path.as_os_str());
    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .arg("scan")
        .arg(fx.collect("."))
        .arg("--dat")
        .arg(fx.dat("primary.xml"))
        .arg("--legacy-dat")
        .arg(fx.dat("legacy.xml"))
        .arg("--csv")
        .arg(csv_arg)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let csv = std::fs::read_to_string(&csv_path).unwrap();
    let rows: Vec<&str> = csv.lines().collect();
    assert_eq!(rows[0], "path,size,verdict,tier,release");
    assert_eq!(rows.len(), 4, "{csv}");
    assert!(csv.contains(",have,primary,Test Game (USA)"), "{csv}");
    assert!(
        csv.contains(",goodtools_only,legacy,Hello (World) [!]"),
        "{csv}"
    );
    assert!(csv.contains("zzz.bin,3,unknown,,"), "{csv}");
    // Archives never appear as rows: they were never hashed.
    assert!(!csv.contains("pack.7z"), "{csv}");
    let _ = std::fs::remove_file(&csv_path);
}

#[test]
fn a_missing_dat_is_a_clear_failure_not_a_panic() {
    let fx = Fixture::new();
    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .arg("scan")
        .arg(fx.collect("."))
        .arg("--dat")
        .arg(fx.dat("nope.xml"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("crm:"), "{err}");
    assert!(err.contains("nope.xml"), "{err}");
}
