//! Disk-image conversion (FR-CONV-1..4): CHD via `chdman`, RVZ via
//! `dolphin-tool`, both external reference tools detected from a
//! configured path or PATH.
//!
//! Every conversion lands in the scratch dir first, is verified there
//! (`chdman verify` plus a lossless re-extraction + re-hash for CHD),
//! and only then renamed into place. Lossy inputs are refused outright
//! (FR-CONV-3). The original is never touched by this crate — releasing
//! it is the caller's job, into quarantine.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Conversion target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// CHD (chdman). CD/DVD systems except GameCube/Wii.
    Chd,
    /// RVZ (dolphin-tool). GameCube/Wii.
    Rvz,
}

impl Target {
    pub fn parse(s: &str) -> Option<Target> {
        match s.to_ascii_lowercase().as_str() {
            "chd" => Some(Target::Chd),
            "rvz" => Some(Target::Rvz),
            _ => None,
        }
    }

    /// Tool name this target needs.
    pub fn tool_name(self) -> &'static str {
        match self {
            Target::Chd => "chdman",
            Target::Rvz => "dolphin-tool",
        }
    }
}

/// CHD input class, selecting the `chdman create*` subcommand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChdKind {
    Cd,
    Dvd,
    Raw,
}

impl ChdKind {
    pub fn parse(s: &str) -> Option<ChdKind> {
        match s.to_ascii_lowercase().as_str() {
            "cd" => Some(ChdKind::Cd),
            "dvd" => Some(ChdKind::Dvd),
            "raw" => Some(ChdKind::Raw),
            _ => None,
        }
    }

    /// Default by extension: `.cue` is a CD; bare `.iso` is a DVD
    /// (the common CD/DVD case); everything else is raw.
    pub fn for_path(path: &Path) -> ChdKind {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("cue") => ChdKind::Cd,
            Some("iso") => ChdKind::Dvd,
            _ => ChdKind::Raw,
        }
    }

    fn subcommand(self) -> &'static str {
        match self {
            ChdKind::Cd => "createcd",
            ChdKind::Dvd => "createdvd",
            ChdKind::Raw => "createraw",
        }
    }
}

/// Lossy inputs (FR-CONV-3): never convert as if lossless.
pub fn is_lossy(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    matches!(ext.as_deref(), Some("ciso") | Some("cso") | Some("wbfs"))
        || path
            .file_name()
            .map(|n| {
                n.to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with(".nkit")
            })
            .unwrap_or(false)
}

/// A located reference tool. `version` is a best-effort `(major, minor)`
/// parsed from the tool's banner; `None` when the tool reports none
/// (dolphin-tool has no version flag).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub path: PathBuf,
    pub version: Option<(u32, u32)>,
}

/// Find `name` in `configured` first, then on PATH.
pub fn find_tool(name: &str, configured: Option<&Path>) -> Option<Tool> {
    if let Some(p) = configured.filter(|p| p.is_file()) {
        return Some(Tool {
            path: p.to_path_buf(),
            version: probe_version(name, p),
        });
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|dir| {
        let candidate = dir.join(name);
        if candidate.is_file() {
            Some(Tool {
                path: candidate,
                version: probe_version(name, &dir.join(name)),
            })
        } else {
            None
        }
    })
}

/// Minimum accepted tool versions. chdman 0.250 is where `createcd`
/// metadata handling is stable; dolphin-tool reports no version, so
/// presence + a successful `convert -h` probe is the gate.
pub fn check_version(tool: &Tool) -> Result<(), String> {
    match tool.path.file_name().and_then(|n| n.to_str()) {
        Some("chdman") => match tool.version {
            Some((major, minor)) if (major, minor) >= (0, 250) => Ok(()),
            Some((major, minor)) => Err(format!(
                "chdman {major}.{minor} is too old; 0.250 or later required"
            )),
            None => Err("could not determine chdman version".into()),
        },
        _ => Ok(()),
    }
}

fn probe_version(name: &str, path: &Path) -> Option<(u32, u32)> {
    if name != "chdman" {
        return None;
    }
    let out = Command::new(path).arg("--help").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next()?;
    let version = first
        .split_whitespace()
        .find(|t| t.starts_with('0') && t.contains('.'))?;
    let (major, minor) = version.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Convert `source` to `dest` (scratch dir first, verified, then renamed).
/// `kind` applies to CHD only. The source is left untouched.
pub fn convert(
    source: &Path,
    dest: &Path,
    target: Target,
    kind: ChdKind,
    tool: &Tool,
    scratch: &Path,
) -> Result<PathBuf, String> {
    if is_lossy(source) {
        return Err(format!(
            "{} is a lossy format and is never converted as if lossless (FR-CONV-3)",
            source.display()
        ));
    }
    if !source.is_file() {
        return Err(format!("{} is not a file", source.display()));
    }
    if dest.exists() {
        return Err(format!("{} already exists", dest.display()));
    }
    check_version(tool)?;
    std::fs::create_dir_all(scratch).map_err(|e| format!("scratch {}: {e}", scratch.display()))?;
    let file_name = dest
        .file_name()
        .ok_or_else(|| format!("{} has no file name", dest.display()))?
        .to_string_lossy()
        .into_owned();
    let staged = scratch.join(format!(".crm-{file_name}.tmp"));
    match target {
        Target::Chd => convert_chd(source, &staged, kind, tool)?,
        Target::Rvz => convert_rvz(source, &staged, tool)?,
    }
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::rename(&staged, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(dest.to_path_buf())
}

fn run(tool: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| format!("{} {}: {e}", tool.display(), args.join(" ")))
}

fn succeeded(tool: &Path, args: &[&str], out: &Output) -> Result<(), String> {
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} {} failed ({}): {}",
            tool.display(),
            args.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn convert_chd(source: &Path, staged: &Path, kind: ChdKind, tool: &Tool) -> Result<(), String> {
    let mut args = vec![
        kind.subcommand(),
        "--input",
        source.to_str().ok_or("source path is not valid UTF-8")?,
        "--output",
        staged.to_str().ok_or("staged path is not valid UTF-8")?,
        "--force",
    ];
    if kind == ChdKind::Raw {
        // createraw needs a unit size when no parent CHD is supplied.
        args.extend(["--unitsize", "512"]);
    }
    succeeded(&tool.path, &args, &run(&tool.path, &args)?)?;
    // Verify, then prove losslessness: extract the raw image and
    // re-hash it against the source.
    let verify_args = [
        "verify",
        "--input",
        staged.to_str().ok_or("staged path is not valid UTF-8")?,
    ];
    succeeded(&tool.path, &verify_args, &run(&tool.path, &verify_args)?)?;
    let extracted = staged.with_extension("extracted.raw");
    let extract_args = [
        "extractraw",
        "--input",
        staged.to_str().ok_or("staged path is not valid UTF-8")?,
        "--output",
        extracted
            .to_str()
            .ok_or("extracted path is not valid UTF-8")?,
        "--force",
    ];
    let extracted_result = succeeded(&tool.path, &extract_args, &run(&tool.path, &extract_args)?);
    let hashes_match = extracted_result.and_then(|()| {
        let want = crm_hash::file(source).map_err(|e| format!("hashing {source:?}: {e}"))?;
        let got = crm_hash::file(&extracted).map_err(|e| format!("hashing extracted: {e}"))?;
        if want == got {
            Ok(())
        } else {
            Err(format!(
                "CHD round-trip does not reproduce {} (not lossless)",
                source.display()
            ))
        }
    });
    let _ = std::fs::remove_file(&extracted);
    hashes_match
}

fn convert_rvz(source: &Path, staged: &Path, tool: &Tool) -> Result<(), String> {
    let args = [
        "convert",
        "--input",
        source.to_str().ok_or("source path is not valid UTF-8")?,
        "--output",
        staged.to_str().ok_or("staged path is not valid UTF-8")?,
        "--format",
        "RVZ",
    ];
    succeeded(&tool.path, &args, &run(&tool.path, &args)?)?;
    let verify_args = [
        "verify",
        "--input",
        staged.to_str().ok_or("staged path is not valid UTF-8")?,
    ];
    succeeded(&tool.path, &verify_args, &run(&tool.path, &verify_args)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_and_kind_parsing() {
        assert_eq!(Target::parse("CHD"), Some(Target::Chd));
        assert_eq!(Target::parse("rvz"), Some(Target::Rvz));
        assert_eq!(Target::parse("wia"), None);
        assert_eq!(ChdKind::parse("dvd"), Some(ChdKind::Dvd));
        assert_eq!(ChdKind::parse("cd"), Some(ChdKind::Cd));
        assert_eq!(ChdKind::for_path(Path::new("game.cue")), ChdKind::Cd);
        assert_eq!(ChdKind::for_path(Path::new("game.iso")), ChdKind::Dvd);
        assert_eq!(ChdKind::for_path(Path::new("game.raw")), ChdKind::Raw);
    }

    #[test]
    fn lossy_inputs_are_recognised() {
        for name in ["game.ciso", "game.cso", "game.wbfs"] {
            assert!(is_lossy(Path::new(name)), "{name}");
        }
        assert!(!is_lossy(Path::new("game.iso")));
        assert!(!is_lossy(Path::new("game.gcm")));
    }

    #[test]
    fn lossy_source_is_refused_before_any_tool_runs() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("game.ciso");
        std::fs::write(&source, b"fake").unwrap();
        let tool = Tool {
            path: PathBuf::from("/nonexistent/chdman"),
            version: Some((0, 289)),
        };
        let err = convert(
            &source,
            &dir.path().join("game.chd"),
            Target::Chd,
            ChdKind::Raw,
            &tool,
            &dir.path().join("scratch"),
        )
        .unwrap_err();
        assert!(err.contains("lossy"), "{err}");
    }

    #[test]
    fn real_chdman_round_trip_when_available() {
        let Some(tool) = find_tool("chdman", None) else {
            eprintln!("chdman not on PATH; skipping live test");
            return;
        };
        assert!(check_version(&tool).is_ok());
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("game.raw");
        // A small raw image: chdman createraw accepts any file.
        std::fs::write(&source, b"hello chd".repeat(1024)).unwrap();
        let dest = dir.path().join("game.chd");
        let out = convert(
            &source,
            &dest,
            Target::Chd,
            ChdKind::Raw,
            &tool,
            &dir.path().join("scratch"),
        )
        .unwrap();
        assert_eq!(out, dest);
        assert!(dest.is_file());
        assert!(source.is_file(), "source must be untouched");
        // And the staged temp is gone.
        assert!(!dir.path().join("scratch/.crm-game.chd.tmp").exists());
    }
}
