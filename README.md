<p align="center">
  <img src="assets/logo.svg" width="160" alt="crm logo: a ROM chip with a snowflake">
</p>

<h1 align="center">Cool ROM Manager <code>(crm)</code></h1>

<p align="center">
  A managed library for ROM and disc-image collections: scan messy source
  directories, identify what they are against DATs, and build/clean a verified
  library from them — <b>without ever risking the originals</b>.
</p>

<p align="center">
  <img src="assets/screenshots/welcome.png" width="640" alt="crm first-run Welcome screen">
</p>

<p align="center">
  <img src="assets/screenshots/library.png" width="640" alt="crm Library completeness screen">
</p>

<p align="center">
  <img src="assets/screenshots/library-populated.png" width="640" alt="crm Library completeness with a real scan: 118 of 3,952 SNES releases present">
</p>

<p align="center">
  <img src="assets/screenshots/import.png" width="420" alt="crm Import workbench">
  <img src="assets/screenshots/verify.png" width="420" alt="crm Verify screen">
  <img src="assets/screenshots/settings.png" width="420" alt="crm Settings screen">
</p>

## What it does

- **Scan & identify** — recursive scan of loose files and ZIP/7z archives,
  matched by hash against DATs (No-Intro, Redump, libretro-database, TOSEC,
  GoodTools). Read-only, never fatal on unknown formats.
- **Journaled import** — every mutation is planned first, previewed, then
  executed with a crash-recoverable journal. Copy by default; moves release
  sources into quarantine only after verification, and are never deleted.
- **Two-tier DATs** — a primary modern DAT (No-Intro/Redump) plus an opt-in
  legacy GoodTools tier for hacks, translations and betas, filed separately
  under `goodtools/`.
- **Merge & 1G1R export** — multi-version titles repack into one
  `<title>.zip` container each; export projects a filtered subset (region,
  language, BIOS…) into a fresh directory, one version per game.
- **Convert** — disk images to CHD (via `chdman`) or RVZ (via
  `dolphin-tool`), with lossy inputs refused and results verified before
  landing. Conversion tools are user-provided external processes.
- **DATs & artwork** — fetch DATs from Redump and libretro-database, and
  box art/logos/screenshots from libretro-thumbnails.
- **CLI + GUI** — the same command layer drives `crm` (scriptable) and the
  `crm-gui` desktop workbench (Library, Import, Verify, Merge, Export,
  Convert, DATs, Art, Settings).

## Quick start

```sh
cargo run -p crm-gui                 # desktop workbench (first run: Welcome)
cargo run -p crm -- --help           # CLI
```

Scan a directory against a DAT (read-only):

```sh
crm scan ~/roms/snes \
  --dat dats/nointro-snes-pc.dat --group nointro \
  --legacy-dat dats/OpenSNES.dat --legacy-group goodtools --missing
```

Import into a library (preview first — `--dry-run` writes nothing, not even a journal):

```sh
crm -c ./collection import ~/roms/snes --system snes --dry-run
crm -c ./collection import ~/roms/snes --system snes
```

## Configuration

One `config.toml` per collection root (next to `dats/` and `library/`):

```toml
[general]
library = "library"

[[source]]
path = "~/roms/snes"

[systems.snes]
primary = { group = "nointro" }                 # DAT group under dats/
legacy  = { group = "goodtools", enabled = true }  # optional second tier
```

With a config in place, most commands resolve DATs themselves —
`crm verify`, `crm merge` and `crm export` need no `--dat` flags. See
[`docs/02-architecture.md`](docs/02-architecture.md) for the full schema.

## Build & test

```sh
cargo build --workspace
cargo test --workspace          # 255 tests; no external data needed
cargo clippy --workspace --all-targets -- -D warnings
```

The `real_dats` integration test is `#[ignore]`d because it needs DAT files
that are not distributed with the repo. Point it at a local copy with
`CRM_DAT_DIR=...` (or keep them in `poc/dats/` as the PoC did).

Test corpora are **not** in git: `test_source/` and `test_root/` (gigabytes
of ROM sets and a built library) and `poc/{dats,out}/` are gitignored. See
`poc/README.md` for where every DAT came from and how the corpora were
produced.

## Repository layout

```
Cargo.toml        cargo workspace
crates/           one crate per layer (docs/02-architecture.md §Crate layout)
docs/             design + research documents
poc/              throwaway Python PoC that validated the design's assumptions
assets/           logo and README screenshots
Description.txt   original concept
```

Layering rule: `crm-core` depends on nothing; frontends depend on everything
and contain no business logic.

## Status

All eight milestones and all five GUI phases are implemented:

| Crate | Purpose | State |
|---|---|---|
| `crm-core` | domain model, matching, config, planning | done |
| `crm-dat` | DAT loaders (Logiqx XML, CLRMamePro text, libretro `.rdb`) | done |
| `crm-hash` | streaming CRC32/SHA-1/MD5 | done |
| `crm-identify` | format sniffing, set grouping | done |
| `crm-archive` | zip/7z read-write, zip-slip-safe | done |
| `crm-fs` | discovery, journaled executor, quarantine, scratch | done |
| `crm-store` | library layout, merge groups, export | done |
| `crm-convert` | CHD/RVZ conversion via external tools | done |
| `crm-providers` | DAT fetch/update, artwork providers | done |
| `crm-cli` | `crm` binary | done |
| `crm-gui` | desktop workbench (iced) | done |

Design and research live in [`docs/`](docs/README.md); open product
questions are listed in `docs/06-design-review.md` §15.

## License

The Rust workspace (`crates/`, the shipped tool) is dual-licensed
**MIT OR Apache-2.0** — see `LICENSE-MIT` and `LICENSE-APACHE`.
External tools (`chdman`, `dolphin-tool`) are separate processes and
DATs/artwork are fetched at runtime, never vendored, so upstream
licenses (No-Intro, Redump, libretro-thumbnails) apply to those
files themselves, not to this code.

The `poc/` directory is a throwaway design-validation baseline, not
part of the workspace. `poc/tools/iso2352.c` is derived from Neill
Corlett's GPLv2 `unecm` and remains under GPLv2; nothing in the Rust
crates links to or builds it.
