//! `crm` — command-line frontend.
//!
//! The CLI is the reference frontend: no business logic lives here (docs/02
//! §Design principle 4). Commands dispatch into library crates; the planned TUI
//! command box will call the same [`commands`] functions.

mod commands;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "crm",
    version,
    about = "Manage a clean ROM / disc-image library",
    propagate_version = true
)]
struct Cli {
    /// Collection root: holds config.toml, dats/ and library/ (Description's storage scheme).
    #[arg(short, long, global = true)]
    collection: Option<std::path::PathBuf>,

    /// Print more detail.
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Inspect DAT files.
    Dat {
        #[command(subcommand)]
        command: DatCommand,
    },
    /// Fetch artwork (libretro-thumbnails).
    Art {
        #[command(subcommand)]
        command: ArtCommand,
    },
    /// Scan a directory and report what matches the given DAT(s). Read-only.
    Scan {
        path: std::path::PathBuf,
        /// Primary DAT for this system (No-Intro/Redump/…). When omitted,
        /// taken from the config's `primary` for --system.
        #[arg(long)]
        dat: Option<std::path::PathBuf>,
        /// DAT group of --dat: nointro | redump | tosec | goodtools | libretro | custom.
        #[arg(long, default_value = "custom")]
        group: String,
        /// Legacy GoodTools DAT, consulted only when the primary misses.
        /// When omitted, taken from the config's enabled legacy tier.
        #[arg(long)]
        legacy_dat: Option<std::path::PathBuf>,
        /// DAT group of --legacy-dat.
        #[arg(long, default_value = "goodtools")]
        legacy_group: String,
        /// System id for config-driven DAT resolution (required when
        /// --dat or --legacy-dat is omitted and a config is present).
        #[arg(long)]
        system: Option<String>,
        /// Config file (default: <collection>/config.toml, else ./config.toml).
        #[arg(long)]
        config: Option<std::path::PathBuf>,
        /// List DAT releases with no match.
        #[arg(long)]
        missing: bool,
        /// List files nothing matched.
        #[arg(long)]
        unknown: bool,
        /// Cap on --missing/--unknown listings.
        #[arg(long, default_value_t = 25)]
        limit: usize,
        /// Also write per-file results as CSV.
        #[arg(long)]
        csv: Option<std::path::PathBuf>,
        /// Files to hash concurrently.
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Import a source into the library: survey, plan, then execute.
    /// Copy by default; `--mode move` releases sources into quarantine
    /// after verification and requires `--yes`.
    Import {
        path: std::path::PathBuf,
        /// Primary DAT for this system (No-Intro/Redump/…). When omitted,
        /// taken from the config's `primary` for --system.
        #[arg(long)]
        dat: Option<std::path::PathBuf>,
        /// DAT group of --dat: nointro | redump | tosec | goodtools | libretro | custom.
        #[arg(long, default_value = "custom")]
        group: String,
        /// Legacy GoodTools DAT, consulted only when the primary misses.
        /// When omitted, taken from the config's enabled legacy tier.
        #[arg(long)]
        legacy_dat: Option<std::path::PathBuf>,
        /// DAT group of --legacy-dat.
        #[arg(long, default_value = "goodtools")]
        legacy_group: String,
        /// System directory name under the library, e.g. `snes`.
        #[arg(long)]
        system: String,
        /// Config file (default: <collection>/config.toml, else ./config.toml).
        #[arg(long)]
        config: Option<std::path::PathBuf>,
        /// Library root. Defaults to the config's `general.library`
        /// (resolved against the config file), else `<collection>/library`
        /// when `--collection` is given.
        #[arg(long)]
        library: Option<std::path::PathBuf>,
        /// `copy` (default) or `move` (release sources into quarantine).
        #[arg(long, default_value = "copy")]
        mode: String,
        /// Render the plan and write nothing — not even a journal.
        #[arg(long)]
        dry_run: bool,
        /// Archive each committed file in this format: zip | 7z | tar.xz.
        #[arg(long)]
        archive_format: Option<String>,
        /// Autoconvert disc images (.iso/.cue/.gdi/.bin) to .chd.
        #[arg(long)]
        autoconvert_chd: bool,
        /// Confirm a move (releasing sources). Required for moves.
        #[arg(long)]
        yes: bool,
        /// Files to hash concurrently.
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// List every configured source: input directories, per-system DAT
    /// groups, DAT files on disk, and image/metadata providers.
    /// Read-only.
    Sources {
        /// Config file (default: <collection>/config.toml, else ./config.toml).
        #[arg(long)]
        config: Option<std::path::PathBuf>,
    },
    /// Re-verify the library against its DATs: re-hash and re-match.
    /// Read-only; exits non-zero on mismatches, unknowns, or missing
    /// releases. DATs resolve from the config when --dat is omitted.
    Verify {
        /// System directory name under the library, e.g. `snes`.
        #[arg(long)]
        system: String,
        /// Primary DAT. When omitted, taken from the config's `primary`
        /// for --system.
        #[arg(long)]
        dat: Option<std::path::PathBuf>,
        /// DAT group of --dat: nointro | redump | tosec | goodtools | libretro | custom.
        #[arg(long, default_value = "custom")]
        group: String,
        /// Legacy GoodTools DAT, consulted only when the primary misses.
        /// When omitted, taken from the config's enabled legacy tier.
        #[arg(long)]
        legacy_dat: Option<std::path::PathBuf>,
        /// DAT group of --legacy-dat.
        #[arg(long, default_value = "goodtools")]
        legacy_group: String,
        /// Config file (default: <collection>/config.toml, else ./config.toml).
        #[arg(long)]
        config: Option<std::path::PathBuf>,
        /// Library root. Defaults to the config's `general.library`
        /// (resolved against the config file), else `<collection>/library`
        /// when `--collection` is given.
        #[arg(long)]
        library: Option<std::path::PathBuf>,
        /// Refuse legacy-only files: every file must match the primary DAT.
        #[arg(long)]
        strict: bool,
        /// Number of parallel hashing workers. 0 = auto.
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Convert one disk image to CHD (chdman) or RVZ (dolphin-tool).
    /// The source is left untouched; the result is verified before it
    /// is renamed into place. Lossy inputs (.ciso/.cso/.wbfs) are refused.
    Convert {
        /// Source disk image.
        source: std::path::PathBuf,
        /// Destination file (must not exist yet).
        #[arg(long)]
        dest: std::path::PathBuf,
        /// Target format: chd | rvz.
        #[arg(long)]
        to: String,
        /// CHD input class: cd | dvd | raw (default by extension).
        #[arg(long)]
        kind: Option<String>,
        /// Explicit chdman path (else [convert].chdman, else PATH).
        #[arg(long)]
        chdman: Option<std::path::PathBuf>,
        /// Explicit dolphin-tool path (else [convert].dolphin_tool, else PATH).
        #[arg(long)]
        dolphin_tool: Option<std::path::PathBuf>,
        /// Scratch dir for the unverified conversion (default: $TMPDIR).
        #[arg(long)]
        scratch: Option<std::path::PathBuf>,
        /// Config file (for [convert] tool locations).
        #[arg(long)]
        config: Option<std::path::PathBuf>,
    },
    /// Repack multi-version titles into one `<title>.zip` container each
    /// (FR-LIB-3). Originals are re-hashed, then released to quarantine
    /// — never deleted. DATs resolve from the config when --dat is omitted.
    Merge {
        /// System directory name under the library, e.g. `snes`.
        #[arg(long)]
        system: String,
        /// Primary DAT. When omitted, taken from the config's `primary`
        /// for --system.
        #[arg(long)]
        dat: Option<std::path::PathBuf>,
        /// DAT group of --dat: nointro | redump | tosec | goodtools | libretro | custom.
        #[arg(long, default_value = "custom")]
        group: String,
        /// Legacy GoodTools DAT, consulted only when the primary misses.
        /// When omitted, taken from the config's enabled legacy tier.
        #[arg(long)]
        legacy_dat: Option<std::path::PathBuf>,
        /// DAT group of --legacy-dat.
        #[arg(long, default_value = "goodtools")]
        legacy_group: String,
        /// Config file (default: <collection>/config.toml, else ./config.toml).
        #[arg(long)]
        config: Option<std::path::PathBuf>,
        /// Library root. Defaults to the config's `general.library`
        /// (resolved against the config file), else `<collection>/library`
        /// when `--collection` is given.
        #[arg(long)]
        library: Option<std::path::PathBuf>,
        /// Print the plan without writing anything.
        #[arg(long)]
        dry_run: bool,
        /// Number of parallel hashing workers. 0 = auto.
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Export a filtered subset for an emulator: one version per game
    /// (1G1R) into a fresh directory. DATs resolve from the config when
    /// --dat is omitted.
    Export {
        /// System directory name under the library, e.g. `snes`.
        #[arg(long)]
        system: String,
        /// Export target: a new or empty directory.
        #[arg(long)]
        dest: std::path::PathBuf,
        /// Primary DAT. When omitted, taken from the config's `primary`
        /// for --system.
        #[arg(long)]
        dat: Option<std::path::PathBuf>,
        /// DAT group of --dat: nointro | redump | tosec | goodtools | libretro | custom.
        #[arg(long, default_value = "custom")]
        group: String,
        /// Legacy GoodTools DAT, consulted only when the primary misses.
        /// When omitted, taken from the config's enabled legacy tier.
        #[arg(long)]
        legacy_dat: Option<std::path::PathBuf>,
        /// DAT group of --legacy-dat.
        #[arg(long, default_value = "goodtools")]
        legacy_group: String,
        /// Config file (default: <collection>/config.toml, else ./config.toml).
        #[arg(long)]
        config: Option<std::path::PathBuf>,
        /// Library root. Defaults to the config's `general.library`
        /// (resolved against the config file), else `<collection>/library`
        /// when `--collection` is given.
        #[arg(long)]
        library: Option<std::path::PathBuf>,
        /// Keep only releases with this region (repeatable). Default: all.
        #[arg(long)]
        region: Vec<String>,
        /// Keep only releases declaring this language (repeatable).
        /// Releases with no declared language are kept. Default: all.
        #[arg(long)]
        lang: Vec<String>,
        /// Drop releases with this devstatus (repeatable): prototype,
        /// beta, demo, sample, aftermarket, unlicensed, pirate.
        /// Default: prototype, beta.
        #[arg(long)]
        exclude: Vec<String>,
        /// Include BIOS entries.
        #[arg(long)]
        include_bios: bool,
        /// Drop bad-dump (`[b]`) releases.
        #[arg(long)]
        trusted_only: bool,
        /// Exclude legacy-tier (GoodTools) releases.
        #[arg(long)]
        no_goodtools: bool,
        /// Print the plan without writing anything.
        #[arg(long)]
        dry_run: bool,
        /// Number of parallel hashing workers. 0 = auto.
        #[arg(long)]
        jobs: Option<usize>,
    },
}

#[derive(Subcommand)]
enum ArtCommand {
    /// Fetch artwork for a DAT's entries from libretro-thumbnails and
    /// store it under <library>/<system>/artwork/.
    Fetch {
        /// Official system name, e.g.
        /// "Nintendo - Super Nintendo Entertainment System".
        #[arg(long)]
        system: String,
        /// DAT whose entry names drive the lookup.
        #[arg(long)]
        dat: std::path::PathBuf,
        /// DAT group of --dat.
        #[arg(long, default_value = "custom")]
        group: String,
        /// Kinds to fetch: box, logo, screenshot, title (repeatable).
        /// Defaults to all four.
        #[arg(long = "kind")]
        kinds: Vec<String>,
        /// Library root. Defaults to the current directory.
        #[arg(long)]
        library: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
enum DatCommand {
    /// Summarize a DAT: group, name, version, release count, hash coverage.
    Info {
        /// DAT file (format is sniffed, not taken from the extension).
        file: std::path::PathBuf,
        /// DAT group, e.g. nointro | redump | tosec | goodtools | libretro.
        /// Declared rather than guessed: a wrong guess silently changes naming
        /// and tiering behaviour.
        #[arg(long, default_value = "custom")]
        group: String,
        /// How many releases to show with their parsed name fields.
        #[arg(long, default_value_t = 3)]
        examples: usize,
    },
    /// Fetch a DAT from a public source and install it in the dats dir.
    /// Redump (login-free) and the libretro-database GitHub mirror only;
    /// No-Intro DAT-o-Matic pages are never scraped.
    Update {
        /// Redump system code, e.g. PSX or WII.
        #[arg(long, conflicts_with = "libretro")]
        redump: Option<String>,
        /// libretro-database official system name, e.g.
        /// "Nintendo - Super Nintendo Entertainment System".
        #[arg(long)]
        libretro: Option<String>,
        /// Dats directory. Defaults to `dats/` next to the config.
        #[arg(long)]
        dat_dir: Option<std::path::PathBuf>,
        /// Config file (for the default dats directory).
        #[arg(long)]
        config: Option<std::path::PathBuf>,
    },
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            // One clear line per failure; stack traces are for `RUST_BACKTRACE`.
            eprintln!("crm: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn parse_devstatus(s: &str) -> Option<crm_core::naming::Devstatus> {
    use crm_core::naming::Devstatus;
    match s.to_ascii_lowercase().as_str() {
        "retail" => Some(Devstatus::Retail),
        "prototype" | "proto" => Some(Devstatus::Proto),
        "beta" => Some(Devstatus::Beta),
        "demo" => Some(Devstatus::Demo),
        "sample" => Some(Devstatus::Sample),
        "aftermarket" => Some(Devstatus::Aftermarket),
        "unlicensed" => Some(Devstatus::Unlicensed),
        "pirate" => Some(Devstatus::Pirate),
        _ => None,
    }
}

fn default_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

fn run(cli: Cli) -> anyhow::Result<()> {
    let collection = cli.collection;
    match cli.command {
        Command::Dat {
            command:
                DatCommand::Info {
                    file,
                    group,
                    examples,
                },
        } => commands::dat_info(&file, &group, examples),
        Command::Dat {
            command:
                DatCommand::Update {
                    redump,
                    libretro,
                    dat_dir,
                    config,
                },
        } => commands::dat_update(
            redump,
            libretro,
            dat_dir.as_deref(),
            config.as_deref(),
            collection.as_deref(),
        ),
        Command::Art {
            command:
                ArtCommand::Fetch {
                    system,
                    dat,
                    group,
                    kinds,
                    library,
                },
        } => commands::art_fetch(&system, &dat, &group, &kinds, library.as_deref()),
        Command::Scan {
            path,
            dat,
            group,
            legacy_dat,
            legacy_group,
            system,
            config,
            missing,
            unknown,
            limit,
            csv,
            jobs,
        } => {
            let ((dat, group), legacy) = commands::resolve_dats(
                dat,
                &group,
                legacy_dat.map(|p| (p, legacy_group)),
                system.as_deref(),
                config.as_deref(),
                collection.as_deref(),
            )?;
            commands::scan(
                &path,
                &dat,
                &group,
                legacy.as_ref().map(|(p, g)| (p.as_path(), g.as_str())),
                jobs.unwrap_or_else(default_jobs),
                commands::View {
                    list_missing: missing,
                    list_unknown: unknown,
                    limit,
                },
                csv.as_deref(),
            )
        }
        Command::Import {
            path,
            dat,
            group,
            legacy_dat,
            legacy_group,
            system,
            config,
            library,
            mode,
            dry_run,
            yes,
            jobs,
            archive_format,
            autoconvert_chd,
        } => {
            let ((dat, group), legacy) = commands::resolve_dats(
                dat,
                &group,
                legacy_dat.map(|p| (p, legacy_group)),
                Some(&system),
                config.as_deref(),
                collection.as_deref(),
            )?;
            let library = match library {
                Some(library) => library,
                None => match commands::config_or_none(config.as_deref(), collection.as_deref())? {
                    Some((cfg, config_dir)) => {
                        let library = cfg.general.library;
                        if library.is_absolute() {
                            library
                        } else {
                            config_dir.join(library)
                        }
                    }
                    None => match collection.clone().map(|c| c.join("library")) {
                        Some(library) => library,
                        None => {
                            return Err(anyhow::anyhow!(
                                "--library is required (or pass --collection) for crm import"
                            ));
                        }
                    },
                },
            };
            commands::import(
                &path,
                &dat,
                &group,
                legacy.as_ref().map(|(p, g)| (p.as_path(), g.as_str())),
                &system,
                &library,
                commands::parse_mode(&mode)?,
                dry_run,
                yes,
                jobs.unwrap_or_else(default_jobs),
                &crm_fs::execute::PostProcess {
                    archive_format,
                    autoconvert_chd,
                },
            )
        }
        Command::Sources { config } => commands::sources(config.as_deref(), collection.as_deref()),
        Command::Export {
            system,
            dest,
            dat,
            group,
            legacy_dat,
            legacy_group,
            config,
            library,
            region,
            lang,
            exclude,
            include_bios,
            trusted_only,
            no_goodtools,
            dry_run,
            jobs,
        } => {
            let ((dat, group), legacy) = commands::resolve_dats(
                dat,
                &group,
                legacy_dat.map(|p| (p, legacy_group)),
                Some(&system),
                config.as_deref(),
                collection.as_deref(),
            )?;
            let library = match library {
                Some(library) => library,
                None => match commands::config_or_none(config.as_deref(), collection.as_deref())? {
                    Some((cfg, config_dir)) => {
                        let library = cfg.general.library;
                        if library.is_absolute() {
                            library
                        } else {
                            config_dir.join(library)
                        }
                    }
                    None => match collection.clone().map(|c| c.join("library")) {
                        Some(library) => library,
                        None => {
                            return Err(anyhow::anyhow!(
                                "--library is required (or pass --collection) for crm export"
                            ));
                        }
                    },
                },
            };
            let mut filter = crm_store::export::Filter {
                regions: region
                    .iter()
                    .map(|r| crm_core::naming::Region::parse(r))
                    .collect(),
                langs: lang
                    .iter()
                    .filter_map(|l| crm_core::naming::Lang::parse(l))
                    .collect(),
                exclude: exclude
                    .iter()
                    .filter_map(|e| parse_devstatus(e))
                    .chain([
                        crm_core::naming::Devstatus::Proto,
                        crm_core::naming::Devstatus::Beta,
                    ])
                    .collect::<Vec<_>>(),
                include_bios,
                trusted_only,
                goodtools: !no_goodtools,
            };
            if exclude.is_empty() {
                // No explicit --exclude: fall back to the config's list.
                if let Some((cfg, _)) =
                    commands::config_or_none(config.as_deref(), collection.as_deref())?
                {
                    filter.exclude = cfg
                        .export
                        .exclude
                        .iter()
                        .filter_map(|e| parse_devstatus(e))
                        .collect();
                    filter.include_bios = cfg.export.include_bios;
                }
            }
            let mut prefs = crm_store::export::Preferences::default();
            if let Some((cfg, _)) =
                commands::config_or_none(config.as_deref(), collection.as_deref())?
            {
                if !cfg.export.region_priority.is_empty() {
                    prefs.region_priority = cfg
                        .export
                        .region_priority
                        .iter()
                        .map(|r| crm_core::naming::Region::parse(r))
                        .collect();
                }
            }
            commands::export(
                &dat,
                &group,
                legacy.as_ref().map(|(p, g)| (p.as_path(), g.as_str())),
                &system,
                &library,
                &dest,
                filter,
                prefs,
                dry_run,
                jobs.unwrap_or_else(default_jobs),
            )
        }
        Command::Verify {
            system,
            dat,
            group,
            legacy_dat,
            legacy_group,
            config,
            library,
            strict,
            jobs,
        } => {
            let ((dat, group), legacy) = commands::resolve_dats(
                dat,
                &group,
                legacy_dat.map(|p| (p, legacy_group)),
                Some(&system),
                config.as_deref(),
                collection.as_deref(),
            )?;
            let library = match library {
                Some(library) => library,
                None => match commands::config_or_none(config.as_deref(), collection.as_deref())? {
                    Some((cfg, config_dir)) => {
                        let library = cfg.general.library;
                        if library.is_absolute() {
                            library
                        } else {
                            config_dir.join(library)
                        }
                    }
                    None => match collection.map(|c| c.join("library")) {
                        Some(library) => library,
                        None => {
                            return Err(anyhow::anyhow!(
                                "--library is required (or pass --collection) for crm verify"
                            ));
                        }
                    },
                },
            };
            commands::verify(
                &dat,
                &group,
                legacy.as_ref().map(|(p, g)| (p.as_path(), g.as_str())),
                &system,
                &library,
                strict,
                jobs.unwrap_or_else(default_jobs),
            )
        }
        Command::Convert {
            source,
            dest,
            to,
            kind,
            chdman,
            dolphin_tool,
            scratch,
            config,
        } => {
            let target = crm_convert::Target::parse(&to)
                .ok_or_else(|| anyhow::anyhow!("--to must be chd or rvz, got {to:?}"))?;
            let kind =
                match kind {
                    Some(k) => Some(crm_convert::ChdKind::parse(&k).ok_or_else(|| {
                        anyhow::anyhow!("--kind must be cd, dvd or raw, got {k:?}")
                    })?),
                    None => None,
                };
            let override_ = match target {
                crm_convert::Target::Chd => chdman,
                crm_convert::Target::Rvz => dolphin_tool,
            };
            commands::convert(
                &source,
                &dest,
                target,
                kind,
                override_.as_deref(),
                config.as_deref(),
                collection.as_deref(),
                scratch.as_deref(),
            )
        }
        Command::Merge {
            system,
            dat,
            group,
            legacy_dat,
            legacy_group,
            config,
            library,
            dry_run,
            jobs,
        } => {
            let ((dat, group), legacy) = commands::resolve_dats(
                dat,
                &group,
                legacy_dat.map(|p| (p, legacy_group)),
                Some(&system),
                config.as_deref(),
                collection.as_deref(),
            )?;
            let library = match library {
                Some(library) => library,
                None => match commands::config_or_none(config.as_deref(), collection.as_deref())? {
                    Some((cfg, config_dir)) => {
                        let library = cfg.general.library;
                        if library.is_absolute() {
                            library
                        } else {
                            config_dir.join(library)
                        }
                    }
                    None => match collection.map(|c| c.join("library")) {
                        Some(library) => library,
                        None => {
                            return Err(anyhow::anyhow!(
                                "--library is required (or pass --collection) for crm merge"
                            ));
                        }
                    },
                },
            };
            commands::merge(
                &dat,
                &group,
                legacy.as_ref().map(|(p, g)| (p.as_path(), g.as_str())),
                &system,
                &library,
                dry_run,
                jobs.unwrap_or_else(default_jobs),
            )
        }
    }
}
