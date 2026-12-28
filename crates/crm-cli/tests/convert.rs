//! End-to-end: `crm convert` refuses lossy inputs and converts a raw
//! image to CHD with the real chdman when it is on PATH.

use std::process::Command;

#[test]
fn lossy_input_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("game.ciso");
    std::fs::write(&source, b"fake").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .args([
            "convert",
            source.to_str().unwrap(),
            "--dest",
            dir.path().join("game.chd").to_str().unwrap(),
            "--to",
            "chd",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("lossy"));
}

#[test]
fn raw_image_converts_to_chd_when_chdman_is_present() {
    if Command::new("chdman").arg("--help").output().is_err() {
        eprintln!("chdman not on PATH; skipping live test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("game.raw");
    std::fs::write(&source, b"hello chd".repeat(1024)).unwrap();
    let dest = dir.path().join("game.chd");
    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .args([
            "convert",
            source.to_str().unwrap(),
            "--dest",
            dest.to_str().unwrap(),
            "--to",
            "chd",
            "--scratch",
            dir.path().join("scratch").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dest.is_file());
    assert!(source.is_file(), "source must be untouched");
}

#[test]
fn bad_target_is_a_loud_error() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("game.raw");
    std::fs::write(&source, b"data").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_crm"))
        .args([
            "convert",
            source.to_str().unwrap(),
            "--dest",
            dir.path().join("game.wia").to_str().unwrap(),
            "--to",
            "wia",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--to"));
}
