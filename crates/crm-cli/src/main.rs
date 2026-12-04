//! `crm` — command-line frontend.
//!
//! The CLI is the reference frontend: no business logic lives here (docs/02
//! §Design principle 4). Commands dispatch into library crates; the planned TUI
//! command box will call the same [`commands`] functions.

mod commands;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "crm", version, about = "Manage a clean ROM / disc-image library", propagate_version = true)]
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
    /// Scan a directory and report what matches the given DAT(s). Read-only.
    Scan {
        path: std::path::PathBuf,
        /// Primary DAT for this system (No-Intro/Redump/…).
        #[arg(long)]
        dat: std::path::PathBuf,
        /// DAT group of --dat: nointro | redump | tosec | goodtools | libretro | custom.
        #[arg(long, default_value = "custom")]
        group: String,
        /// Legacy GoodTools DAT, consulted only when the primary misses.
        #[arg(long)]
        legacy_dat: Option<std::path::PathBuf>,
        /// DAT group of --legacy-dat.
        #[arg(long, default_value = "goodtools")]
        legacy_group: String,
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
    /// Import a source into the library (not implemented yet).
    Import {
        path: std::path::PathBuf,
    },
    /// Re-verify the library against its DATs (not implemented yet).
    Verify,
    /// Export a filtered subset for an emulator (not implemented yet).
    Export {
        system: String,
        target: std::path::PathBuf,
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

fn default_jobs() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Command::Dat { command: DatCommand::Info { file, group, examples } } => {
            commands::dat_info(&file, &group, examples)
        }
        Command::Scan {
            path,
            dat,
            group,
            legacy_dat,
            legacy_group,
            missing,
            unknown,
            limit,
            csv,
            jobs,
        } => commands::scan(
            &path,
            &dat,
            &group,
            legacy_dat.as_deref().map(|p| (p, legacy_group.as_str())),
            jobs.unwrap_or_else(default_jobs),
            commands::View { list_missing: missing, list_unknown: unknown, limit },
            csv.as_deref(),
        ),
        not_yet => {
            let name = match not_yet {
                Command::Scan { .. } => "crm scan",
                Command::Import { .. } => "crm import",
                Command::Verify => "crm verify",
                Command::Export { .. } => "crm export",
                Command::Dat { .. } => unreachable!(),
            };
            // Stubs fail loudly and cleanly instead of pretending to work.
            Err(crm_core::Error::not_implemented(name).into())
        }
    }
}