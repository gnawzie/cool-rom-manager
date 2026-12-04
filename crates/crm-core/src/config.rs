//! Configuration model — the TOML sketch from docs/02-architecture.md.
//!
//! TOML rather than the Description's `config.json` because a hand-edited file
//! needs comments (docs/06-design-review.md §11).
//!
//! This module only *describes* config. Loading (file discovery, env overrides)
//! happens in the CLI/store layers; [`Config::validate`] is pure so a bad
//! config is rejected before anything touches the filesystem.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    #[serde(default)]
    pub general: General,
    /// Written in TOML as `[[source]]` (array-of-tables, singular) — matching
    /// the documented config sketch exactly.
    #[serde(default, rename = "source")]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub systems: BTreeMap<String, SystemConfig>,
    #[serde(default)]
    pub export: ExportConfig,
    #[serde(default)]
    pub art: ArtConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct General {
    /// Library root, relative to the config file unless absolute.
    pub library: PathBuf,
    /// Scratch dir for extraction/conversion I/O (FR-CONV-4). `TMPDIR` honoured
    /// by the loader, not here.
    pub scratch: Option<PathBuf>,
    /// Keep `<name>.dat.old` when a DAT is replaced (Description's storage scheme).
    pub delete_old_dats: bool,
}

impl Default for General {
    fn default() -> Self {
        General {
            library: PathBuf::from("library"),
            scratch: None,
            // Default false: an old DAT is the only record of what the library
            // was built against, so keeping it is the safe default (FR-DAT-3).
            delete_old_dats: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceMode {
    /// Copy into the library; sources stay intact until the user sweeps them.
    Copy,
    /// Copy + verify + quarantine the original (never a best-effort rename).
    Move,
}

impl Default for SourceMode {
    fn default() -> Self {
        // Decided 2026-12-01 (docs/06 §15.1): copy by default.
        SourceMode::Copy
    }
}

/// One dirty directory to scan, optionally pinned to a system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    /// System ids this source may contain. Empty = any configured system.
    #[serde(default)]
    pub systems: Vec<String>,
    /// System whose DAT is authoritative here; mismatches become `Misplaced`.
    #[serde(default)]
    pub strict_dat: Option<String>,
    #[serde(default)]
    pub mode: SourceMode,
}

/// Per-system DAT tiering and storage policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemConfig {
    /// Primary (modern) DAT group: `nointro` or `redump` in practice.
    #[serde(default)]
    pub primary: Option<GroupRef>,
    /// Legacy tier (GoodTools), opt-in per system (docs/06 §15.5).
    #[serde(default)]
    pub legacy: Option<LegacyRef>,
    /// Store all accepted versions of a game in one archive (FR-LIB-3).
    #[serde(default)]
    pub merge: bool,
    /// `keep` (DAT-exact bytes, FR-DAT-8) or a target format for conversion.
    #[serde(default)]
    pub canonical_format: Option<String>,
    /// Convert disc images to this format (FR-CONV-1).
    #[serde(default)]
    pub convert_to: Option<String>,
    /// Library directory name; default is the primary DAT's official name.
    #[serde(default)]
    pub directory: Option<String>,
    /// Display name for reports/TUI; freezes the user's choice.
    #[serde(default)]
    pub display_name: Option<String>,
}

impl Default for SystemConfig {
    fn default() -> Self {
        SystemConfig {
            primary: None,
            legacy: None,
            merge: false,
            canonical_format: None,
            convert_to: None,
            directory: None,
            display_name: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupRef {
    /// DAT group id, e.g. `nointro`, `redump`.
    pub group: String,
    /// Optional DAT file/name within that group.
    #[serde(default)]
    pub dat: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyRef {
    #[serde(default = "default_legacy_group")]
    pub group: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_legacy_group() -> String {
    "goodtools".into()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ExportConfig {
    /// Highest priority first; 1G1R picks the first match.
    pub region_priority: Vec<String>,
    /// Devstatus exclusions applied to every export (FR-EXP-2).
    pub exclude: Vec<String>,
    /// Include BIOS entries in exports.
    pub include_bios: bool,
}

impl Default for ExportConfig {
    fn default() -> Self {
        ExportConfig {
            region_priority: ["USA", "World", "Europe", "Japan"].iter().map(|s| s.to_string()).collect(),
            exclude: ["prototype", "beta"].into_iter().map(String::from).collect(),
            include_bios: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ArtConfig {
    pub providers: Vec<String>,
}

impl Default for ArtConfig {
    fn default() -> Self {
        ArtConfig { providers: vec!["libretro-thumbnails".into()] }
    }
}

impl Config {
    /// Pure validation: reject configs that would cause surprising behaviour
    /// before any stage runs. Deliberately strict about unknown fields (they
    /// come from `deny_unknown_fields` at parse time).
    pub fn validate(&self) -> Result<()> {
        if self.sources.is_empty() {
            return Err(Error::Config { reason: "no [[source]] blocks configured".into() });
        }
        if self.general.library.as_os_str().is_empty() {
            return Err(Error::Config { reason: "general.library is empty".into() });
        }
        let mut seen = std::collections::HashSet::new();
        for (i, src) in self.sources.iter().enumerate() {
            if src.path.as_os_str().is_empty() {
                return Err(Error::Config { reason: format!("sources[{i}].path is empty") });
            }
            // Two sources on the same path would double-process everything and
            // make duplicate verdicts meaningless.
            if !seen.insert(src.path.clone()) {
                return Err(Error::Config { reason: format!("sources[{i}] duplicates an earlier path") });
            }
            for sys in src.systems.iter().chain(src.strict_dat.iter()) {
                if !self.systems.contains_key(sys) {
                    return Err(Error::Config {
                        reason: format!("source {:?} references unknown system {sys:?}", src.path),
                    });
                }
            }
        }
        for (id, sys) in &self.systems {
            if let Some(legacy) = &sys.legacy {
                if sys.primary.is_none() {
                    return Err(Error::Config {
                        reason: format!("systems.{id} has a legacy tier but no primary DAT")
                            .into(),
                    });
                }
                if !legacy.enabled {
                    continue;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sketch from docs/02-architecture.md, verbatim, must parse.
    const DOC_EXAMPLE: &str = r#"
[general]
library = "library"
scratch = "/tmp/cool-rom-manager"
delete_old_dats = false

[[source]]
path = "S:/dirty/imports-2026"
systems = ["snes", "gb"]
strict_dat = "snes"
mode = "copy"

[systems.snes]
primary = { group = "nointro" }
legacy = { group = "goodtools", enabled = true }
merge = true
canonical_format = "keep"

[systems.gb]
primary = { group = "nointro" }

[systems.psx]
primary = { group = "redump" }
convert_to = "chd"

[export]
region_priority = ["USA", "World", "Europe", "Japan"]
exclude = ["prototype", "beta"]

[art]
providers = ["libretro-thumbnails"]
"#;

    #[test]
    fn parses_the_documented_example() {
        let cfg: Config = toml::from_str(DOC_EXAMPLE).expect("doc example must parse");
        assert_eq!(cfg.sources.len(), 1);
        assert_eq!(cfg.sources[0].mode, SourceMode::Copy);
        assert_eq!(cfg.sources[0].strict_dat.as_deref(), Some("snes"));
        assert!(cfg.systems["snes"].merge);
        assert_eq!(cfg.systems["snes"].legacy.as_ref().unwrap().group, "goodtools");
        assert_eq!(cfg.systems["psx"].convert_to.as_deref(), Some("chd"));
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn defaults_are_the_safe_ones() {
        let cfg: Config = toml::from_str("[[source]]\npath = \"/tmp/x\"\n").unwrap();
        assert_eq!(cfg.sources[0].mode, SourceMode::Copy);
        assert!(!cfg.general.delete_old_dats);
        assert_eq!(cfg.general.library, PathBuf::from("library"));
        assert_eq!(cfg.export.region_priority[0], "USA");
        assert!(!cfg.export.include_bios);
        assert_eq!(cfg.art.providers, vec!["libretro-thumbnails"]);
    }

    #[test]
    fn unknown_keys_are_rejected_not_ignored() {
        // A typo'd key that is silently ignored would change behaviour invisibly.
        let err = toml::from_str::<Config>("[general]\nlibary = \"x\"").unwrap_err();
        assert!(err.to_string().contains("libary"), "{err}");
    }

    #[test]
    fn validate_rejects_unknown_system_and_duplicate_paths() {
        let mut cfg: Config = toml::from_str(
            "[[source]]\npath = \"/a\"\nsystems = [\"snes\"]\n[systems.gb]\n",
        )
        .unwrap();
        assert!(cfg.validate().is_err()); // snes not configured

        cfg.sources.clear();
        cfg.sources.push(Source {
            path: "/a".into(),
            systems: vec!["gb".into()],
            strict_dat: None,
            mode: SourceMode::Copy,
        });
        cfg.sources.push(Source {
            path: "/a".into(),
            systems: vec![],
            strict_dat: None,
            mode: SourceMode::Copy,
        });
        let err = cfg.validate().unwrap_err();
        assert!(err.to_string().contains("duplicates"), "{err}");
    }

    #[test]
    fn legacy_tier_requires_a_primary() {
        let cfg: Config = toml::from_str(
            r#"
[[source]]
path = "/a"
[systems.snes]
legacy = { group = "goodtools", enabled = true }
"#,
        )
        .unwrap();
        assert!(cfg.validate().is_err());
    }
}