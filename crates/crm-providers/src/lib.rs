//! Network: DAT fetch/update and artwork providers.
//!
//! Hard rules baked into this crate's design:
//! * DAT-o-Matic download pages must NEVER be scraped (ToS gate + multi-day
//!   IP ban); No-Intro arrives by manual import, header XMLs from public
//!   mirrors only.
//! * Redump (redump.info) downloads are login-free and auto-updatable.
//! * The libretro-database GitHub mirror is scriptable via raw URLs.
//! * Polite user-agent, every fetched answer verified (parse) before it
//!   replaces an installed DAT, previous file kept as `.dat.old`.
//!
//! Art providers and the TUI are deferred; this crate currently fetches
//! DATs only.

#![forbid(unsafe_code)]

pub mod art;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crm_core::dat::DatGroup;

const USER_AGENT: &str = concat!("crm/", env!("CARGO_PKG_VERSION"), " (DAT fetch)");
const REDUMP_BASE: &str = "https://redump.info/datfile";
const LIBRETRO_BASE: &str =
    "https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/no-intro";

/// Where a DAT comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Redump per-system zip: `https://redump.info/datfile/<code>`.
    Redump { code: String },
    /// libretro-database mirror: `.../master/dat/<official name>.dat`.
    Libretro { official_name: String },
}

impl Source {
    /// Destination file name in the dats dir, matching the
    /// `<group>-<system>` discovery convention.
    pub fn dest_name(&self) -> String {
        match self {
            Source::Redump { code } => format!("redump-{}.dat", code.to_ascii_lowercase()),
            Source::Libretro { official_name } => {
                let slug = official_name
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|part| !part.is_empty())
                    .map(|part| part.to_ascii_lowercase())
                    .collect::<Vec<_>>()
                    .join("-");
                format!("libretro-{slug}.dat")
            }
        }
    }

    /// Group the DAT declares itself to be.
    pub fn group(&self) -> DatGroup {
        match self {
            Source::Redump { .. } => DatGroup::Redump,
            Source::Libretro { .. } => DatGroup::Libretro,
        }
    }

    pub fn url(&self) -> String {
        match self {
            Source::Redump { code } => format!("{REDUMP_BASE}/{}", code.trim_start_matches('/')),
            Source::Libretro { official_name } => {
                format!("{LIBRETRO_BASE}/{}.dat", percent_encode(official_name))
            }
        }
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Outcome of a fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchReport {
    /// Where the new DAT was installed.
    pub installed: PathBuf,
    /// Previous file, renamed to `*.dat.old`, if one was replaced.
    pub previous: Option<PathBuf>,
    /// Release count in the new DAT.
    pub releases: usize,
    /// Header version, when the DAT declares one.
    pub version: Option<String>,
}

fn http_get(url: &str) -> Result<Vec<u8>, String> {
    let response = ureq::Agent::new()
        .get(url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("GET {url}: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("reading {url}: {e}"))?;
    Ok(bytes)
}

/// Fetch `source` and install it in `dat_dir` (docs/03 §9 lifecycle):
/// download → verify it parses → stage in scratch → compare with the
/// installed file → atomic replace, keeping the old file as `.dat.old`.
/// A fetched DAT that is not newer than the installed one is refused.
pub fn fetch(source: &Source, dat_dir: &Path, scratch: &Path) -> Result<FetchReport, String> {
    std::fs::create_dir_all(dat_dir).map_err(|e| format!("{}: {e}", dat_dir.display()))?;
    std::fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let bytes = http_get(&source.url())?;
    let dat_bytes = match source {
        Source::Redump { .. } => extract_first_xml(&bytes)?,
        Source::Libretro { .. } => bytes,
    };
    let parsed = crm_dat::load(dat_bytes.as_slice(), source.group())
        .map_err(|e| format!("fetched DAT does not parse: {e}"))?;
    let dest = dat_dir.join(source.dest_name());
    if let Some(old) = installed_dat(&dest)? {
        if !is_newer(&parsed, &old) {
            return Err(format!(
                "{} is already at least as new as the fetched DAT ({} releases, version {:?}); refusing to replace",
                dest.display(),
                old.releases.len(),
                old.set.version
            ));
        }
    }
    let staged = scratch.join(format!(".crm-{}.tmp", source.dest_name()));
    {
        let mut file =
            std::fs::File::create(&staged).map_err(|e| format!("{}: {e}", staged.display()))?;
        file.write_all(&dat_bytes)
            .map_err(|e| format!("{}: {e}", staged.display()))?;
        file.sync_all()
            .map_err(|e| format!("sync {}: {e}", staged.display()))?;
    }
    let previous = if dest.exists() {
        let backup = dest.with_extension("dat.old");
        std::fs::rename(&dest, &backup)
            .map_err(|e| format!("backing up {}: {e}", dest.display()))?;
        Some(backup)
    } else {
        None
    };
    if let Err(e) = std::fs::rename(&staged, &dest) {
        // Roll back the backup so a failed install leaves the old DAT.
        if let Some(backup) = &previous {
            let _ = std::fs::rename(backup, &dest);
        }
        return Err(format!("installing {}: {e}", dest.display()));
    }
    Ok(FetchReport {
        installed: dest,
        previous,
        releases: parsed.releases.len(),
        version: parsed.set.version.clone(),
    })
}

/// Result of a metadata DAT fetch.
#[derive(Debug, Default)]
pub struct MetadatReport {
    pub fetched: Vec<PathBuf>,
    pub missing: Vec<String>,
}

/// Fetch the libretro-database metadat DATs for `official_name`
/// (developer/publisher/genre/releasemonth) into `dat_dir/metadat/`.
/// Each file is verified to parse before it is installed; a 404
/// (system has no such metadat) is recorded as missing, not an error.
pub fn fetch_metadat(official_name: &str, dat_dir: &Path) -> Result<MetadatReport, String> {
    let dest_dir = dat_dir.join("metadat");
    std::fs::create_dir_all(&dest_dir).map_err(|e| format!("{}: {e}", dest_dir.display()))?;
    let mut report = MetadatReport::default();
    for kind in ["developer", "publisher", "genre", "releasemonth"] {
        let url = format!("{LIBRETRO_BASE}/metadat/{kind}/{official_name}.dat");
        let dest = dest_dir.join(format!("{kind}-{official_name}.dat"));
        match http_get(&url) {
            Ok(bytes) => {
                crm_dat::load(bytes.as_slice(), DatGroup::Libretro)
                    .map_err(|e| format!("{url}: fetched file does not parse: {e}"))?;
                std::fs::write(&dest, &bytes).map_err(|e| format!("{}: {e}", dest.display()))?;
                report.fetched.push(dest);
            }
            Err(e) if e.contains("404") => report.missing.push(kind.to_string()),
            Err(e) => return Err(e),
        }
    }
    Ok(report)
}

/// Redump serves a zip containing the DAT; extract the first
/// `.xml` or `.dat` member. (Uses the `zip` crate directly rather than
/// crm-archive's listing, which is built for ROM containers.)
fn extract_first_xml(zip_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes))
        .map_err(|e| format!("fetched payload is not a zip: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("zip member {i}: {e}"))?;
        let lower = entry.name().to_ascii_lowercase();
        if lower.ends_with(".xml") || lower.ends_with(".dat") {
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("reading zip member: {e}"))?;
            return Ok(buf);
        }
    }
    Err("fetched zip contains no .xml/.dat DAT".into())
}

fn installed_dat(path: &Path) -> Result<Option<crm_core::dat::Dat>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    crm_dat::load(file, DatGroup::Custom("installed".into()))
        .map(Some)
        .map_err(|e| format!("installed {} does not parse: {e}", path.display()))
}

/// Is `new` strictly newer than `old`? Numeric-dotted version compare
/// when both declare a version; otherwise release count.
fn is_newer(new: &crm_core::dat::Dat, old: &crm_core::dat::Dat) -> bool {
    match (&new.set.version, &old.set.version) {
        (Some(n), Some(o)) if version_cmp(n, o).is_some() => {
            version_cmp(n, o) == Some(std::cmp::Ordering::Greater)
        }
        _ => new.releases.len() > old.releases.len(),
    }
}

fn version_cmp(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let parse = |v: &str| -> Option<Vec<u32>> {
        v.split(['.', ' ', '-'])
            .map(|p| p.parse::<u32>().ok())
            .collect()
    };
    let (a, b) = (parse(a)?, parse(b)?);
    Some(a.cmp(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dest_names_follow_the_discovery_convention() {
        assert_eq!(
            Source::Redump { code: "PSX".into() }.dest_name(),
            "redump-psx.dat"
        );
        assert_eq!(
            Source::Libretro {
                official_name: "Nintendo - Super Nintendo Entertainment System".into()
            }
            .dest_name(),
            "libretro-nintendo-super-nintendo-entertainment-system.dat"
        );
    }

    #[test]
    fn libretro_url_percent_encodes_the_official_name() {
        let url = Source::Libretro {
            official_name: "Nintendo - Super Nintendo Entertainment System".into(),
        }
        .url();
        assert_eq!(
            url,
            "https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/no-intro/Nintendo%20-%20Super%20Nintendo%20Entertainment%20System.dat"
        );
    }

    #[test]
    fn version_compare_is_numeric_not_lexicographic() {
        assert_eq!(
            version_cmp("2026.11.14", "2026.9.1"),
            Some(std::cmp::Ordering::Greater)
        );
        assert_eq!(
            version_cmp("1.10", "1.9"),
            Some(std::cmp::Ordering::Greater)
        );
        assert_eq!(version_cmp("v2", "1"), None);
    }

    #[test]
    fn newer_decision_uses_version_when_present() {
        use crm_core::dat::{Dat, DatSet};
        let mk = |version: &str, _n: usize| Dat {
            set: {
                let mut s = DatSet::unknown(DatGroup::Redump);
                s.version = Some(version.into());
                s
            },
            releases: vec![],
        };
        let mut old = mk("2026.1", 0);
        let mut new = mk("2026.2", 0);
        assert!(is_newer(&new, &old));
        std::mem::swap(&mut old, &mut new);
        assert!(!is_newer(&new, &old));
    }

    #[test]
    fn extract_first_xml_picks_the_xml_member() {
        let mut buf = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            zip.start_file("notes.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"not a dat").unwrap();
            zip.start_file("game.xml", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"<datafile/>").unwrap();
            zip.finish().unwrap();
        }
        // ZipWriter over Cursor borrows buf; the bytes are in `buf` now.
        assert_eq!(extract_first_xml(&buf).unwrap(), b"<datafile/>");
    }
}
