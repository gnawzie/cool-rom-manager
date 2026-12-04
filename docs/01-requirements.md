# Requirements

Derived from `Description.txt`. Requirements have stable IDs (`FR-*` functional,
`NFR-*` non-functional, `SR-*` safety) so later docs and code can reference them.

## Vision

A tool that turns one or more messy "source" directories of ROMs and disk
images into a clean, DAT-verified, permanently managed library, and can then
produce filtered exports of that library for actual emulation use.

Mental model: **source dirs are input, the library is the product, exports are
renderings of the product.**

## Use cases

- **UC-1 Import.** Point the program at a "dirty" directory (downloads dump,
  old HDD share). It scans, identifies, and files everything into the library,
  reporting what matched, what was rejected, and what was unknown.
- **UC-2 Refresh.** A DAT updates. Re-scan the library; the tool recomputes
  have/missing, applies name changes, and flags items that became bad dumps.
- **UC-3 Export.** "Give me USA-only, non-prototype SNES + Genesis ROMs into
  `X:/emu/roms` for my flashcart." The tool picks the best version per game
  from merged library entries and writes them out.
- **UC-4 Normalize.** Convert disk images to the configured canonical format
  (e.g. everything to CHD, GameCube/Wii to RVZ) with verification.
- **UC-5 Legacy sweep.** A modern DAT (No-Intro/Redump) rejects most leftovers,
  but GoodTools would accept some (prototypes, region variants). Those get a
  goodtools folder; true junk stays where it is or is quarantined.
- **UC-6 Report.** "What am I missing for Game Boy Advance?", "Which of my PSX
  rips are bad dumps?", "List duplicate files across sources."

## Functional requirements

### Sources & scanning

- **FR-SRC-1** Support one or more *source* directories, each tagged with zero
  or more *systems* and (optionally) assigned *strictly* to one DAT
  (e.g. `S:/dirty/snes` → `Nintendo - Super Nintendo Entertainment System`).
  A strict assignment means only that DAT's hashes are accepted there;
  anything else is treated as misplaced, not as a match.
- **FR-SRC-2** Sources and the library are read-only by default; every mutation
  of source content is an explicit, planned operation recorded in the plan.
  Importing **copies by default** (source file untouched); `move` is an
  explicit per-source/per-command override.
- **FR-SCAN-1** Recursive scan of sources and library, following configured
  depth into archives (zip, 7z, rar, tar.*, gz/bz2/xz/zst) — an archive may
  contain multiple ROMs, further archives, or disk-image sets.
- **FR-SCAN-2** Identify candidates by (size, CRC32) first, SHA-1/MD5 to
  disambiguate, before extracting anything. Extraction only happens in the
  scratch dir and only when necessary (e.g. reading a CUE that references
  sibling files inside an archive).
- **FR-SCAN-3** Incremental re-scan: unchanged (path, size, mtime) files are
  not re-hashed unless invalidated.
- **FR-SCAN-4** Unknown or unparseable formats are never fatal: the tool logs
  a structured "unknown format" record (path, magic, size, detected family)
  so the format can be implemented later, and continues.

### DATs & identification

- **FR-DAT-1** Parse DATs in Logiqx XML and CLRMamePro (text) formats,
  including multi-`rom` game entries (disk images), `header` support for
  headered systems (per No-Intro header XMLs), `merge`/clone relationships,
  and device/param entries where present.
- **FR-DAT-2** DAT sources supported: local files/dirs, ZIP downloads
  (No-Intro daily), Redump per-system datfiles, TOSEC DAT packs, GoodTools
  DATs, Libretro mirrored DATs. Fetching/refreshing DATs from the built-in
  provider list is a first-class feature; a fully offline mode must remain
  (import DATs by hand).
- **FR-DAT-3** Each DAT file on disk is versioned; updates can keep the old
  copy as a dotfile (`.name.dat.old`) or replace it, per config. All library
  entries store which DAT (and DAT revision) last matched them.
- **FR-DAT-4** Match files/sets to DAT entries by hash. Every DAT is parsed
  into one canonical internal model (see `03-dat-ecosystem.md`) so matching,
  filtering and reporting are DAT-group agnostic.
- **FR-DAT-5** Parent/clone DATs: clones link to their parent; the library can
  *merge* clones of one game into a single entry (all languages/releases in
  one container), and exports select a single version from it.
- **FR-DAT-6** Reports of *missing* releases are computed per DAT (or DAT
  group) and cached; "missing for No-Intro but have a GoodTools-accepted
  variant" must be expressible (see FR-LEGACY-*).
- **FR-DAT-7** Header-aware matching: for systems whose dumps exist with and
  without hardware headers, the matcher compares hashes of the file as-is,
  minus its header, and header+file as defined by the No-Intro header XMLs
  (plus N64 byte-order variants), recording which transformation made the
  match. Stripping is detection-by-signature only — never heuristic.
- **FR-DAT-8** The library stores **DAT-exact bytes** (headers included when
  the DAT hashes them). Adding/removing headers is an explicit `reheader`
  operation (planned, journaled, verified like every mutation), not a
  side effect of import.

### GoodTools legacy layer

- **FR-LEGACY-1** A system may have a *primary* modern DAT (No-Intro or
  Redump) and an optional GoodTools fallback DAT. GoodTools is legacy-only:
  it can accept items the primary rejected, but never overrides a primary
  "have".
- **FR-LEGACY-2** Processing order per system: identify against primary →
  accepted items are filed in the library and count as "have" for both DBs;
  rejected items are then matched against GoodTools; GoodTools-only accepts go
  to `library/<system>/goodtools/...` (merged with the same merge rules if the
  merge setting is on).
- **FR-LEGACY-3** When a file satisfies both DBs, the stored name is the
  modern (No-Intro/Redump) name. GoodTools names are kept only as alias
  metadata.

### Library

- **FR-LIB-1** The library is a persistent managed collection laid out as
  `library/<system>/...` (see `02-architecture.md`), with names normalized to
  the governing DAT's naming convention, legal on Windows/Linux/macOS.
- **FR-LIB-2** `scan-library` re-verifies the library at any time: detects
  user edits, renames, corruption (hash mismatch vs state store), DAT updates
  (renames, releases added/removed from DAT, merge-group changes).
- **FR-LIB-3** Merged entries: one game = one container holding all accepted
  versions (cartridge systems), or one game = folder of one-or-more disc
  images (multi-disc systems). The choice per system is configurable.
- **FR-LIB-4** Nothing leaves the library without an explicit plan: the tool
  never deletes; unwanted items move to a per-library `quarantine/` area and
  can be restored.

### Export

- **FR-EXP-1** Export target: an empty-or-new directory the tool populates
  with real files (no symlinks required), named per the chosen convention
  (DAT name, short name, or template). Targets are commonly removable media:
  name writing on FAT-family filesystems must avoid case-only collisions,
  sanitize illegal characters, and refuse (or warn + split-plan) files >4 GiB
  unless the target filesystem supports them.
- **FR-EXP-2** Filters: system(s) or all; region (USA-only, Japan-only, …),
  language, "non-prototype", "non-beta", "non-demo", "trusted dumps only",
  digital vs physical, goodtools-layer on/off.
- **FR-EXP-3** 1G1R selection: when a filter yields multiple versions of one
  game, pick by configured preference order (region/language priority, then
  version/revision), same rules used by the merge feature.
- **FR-EXP-4** Exports never read from quarantined items unless explicitly
  requested.

### Export example (merged library → SD card)

The two-phase model in one picture — merged in the library, projected out:

```
library/snes/
  Super Metroid (USA, Europe) (En,Fr,De) (Rev 1).zip
    ├─ Super Metroid (USA, Europe) (En,Fr,De) (Rev 1).sfc
    ├─ Super Metroid (Japan, USA) (En,Ja).sfc
    └─ Super Metroid (France) (Fr).sfc

$ crm export --system snes --region USA --lang En --dest /mnt/sdcard/roms

/mnt/sdcard/roms/
  Super Metroid (USA, Europe) (En,Fr,De) (Rev 1).sfc   # only this version
```

Filters run against the *versions inside* the merged entry; `--region`/
`--lang` (plus the config region/language preference order, FR-EXP-3) select
one version per game. Disc systems differ only in that the selected "version"
is its full set (all discs, FR-LIB-3), never one file of a multi-disc game.

### Conversion

- **FR-CONV-1** Optional conversion of disk images to a canonical format per
  system (default proposal: CHD for CD/DVD systems except GameCube/Wii which
  use RVZ). Off by default; on by config or per-command flag.
- **FR-CONV-2** Conversions use external reference tools — `chdman` (CHD)
  and `dolphin-tool` / DolphinTool (RVZ, GC/Wii) — detected from config or
  PATH, minimum version checked, and are verified before the original is
  released (re-hash of converted data where lossless, tool-verify commands
  where available). Originals move to quarantine rather than being deleted.
- **FR-CONV-3** Lossy inputs (`.ciso`, `.nkit.*`, `.cso`, `.wbfs`) are never
  silently "fixed" or converted as if lossless; the tool records their lossy
  status and treats them as non-equivalent to redump entries unless a
  documented equivalence method succeeds.
- **FR-CONV-4** All conversion/extraction I/O happens in the scratch dir
  (`/tmp` by default, configurable, always checked for free space, always
  cleaned including after crashes).

### Goodtools leftovers folder (from Description.txt example)

- Covered by FR-LEGACY-2; concretely: 10 "Sonic Advance" files → 4 nointro
  good dumps go to the library (and count as have for both DBs); prototypes
  go to `goodtools/` (merged if configured); remaining bad dumps are not
  filed, but are reported and (on user decision) quarantined.

### Art & metadata (planned, see 05-art-metadata.md)

- **FR-ART-1** Fetch/store artwork (box, cartridge, disc, screenshot) keyed by
  library entries, using providers whose naming matches No-Intro/Redump
  names; artwork is optional, cached, and never blocks core features.
- **FR-ART-2** Artwork lives under `library/<system>/artwork/...`.

### Interaction

- **FR-UI-1** All functionality available via a scriptable CLI first.
- **FR-UI-2** TUI with a command text box that runs the same command layer
  (TUI is a frontend, not a second implementation). TUI arrives after core CLI
  basics are stable.
- **FR-RPT-1** Every command prints a summary and can write a detailed report
  (CSV/JSON/markdown): matched, unmatched, unknown formats, errors.

## Non-functional requirements

- **NFR-1 Maintainability.** Small core with pure-logic modules; parsing,
  naming, planning logic has no I/O and is unit-testable in isolation.
- **NFR-2 Test coverage.** Property tests for parsers/naming; golden-file
  tests for DAT parsing and plans; integration tests with temp directories;
  crash-recovery tests for the journal.
- **NFR-3 Performance.** Scanning + hashing a 100k-file / multi-TB source is
  parallel (hash pool), streaming (no whole-file buffering), and resumable;
  typical small-library operations finish interactively.
- **NFR-4 Portability.** Linux and Windows first-class (paths, long paths,
  case-insensitive filesystems); no symlinks or hardlinks required for any
  core feature.
- **NFR-5 Offline-capable.** The whole tool works with pre-installed DATs and
  no network.
- **NFR-6 Resumability/crash-safety.** Any command can be interrupted; the
  next run recovers the journal without manual surgery (see SR-*).
- **NFR-7 Rebuildable state.** The internal database is a cache. It can be
  deleted and rebuilt from the filesystem + DATs (possibly losing merge-group
  customizations, which are stored as a small sidecar file too — see review
  doc §Open Questions).

## Safety requirements (non-negotiable)

- **SR-1 Never overwrite.** No operation may write over an existing file
  outside scratch. Collisions make the plan fail or rename deterministically,
  never overwrite.
- **SR-2 Never delete.** Removal = move to `quarantine/<timestamp>/...` with a
  manifest enabling one-command restore. Purging quarantine is a separate,
  explicitly confirmed command (with count+size summary and typed
  confirmation).
- **SR-3 Dry-run everything.** Every mutating command supports `--dry-run`,
  emitting the exact plan (source → destination per file, per action).
- **SR-4 Journal + atomicity.** Multi-file operations (moves, conversions,
  exports) run from a journaled plan: write to temp name → verify → atomic
  rename → fsync directory; crash at any point leaves a recoverable state.
- **SR-5 Verify before release of originals.** After conversion/repack, the
  new artifact is hashed/verified *before* the original is moved to
  quarantine.
- **SR-6 Content is identity.** All decisions are based on hashes/structure,
  never on filenames alone (filenames are hints only). A file whose content
  hash contradicts its name is treated by content.
- **SR-7 Confine writes.** The tool only writes under: scratch dir,
  library root, quarantine, export target, config/DAT dirs. Paths are checked
  for traversal (incl. zip-slip inside archives: no `..`, no absolute paths,
  no symlink entries materialized).
- **SR-8 Idempotence.** Re-running the same planned command after success is
  a no-op.

## Non-goals (v1)

- Downloading ROMs, ISOs, or warez of any kind. Network use is limited to
  DAT files and metadata/art endpoints.
- Arcade (MAME/FBNeo) set rebuilding — DAT model differs (machine-based,
  BIOS/CHD device entries); revisit after consoles are solid.
- Emulator launching / frontend features (scummvm configs, playlists).
- Watching/daemon mode; all operations are user-initiated commands.
- Hashing or fixing copy protection (subchannel-level verification beyond
  what DATs express).
