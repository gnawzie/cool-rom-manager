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
    pub convert: ConvertConfig,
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
    /// Archive format for repacked library containers: `zip`, `7z` or
    /// `tar.xz` (GUI welcome + `crm merge`). Defaults to `7z`.
    #[serde(default = "default_archive_format")]
    pub archive_format: String,
    /// Convert disc images to `.chd` automatically on import when a
    /// system's `convert_to` is set (GUI welcome).
    #[serde(default)]
    pub autoconvert_chd: bool,
    /// Strip DAT-declared copier headers from headered dumps on import
    /// (FR-DAT-7; only when the DAT records a header size).
    #[serde(default)]
    pub autostrip_headers: bool,
}

fn default_archive_format() -> String {
    "7z".into()
}

impl Default for General {
    fn default() -> Self {
        General {
            library: PathBuf::from("library"),
            scratch: None,
            // Default false: an old DAT is the only record of what the library
            // was built against, so keeping it is the safe default (FR-DAT-3).
            delete_old_dats: false,
            archive_format: default_archive_format(),
            autoconvert_chd: false,
            autostrip_headers: false,
        }
    }
}

/// Copy by default — decided 2026-12-01 (docs/06 §15.1): a move is an explicit
/// per-source opt-in, never the default.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceMode {
    /// Copy into the library; sources stay intact until the user sweeps them.
    #[default]
    Copy,
    /// Copy + verify + quarantine the original (never a best-effort rename).
    Move,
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
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Optional DAT file/name within that group; see [`Config::dat_file`].
    #[serde(default)]
    pub dat: Option<String>,
}

fn default_legacy_group() -> String {
    "goodtools".into()
}

fn default_true() -> bool {
    true
}

/// Conversion tool locations (FR-CONV-2). Unset means "find on PATH".
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ConvertConfig {
    pub chdman: Option<PathBuf>,
    pub dolphin_tool: Option<PathBuf>,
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
            region_priority: ["USA", "World", "Europe", "Japan"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            exclude: ["prototype", "beta"]
                .into_iter()
                .map(String::from)
                .collect(),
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
        ArtConfig {
            providers: vec!["libretro-thumbnails".into()],
        }
    }
}

impl Config {
    /// Read, parse and validate a config file. Relative paths inside the
    /// config are left as written; resolving them against the config file's
    /// directory is the caller's job (the CLI resolves `general.library`
    /// the same way it resolves `--library`).
    pub fn load(path: &std::path::Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::io(format!("config {}", path.display()), e))?;
        let cfg: Config = toml::from_str(&text).map_err(|e| Error::Config {
            reason: format!("{}: {e}", path.display()),
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Resolve the primary DAT for `system` to a file under `dats_dir`
    /// (the `dats/` directory next to the config file) and its group id.
    ///
    /// If `primary.dat` is set it is taken literally: absolute paths are
    /// used as-is, anything else is joined onto `dats_dir` (so
    /// `dat = "snes/nointro-snes.dat"` looks in `dats/snes/`).
    /// Otherwise the file is discovered by the `<group>-<system>` stem
    /// convention — `nointro-snes.dat`, `nointro-snes-libretro.dat`, …
    /// searched first flat in `dats_dir`, then in `dats_dir/<system>/`.
    /// Exactly one candidate must exist: zero or several are errors, never
    /// guesses, and the message says how to pin the file with `dat`.
    pub fn dat_file(&self, dats_dir: &std::path::Path, system: &str) -> Result<(PathBuf, String)> {
        let sys = self.system(system)?;
        let primary = sys.primary.as_ref().ok_or_else(|| Error::Config {
            reason: format!("systems.{system} has no primary DAT"),
        })?;
        resolve_ref(
            dats_dir,
            system,
            &primary.group,
            primary.dat.as_deref(),
            "primary",
        )
    }

    /// Resolve the legacy DAT for `system`, or `None` when the system has
    /// no legacy tier or it is disabled. Same resolution rules as
    /// [`Config::dat_file`].
    pub fn legacy_dat_file(
        &self,
        dats_dir: &std::path::Path,
        system: &str,
    ) -> Result<Option<(PathBuf, String)>> {
        let sys = self.system(system)?;
        match &sys.legacy {
            Some(legacy) if legacy.enabled => resolve_ref(
                dats_dir,
                system,
                &legacy.group,
                legacy.dat.as_deref(),
                "legacy",
            )
            .map(Some),
            _ => Ok(None),
        }
    }

    fn system(&self, id: &str) -> Result<&SystemConfig> {
        self.systems.get(id).ok_or_else(|| Error::Config {
            reason: format!("unknown system {id:?} in config"),
        })
    }

    /// Validate and write this config to `path` atomically: serialize to a
    /// sibling temp file, then rename over the target, so a crash mid-write
    /// never leaves a half-written config. An invalid config is rejected
    /// before anything is written, so a bad save can never clobber a good
    /// file. Round-trips through [`Config::load`] by construction.
    pub fn save(&self, path: &std::path::Path) -> Result<()> {
        self.validate()?;
        let text = toml::to_string_pretty(self).map_err(|e| Error::Config {
            reason: format!("serializing config for {}: {e}", path.display()),
        })?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::io(format!("config dir {}", parent.display()), e))?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)
            .map_err(|e| Error::io(format!("config {}", tmp.display()), e))?;
        std::fs::rename(&tmp, path).map_err(|e| Error::io(format!("config {}", path.display()), e))
    }

    /// Pure validation: reject configs that would cause surprising behaviour
    /// before any stage runs. Deliberately strict about unknown fields (they
    /// come from `deny_unknown_fields` at parse time).
    pub fn validate(&self) -> Result<()> {
        // Sources are optional: a fresh welcome config has none until
        // the user adds a system and points it at a directory.
        if !matches!(
            self.general.archive_format.as_str(),
            "zip" | "7z" | "tar.xz"
        ) {
            return Err(Error::Config {
                reason: format!(
                    "general.archive_format {:?} is not zip, 7z or tar.xz",
                    self.general.archive_format
                ),
            });
        }
        if self.general.library.as_os_str().is_empty() {
            return Err(Error::Config {
                reason: "general.library is empty".into(),
            });
        }
        let mut seen = std::collections::HashSet::new();
        for (i, src) in self.sources.iter().enumerate() {
            if src.path.as_os_str().is_empty() {
                return Err(Error::Config {
                    reason: format!("sources[{i}].path is empty"),
                });
            }
            // Two sources on the same path would double-process everything and
            // make duplicate verdicts meaningless.
            if !seen.insert(src.path.clone()) {
                return Err(Error::Config {
                    reason: format!("sources[{i}] duplicates an earlier path"),
                });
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
            if let Some(primary) = &sys.primary {
                if primary.group.is_empty() {
                    return Err(Error::Config {
                        reason: format!("systems.{id}.primary.group is empty"),
                    });
                }
            }
            if let Some(legacy) = &sys.legacy {
                if legacy.group.is_empty() {
                    return Err(Error::Config {
                        reason: format!("systems.{id}.legacy.group is empty"),
                    });
                }
                if sys.primary.is_none() {
                    return Err(Error::Config {
                        reason: format!("systems.{id} has a legacy tier but no primary DAT"),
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

fn resolve_ref(
    dats_dir: &std::path::Path,
    system: &str,
    group: &str,
    dat: Option<&str>,
    tier: &str,
) -> Result<(PathBuf, String)> {
    if let Some(dat) = dat {
        let path = PathBuf::from(dat);
        return Ok((
            if path.is_absolute() {
                path
            } else {
                dats_dir.join(path)
            },
            group.to_string(),
        ));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    let subdir = dats_dir.join(system);
    for dir in [dats_dir, &subdir] {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            // `<group>-<system>` stem prefix, case-insensitive: matches both
            // `nointro-snes.dat` and `nointro-snes-libretro.dat`.
            let want = format!("{group}-{system}").to_ascii_lowercase();
            if stem.to_ascii_lowercase().starts_with(&want) {
                candidates.push(path);
            }
        }
    }
    candidates.sort();
    match candidates.len() {
        1 => Ok((candidates.into_iter().next().unwrap(), group.to_string())),
        0 => Err(Error::Config {
            reason: format!(
                "no {tier} DAT for system {system:?} (group {group:?}) in {} or {}/: \
                 expected a file named `{group}-{system}.*`, or set {tier}.dat in the config",
                dats_dir.display(),
                dats_dir.join(system).display()
            ),
        }),
        _ => Err(Error::Config {
            reason: format!(
                "several {tier} DAT candidates for system {system:?} (group {group:?}): \
                 {}, or set {tier}.dat in the config",
                candidates
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }),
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
        assert_eq!(
            cfg.systems["snes"].legacy.as_ref().unwrap().group,
            "goodtools"
        );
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
        let mut cfg: Config =
            toml::from_str("[[source]]\npath = \"/a\"\nsystems = [\"snes\"]\n[systems.gb]\n")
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
    fn load_reads_a_config_file_and_validates_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, DOC_EXAMPLE).unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.sources.len(), 1);
        assert_eq!(cfg.general.library, PathBuf::from("library"));
    }

    #[test]
    fn save_round_trips_through_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cfg: Config = toml::from_str(DOC_EXAMPLE).unwrap();
        cfg.save(&path).unwrap();
        assert!(
            !path.with_extension("toml.tmp").exists(),
            "temp file must be renamed away"
        );
        let reloaded = Config::load(&path).unwrap();
        assert_eq!(cfg, reloaded);
    }

    #[test]
    fn save_rejects_invalid_config_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "previous good file").unwrap();
        let mut bad = Config::default();
        bad.general.archive_format = "rar".into(); // not a supported format: invalid
        assert!(bad.save(&path).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "previous good file",
            "a rejected save must not clobber the existing file"
        );
    }

    #[test]
    fn load_rejects_missing_and_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Config::load(&dir.path().join("absent.toml")).is_err());
        let bad = dir.path().join("bad.toml");
        std::fs::write(
            &bad,
            "[[source]]\npath = \"/a\"\n[general]\nlibary = \"x\"\n",
        )
        .unwrap();
        assert!(Config::load(&bad).is_err(), "unknown keys are rejected");
    }

    const RESOLVE_CFG: &str = r#"
[[source]]
path = "/a"

[systems.snes]
primary = { group = "nointro" }
legacy = { group = "goodtools", enabled = true }

[systems.gb]
primary = { group = "libretro", dat = "gb/libretro-gb.rdb" }
legacy = { group = "goodtools", enabled = false }
"#;

    fn touch(path: &PathBuf) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    #[test]
    fn dat_file_discovers_by_group_system_stem() {
        let dir = tempfile::tempdir().unwrap();
        let dats = dir.path().join("dats");
        touch(&dats.join("nointro-snes.dat"));
        touch(&dats.join("nointro-gb.dat")); // different system: not a candidate
        touch(&dats.join("redump-snes.dat")); // different group: not a candidate
        let cfg: Config = toml::from_str(RESOLVE_CFG).unwrap();
        let (path, group) = cfg.dat_file(&dats, "snes").unwrap();
        assert_eq!(path, dats.join("nointro-snes.dat"));
        assert_eq!(group, "nointro");
    }

    #[test]
    fn dat_file_finds_per_system_subdirectory() {
        let dir = tempfile::tempdir().unwrap();
        let dats = dir.path().join("dats");
        touch(&dats.join("snes").join("nointro-snes-libretro.dat"));
        let cfg: Config = toml::from_str(RESOLVE_CFG).unwrap();
        assert_eq!(
            cfg.dat_file(&dats, "snes").unwrap().0,
            dats.join("snes").join("nointro-snes-libretro.dat")
        );
    }

    #[test]
    fn dat_file_explicit_dat_is_joined_or_absolute() {
        let dir = tempfile::tempdir().unwrap();
        let dats = dir.path().join("dats");
        let cfg: Config = toml::from_str(RESOLVE_CFG).unwrap();
        assert_eq!(
            cfg.dat_file(&dats, "gb").unwrap().0,
            dats.join("gb").join("libretro-gb.rdb")
        );
        let mut cfg2: Config = toml::from_str(RESOLVE_CFG).unwrap();
        cfg2.systems
            .get_mut("gb")
            .unwrap()
            .primary
            .as_mut()
            .unwrap()
            .dat = Some("/elsewhere/gb.rdb".into());
        assert_eq!(
            cfg2.dat_file(&dats, "gb").unwrap().0,
            PathBuf::from("/elsewhere/gb.rdb")
        );
    }

    #[test]
    fn dat_file_ambiguous_or_missing_is_an_error_not_a_guess() {
        let dir = tempfile::tempdir().unwrap();
        let dats = dir.path().join("dats");
        touch(&dats.join("nointro-snes.dat"));
        touch(&dats.join("nointro-snes-libretro.dat"));
        let cfg: Config = toml::from_str(RESOLVE_CFG).unwrap();
        let err = cfg.dat_file(&dats, "snes").unwrap_err().to_string();
        assert!(err.contains("several"), "{err}");
        assert!(err.contains("primary.dat"), "{err}");

        let empty = dir.path().join("empty");
        let err = cfg.dat_file(&empty, "snes").unwrap_err().to_string();
        assert!(err.contains("no primary DAT"), "{err}");
        assert!(err.contains("primary.dat"), "{err}");
    }

    #[test]
    fn legacy_dat_file_respects_enabled_and_discovers() {
        let dir = tempfile::tempdir().unwrap();
        let dats = dir.path().join("dats");
        touch(&dats.join("goodtools-snes.dat"));
        let cfg: Config = toml::from_str(RESOLVE_CFG).unwrap();
        let (path, group) = cfg.legacy_dat_file(&dats, "snes").unwrap().unwrap();
        assert_eq!(path, dats.join("goodtools-snes.dat"));
        assert_eq!(group, "goodtools");
        // Disabled legacy tier resolves to nothing, never to a file.
        assert!(cfg.legacy_dat_file(&dats, "gb").unwrap().is_none());
        // Unknown system is an error, not silence.
        assert!(cfg.dat_file(&dats, "nes").is_err());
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
