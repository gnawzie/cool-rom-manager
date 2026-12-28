//! Artwork: libretro-thumbnails (Tier A, DAT-name-keyed).
//!
//! One GitHub tree-API call indexes a per-system repo; only matching
//! images are then fetched from `raw.githubusercontent.com`. Duplicate
//! entries are git symlink blobs — followed to their target and the
//! final URL recorded in the report. Downloaded files are a cache:
//! existing files are never re-fetched.
//!
//! Layout (docs/05 §4): `library/<system>/artwork/{box,logo,screenshot,
//! title}/<Entry Name>.png`, directly consumable by RetroArch / ES-DE.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine;
use serde::Deserialize;

const API_BASE: &str = "https://api.github.com/repos/libretro-thumbnails";
const RAW_BASE: &str = "https://raw.githubusercontent.com/libretro-thumbnails";

/// Art kinds and their upstream folder / local directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtKind {
    Boxart,
    Logo,
    Screenshot,
    Title,
}

impl ArtKind {
    pub fn parse(s: &str) -> Option<ArtKind> {
        match s.to_ascii_lowercase().as_str() {
            "box" | "boxart" | "boxarts" => Some(ArtKind::Boxart),
            "logo" | "logos" => Some(ArtKind::Logo),
            "screenshot" | "snaps" => Some(ArtKind::Screenshot),
            "title" | "titles" => Some(ArtKind::Title),
            _ => None,
        }
    }

    fn upstream_dir(self) -> &'static str {
        match self {
            ArtKind::Boxart => "Named_Boxarts",
            ArtKind::Logo => "Named_Logos",
            ArtKind::Screenshot => "Named_Snaps",
            ArtKind::Title => "Named_Titles",
        }
    }

    fn local_dir(self) -> &'static str {
        match self {
            ArtKind::Boxart => "box",
            ArtKind::Logo => "logo",
            ArtKind::Screenshot => "screenshot",
            ArtKind::Title => "title",
        }
    }

    pub fn all() -> [ArtKind; 4] {
        [
            ArtKind::Boxart,
            ArtKind::Logo,
            ArtKind::Screenshot,
            ArtKind::Title,
        ]
    }
}

/// The libretro-thumbnails repo name for a DAT official system name:
/// `"Nintendo - Super Nintendo Entertainment System"` →
/// `Nintendo_-_Super_Nintendo_Entertainment_System`.
pub fn repo_for(official_name: &str) -> String {
    official_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The Name Map: characters libretro-thumbnails replaces with `_` in
/// DAT names.
pub fn name_map(name: &str) -> String {
    name.chars()
        .map(|c| {
            if matches!(c, '&' | '/' | ':' | '<' | '>' | '?' | '\\' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct TreeResponse {
    tree: Vec<TreeEntry>,
}

#[derive(Debug, Deserialize)]
struct TreeEntry {
    #[serde(rename = "type")]
    kind: String,
    path: String,
}

#[derive(Debug, Deserialize)]
struct ContentsResponse {
    #[serde(rename = "type")]
    kind: String,
    /// Base64-encoded file content; for symlinks this is the target path.
    content: String,
}

/// One fetched artwork file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtFetch {
    /// DAT entry name it belongs to.
    pub entry: String,
    pub kind: ArtKind,
    pub path: PathBuf,
    /// Final URL the bytes came from (symlink targets resolved).
    pub url: String,
}

/// Outcome of an art fetch pass.
#[derive(Debug, Clone, Default)]
pub struct ArtReport {
    pub fetched: Vec<ArtFetch>,
    /// `(entry, kind)` pairs with no upstream artwork.
    pub missing: Vec<(String, ArtKind)>,
    /// Already present on disk; not re-fetched.
    pub cached: Vec<PathBuf>,
}

/// Fetch artwork for `entry_names` (DAT names) of `repo` into
/// (GitHub API calls use `GITHUB_TOKEN` when set; raw downloads do not.)
/// `art_dir`, for each of `kinds`.
pub fn fetch_art(
    repo: &str,
    entry_names: &[String],
    kinds: &[ArtKind],
    art_dir: &Path,
) -> Result<ArtReport, String> {
    let index = build_index(repo)?;
    let mut report = ArtReport::default();
    for kind in kinds {
        let dir = art_dir.join(kind.local_dir());
        for entry in entry_names {
            let mapped = format!("{}.png", name_map(entry));
            let dest = dir.join(&mapped);
            if dest.is_file() {
                report.cached.push(dest);
                continue;
            }
            let upstream_path = format!("{}/{mapped}", kind.upstream_dir());
            let Some(is_symlink) = index.get(&upstream_path) else {
                report.missing.push((entry.clone(), *kind));
                continue;
            };
            let final_url = if *is_symlink {
                resolve_symlink(repo, &upstream_path)?
            } else {
                format!("{RAW_BASE}/{repo}/master/{upstream_path}")
            };
            let bytes = http_get(&final_url)?;
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let mut file =
                std::fs::File::create(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            file.write_all(&bytes)
                .map_err(|e| format!("{}: {e}", dest.display()))?;
            report.fetched.push(ArtFetch {
                entry: entry.clone(),
                kind: *kind,
                path: dest,
                url: final_url,
            });
        }
    }
    Ok(report)
}

/// Path → symlink flag for every blob in the repo, from one tree call.
fn build_index(repo: &str) -> Result<HashMap<String, bool>, String> {
    // Value: whether the blob is a git symlink.
    let url = format!("{API_BASE}/{repo}/git/trees/master?recursive=1");
    let mut request = ureq::Agent::new()
        .get(&url)
        .set("User-Agent", super::USER_AGENT);
    if let Ok(token) = std::env::var("GITHUB_TOKEN") {
        if !token.is_empty() {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
    }
    let response = request.call().map_err(|e| format!("GET {url}: {e}"))?;
    let mut body = String::new();
    response
        .into_reader()
        .read_to_string(&mut body)
        .map_err(|e| format!("reading {url}: {e}"))?;
    let parsed: TreeResponse =
        serde_json::from_str(&body).map_err(|e| format!("parsing {url}: {e}"))?;
    let mut index = HashMap::new();
    for entry in parsed.tree {
        if entry.kind == "blob" {
            index.insert(entry.path, false);
        } else if entry.kind == "symlink" {
            index.insert(entry.path, true);
        }
    }
    Ok(index)
}

/// If `path` is a symlink, read its target through the contents API and
/// return the raw URL of the target; otherwise the raw URL of `path`.
fn resolve_symlink(repo: &str, path: &str) -> Result<String, String> {
    // The index marks symlinks, but resolve_symlink is called with the
    // path only; probe the contents API (cheap, and the only way to know
    // a blob's target without a second index pass).
    let api_url = format!("{API_BASE}/{repo}/contents/{path}");
    let mut request = ureq::Agent::new()
        .get(&api_url)
        .set("User-Agent", super::USER_AGENT);
    if let Ok(token) = std::env::var("GITHUB_TOKEN") {
        if !token.is_empty() {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
    }
    let response = request.call().map_err(|e| format!("GET {api_url}: {e}"))?;
    let mut body = String::new();
    response
        .into_reader()
        .read_to_string(&mut body)
        .map_err(|e| format!("reading {api_url}: {e}"))?;
    let parsed: ContentsResponse =
        serde_json::from_str(&body).map_err(|e| format!("parsing {api_url}: {e}"))?;
    if parsed.kind == "symlink" {
        let target = base64::engine::general_purpose::STANDARD
            .decode(parsed.content.trim_end_matches('\n'))
            .map_err(|e| format!("decoding symlink {path}: {e}"))?;
        let target = String::from_utf8(target).map_err(|e| format!("symlink {path}: {e}"))?;
        // Targets are repo-relative (../Named_Boxarts/x.png); normalise.
        let resolved = normalise_path(&format!("{path}/../{target}"));
        Ok(format!("{RAW_BASE}/{repo}/master/{resolved}"))
    } else {
        Ok(format!("{RAW_BASE}/{repo}/master/{path}"))
    }
}

/// Resolve `.`/`..` segments in a slash-separated path lexically.
fn normalise_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn http_get(url: &str) -> Result<Vec<u8>, String> {
    let response = ureq::Agent::new()
        .get(url)
        .set("User-Agent", super::USER_AGENT)
        .call()
        .map_err(|e| format!("GET {url}: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("reading {url}: {e}"))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_name_from_official_system_name() {
        assert_eq!(
            repo_for("Nintendo - Super Nintendo Entertainment System"),
            "Nintendo_-_Super_Nintendo_Entertainment_System"
        );
        assert_eq!(repo_for("Sega - Dreamcast"), "Sega_-_Dreamcast");
    }

    #[test]
    fn name_map_replaces_hostile_characters() {
        assert_eq!(
            name_map("Game: The &/ Sequel? <Deluxe> | \\"),
            "Game_ The __ Sequel_ _Deluxe_ _ _"
        );
        assert_eq!(name_map("Plain (USA)"), "Plain (USA)");
    }

    #[test]
    fn kind_parsing_and_dirs() {
        assert_eq!(ArtKind::parse("boxarts"), Some(ArtKind::Boxart));
        assert_eq!(ArtKind::parse("snaps"), Some(ArtKind::Screenshot));
        assert_eq!(ArtKind::parse("titles"), Some(ArtKind::Title));
        assert_eq!(ArtKind::parse("marquee"), None);
        assert_eq!(ArtKind::Boxart.local_dir(), "box");
        assert_eq!(ArtKind::Screenshot.upstream_dir(), "Named_Snaps");
    }

    #[test]
    fn path_normalisation_handles_dotdot() {
        assert_eq!(
            normalise_path("Named_Boxarts/../Named_Boxarts/Other.png"),
            "Named_Boxarts/Other.png"
        );
    }
}
