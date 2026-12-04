# Architecture

Status: proposal for review. Requirement IDs refer to `01-requirements.md`.

## Design principles

1. **Pipeline, not one giant scan.** Every feature is a stage on the same
   pipeline: Discover → Identify → Match → Plan → Execute → Report. Import,
   library refresh, conversion and export are all the same pipeline with
   different final stages.
2. **The filesystem is the truth; the database is a cache.** (NFR-7) A full
   rescan can always rebuild state. This is the main structural guarantee
   behind "incapable of catastrophic effects".
3. **Plans are first-class, inspectable objects.** Nothing touches user files
   that was not in a rendered plan. Dry-run renders the same plan it would
   execute.
4. **One core, many frontends.** CLI is the reference frontend; the planned
   TUI command box calls the same command registry.

## Pipeline

```
                 ┌────────────┐
   sources ────▶ │ Discover   │ walk dirs/archives, enumerate file & set candidates
                 ├────────────┤
                 │ Identify   │ size+CRC32 (+SHA1/MD5) hashes; format sniff;
                 │            │ group multi-file sets (cue+bin, gdi+tracks, …)
                 ├────────────┤
                 │ Match      │ look up hashes in assigned DATs (canonical
                 │            │ model); assign Release(s), merge-group, verdict
                 ├────────────┤
                 │ Plan       │ diff desired state vs current state → actions
                 │            │ (move/copy/convert/merge/none); apply SR rules
                 ├────────────┤
                 │ Execute    │ journaled, staged (scratch), verified (SR-4/5)
                 ├────────────┤
                 │ Report     │ summaries, CSV/JSON/MD reports, unknown-format
                 │            │ log, have/missing tables
                 └────────────┘
```

Stages communicate through plain data structures (`ScanItem`, `Candidate`,
`Match`, `Action`), which makes the middle of the pipeline pure and heavily
unit-testable.

## Domain model

Core entities (exact field lists will emerge during implementation):

- **FileNode** — a file (possibly *inside* an archive: container path +
  inner path), size, hashes, detected format tag.
- **Set** — a logical multi-file unit with components and a role per
  component (e.g. CUE + BINs; GDI + TRACKs; CCD/IMG/SUB; MDS/MDF). Sets are
  moved and converted as units (their components record the owning set).
- **Format** — enum of recognized formats (`BinCue`, `GdiTracks`, `Chd`,
  `Rvz`, `Iso9660`, `Cso`, `Pbp`, `RomNes`, `RomNso`, …) produced by the
  identifier; `Unknown { probe }` variant carries structured info per
  FR-SCAN-4.
- **Dat / Release / Component** — canonical internal DAT model (one
  representation parsed from all DAT groups, see `03-dat-ecosystem.md`):
  Release = a named game/version with components (files), hashes,
  merge/parent link, flags (region, languages, devstatus, trusted/bad).
- **Source / SourceAssignment** — configured dirty dir + system + strict DAT.
- **LibraryEntry** — an item in the library: its container (file/dir), the
  Release(s) it satisfies, merge group, storage class (merged archive, single
  disc image, disc folder, goodtools), timestamps.
- **Verdict** — result of matching a candidate for a system:
  `Have(Release)`, `GoodtoolsOnly(Release)`, `BadDump(Release?)`,
  `Misplaced`, `Unknown`, `Duplicate`.
- **Plan / Action** — `Move { from, to }`, `Copy { … }`, `Convert { set,
  from_fmt, to_fmt, tool }`, `MergeInto { … }`, `Quarantine { … }`, `Skip {
  reason }`; plans carry pre/post conditions and the journal format.

## State store

SQLite (`rusqlite`) at `<collection>/state.sqlite`, WAL mode.

Tables (sketch): `meta(key,value)` incl. schema version; `file_nodes(id,
container, inner_path, size, mtime, crc32, sha1, md5, format_tag)`;
`sets`; `lib_entries`; `release_matches(lib_entry, release, dat_rev,
verdict)`; `merge_groups`; `quarantine_manifest`; `unknown_formats`;
`dat_revisions(file, group, system, version, hash)`.

Rules:

- The DB is derived data — rebuildable via full scan. Anything that cannot be
  re-derived from files + DATs (merge settings, manual overrides, strict
  assignments) lives in config/TOML sidecars, not only in the DB, so state is
  never a single point of failure.
- `scan-library` is just Discover+Identify+Match with the library as source
  plus a diff against stored rows.

## Execution engine (safety core)

Order of operations for one journaled run (SR-3/4/5, NFR-6):

1. Render plan; user confirms (or `--yes`, never default for moves ≥ N files).
2. Create journal `<library>/.crm-journal/<run-id>.jsonl` recording intended
   actions with hashes of expected sources.
3. For each action:
   - Stage into scratch dir if any transformation is involved (extract,
     convert, repack).
   - Write destination as `<name>.crm-tmp-<run>` on destination filesystem,
     fsync.
   - Verify destination hash/structure equals plan expectation (SR-5).
   - Atomic rename into final name; fsync directory; log `Committed` line.
   - Only after verification: release the original (move to quarantine).
4. Crash at any point: next run replays/rolls back from journal (temp files
   GC'd; committed renames kept; sources whose copies failed verification are
   untouched by definition because release happens strictly after verify).
5. Final report + journal archived.

Extra guards:

- Write-confinement check on every destination path (SR-7); archive
  extraction sanitizes inner paths (zip-slip).
- Free-space preflight: scratch needs max(input)*factor; destination needs
  plan size + margin.
- Cross-filesystem moves are copy+verify+quarantine-original — never
  best-effort rename.
- Case-insensitive filesystem check before committing renames that differ
  only by case.

## Crate layout (workspace)

```
crates/
  crm-core        domain types, naming model, canonical DAT model, planning
                  (pure logic: no I/O, no async; fully unit-testable)
  crm-hash        hashers (crc32, sha1, md5), hash caching helpers
  crm-identify    format detection: magic sniffing, set grouping, header
                  aware hashing (No-Intro header XMLs)
  crm-archive     zip/7z/rar/tar reader-writer abstraction (inner files
                  addressable; streaming; zip-slip safe)
  crm-dat         loaders for logiqx XML, clrmamepro text, goodtools, tosec;
                  name-convention parsers; canonical model
  crm-fs          fs abstraction (traits), journaling executor, quarantine,
                  scratch management
  crm-providers   network: DAT fetch/update (dat-o-matic, redump, tosec,
                  libretro), art providers; feature-gated (offline builds)
  crm-tools       external tool wrappers: chdman, dolphin-tool (DolphinTool:
                  rvz/gc/wii), 7z, wit (detect, pin versions, verify outputs)
  crm-store       library layout engine, merge groups, export engine
  crm-cli         clap-based frontend; reference command registry
  crm-tui         ratatui frontend over the same registry (later phase)
```

Layering rule: `core` depends on nothing above it; `cli`/`tui` depend on
everything but contain no business logic. This keeps "clean and concise"
checkable by module boundaries, not vibes.

## Technology choices

| Concern | Choice | Notes |
|---|---|---|
| Async? | **No runtime.** Threads + `rayon` for hash/IO pools | The workload is a few long parallel IO streams; async adds complexity for no win. TUI doesn't need it (commands run on worker threads). |
| Errors | `thiserror` in libs, `anyhow` at edges; `tracing` logs | Unknown-format records go to a structured log table/file (FR-SCAN-4) |
| CLI | `clap` derive | Command registry shared with TUI |
| TUI | `ratatui` + `crossterm` | Phase 2 |
| DB | `rusqlite` (bundled) | Rebuildable cache |
| Config | **TOML** (`serde`, `toml`) | Comments + tool-ecosystem norm; Description's config.json → `config.toml` instead (see review doc §11) |
| Hashes | `crc32fast`, `md-5`, `sha1` | CRC32+size is the primary DAT key; SHA1/MD5 disambiguate |
| Zip | `zip` crate (+zstd feature), `deflate` | Writing: store/deflate |
| 7z | `sevenz-rust` primary, `7z` binary via `crm-tools` fallback | 7z's LZMA2 is fine; check maturity early |
| Rar | external `unar`/`7z` binary only | Pure-Rust rar is legally/technically painful; rar4/5 extraction is read-mostly anyway |
| Cue/GDI parsing | hand-rolled in `crm-identify` | Small grammars, heavy property testing |
| CHD | read path: own reader for listing/verify hashes; write path: **`chdman` binary** | Pure-Rust CHD write is immature; chdman is the reference (see `04-file-formats.md`) |
| RVZ | **`dolphin-tool`** (DolphinTool CLI) via `crm-tools` | Dolphin's reference tooling; lossless mode only |
| HTTP | `reqwest` (rustls), `reqwest-middleware` retry, polite user-agent | Only in `crm-providers` |
| Tests | `tempfile`, `proptest`, `expect-test`/insta snapshots, `assert_fs` | see below |

## Configuration sketch

`<collection>/config.toml`:

```toml
[general]
library = "library"
scratch = "/tmp/cool-rom-manager"   # TMPDIR honoured
delete_old_dats = false             # .dat1.dat.old behavior from Description

[[source]]
path = "S:/dirty/imports-2026"
systems = ["snes", "gb"]
strict_dat = "snes"                 # optional strict assignment
mode = "copy"                       # "copy" (default) | "move"

[systems.snes]
primary = { group = "nointro" }
legacy = { group = "goodtools", enabled = true }
merge = true
canonical_format = "keep"
# directory = "snes"        # override library dir name (default: official DAT name)
# display_name = "SNES"     # override display name (default: official DAT name)

[systems.psx]
primary = { group = "redump" }
convert_to = "chd"

[systems.gamecube]
primary = { group = "redump" }
convert_to = "rvz"

[export]
region_priority = ["USA", "World", "Europe", "Japan"]
exclude = ["prototype", "beta"]

[art]
providers = ["libretro-thumbnails"]  # see 05-art-metadata.md
```

Systems have short internal IDs (`snes`, `psx`, `gc`, …) mapped in a built-in
system registry to each DAT group's naming/downloads (No-Intro system number,
Redump short code `psx`/`dc`/`gc`, TOSEC set names, GoodTools tool name).

**System naming for the library.** DAT headers carry official display names
(`Nintendo - Super Nintendo Entertainment System`, `Sony - PlayStation`); the
registry adopts the *primary group's* official name. Defaults:

| Concern | Default | Override |
|---|---|---|
| config/CLI identifier | short ID (`snes`) | — |
| `library/<dir>` name | official DAT name, sanitized (matches frontends & libretro art dirs) | `directory = "..."` per system |
| display name (reports/TUI) | official DAT name, refreshed on DAT update | `display_name = "..."` freezes user's choice |

Overrides are stored in config, never derived from files, so they survive
DAT renames and state-DB rebuilds.

## Testing strategy

1. **Pure logic unit tests** (`crm-core`, parsing, naming): naming-convention
   round-trip tests (parse No-Intro/Redump/TOSEC/GoodTools names → canonical →
   render per group); property tests for flag parsing and path sanitizers.
2. **Golden DAT fixtures**: small hand-written XML/cmpro/goodtools DATs;
   snapshot the canonical model. Plus one fixture per weird feature: headered
   roms, disk multi-rom entries, cloneof, empty hash, duplicate hashes.
3. **Integration**: `tempfile`-built fake sources + real executor; assert on
   resulting trees and DB rows; idempotence test (run twice = same tree).
4. **Crash tests**: fault injection in executor (fail after temp write, after
   rename, after verify, before quarantine); every crash point must recover
   via journal replay with no data loss.
5. **Safety regression suite**: the SR-* rules become tests — e.g. attempt
   plan against existing destination file must refuse; symlink/`..` inside
   archive must be rejected; interrupted convert keeps original.
6. **Tool wrappers**: integration tests gated on binary presence
   (`#[ignore]`-style), run in CI matrix with pinned `chdman`/`dolphin-tool`
   builds.
7. **Real-world corpus**: `test_source/` (local-only) holds extracted
   GoodTools merged sets — `Atari 2600 (Good2600 v3.14)/2600Merge/*.7z`
   (606 entries) and `.../GoodSNES v2.04/SNESMerge/*.7z` (1,861 entries) —
   inner files named with GoodTools flags, incl. legacy forms
   (`(J)`, `(PAL)`, `[b1]`, `[a1]`, `[o1]`) — ideal fixtures for the lenient
   flag parser and header/overdump handling (`*.smc` > DAT size). Supporting
   refs in `test_source/_reference/` (`GoodCodes.txt` = official flag
   legend) and per-set `*Have.txt`/`*Miss.txt` lists. Regenerate by
   `unrar x` over the retained `.rar` files. Tests must copy these into
   `tempfile` dirs, never operate on them in place. GoodTools **DATs**
   themselves are not distributed with these sets (see
   `03-dat-ecosystem.md` §5) — fetch a mirror (opengood/Eggmansworld) for
   the matching fixtures.

## Milestones (suggested build order)

1. `crm-dat` parsers + canonical model + naming (all logic, all tests).
2. Discover/Identify/Match over plain files (no archives): `crm scan`,
   `crm report` (have/missing per system).
3. Executor + journal + quarantine + `crm import` for loose files.
4. Archives (zip/7z read), nested sets; strict source-DAT assignment.
5. Merge groups + library rescan; `crm verify-library`.
6. Export engine with filters/1G1R.
7. Conversion (CHD, RVZ) + GoodTools legacy layer.
8. DAT fetch/update; art providers; TUI.
