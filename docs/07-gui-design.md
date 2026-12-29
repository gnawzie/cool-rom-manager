# 07 — GUI design (iced)

Status: **design only — no GUI code exists yet.** This document is the
contract for the future `crm-gui` crate. Decisions made in the design
session are recorded here so implementation does not re-litigate them.

## 1. What the GUI is

An **operating workbench** for the library, not a game browser or a
storefront. The user's stated priorities, in order:

1. Manage the library (import more ROMs, convert, see what is present)
2. See what is missing / present per system (completeness)
3. Verify, merge, export

Tauri was considered and rejected: the engine is Rust, operations are
long-running and stateful, and the IPC/job seam Tauri needs buys nothing
for a desktop utility. **iced** (pinned version, do not chase releases)
is the framework. One language, direct calls into the existing crates,
jobs as `Subscription`/`Task` messages instead of an event bridge.

## 2. Architecture

```
crates/crm-gui/          (new; depends on the engine crates, never the reverse)
  src/main.rs            iced application entry point
  src/model.rs           App Model: which screen, selection, job state
  src/messages.rs        Message enum — the only way state changes
  src/view.rs            pure render functions per screen
  src/jobs.rs            long-running work on threads, progress as Messages
  src/screens/*.rs       one module per screen (see §4)
```

Rules, mirroring the CLI:

- The GUI calls engine crates directly (`crm-store`, `crm-identify`,
  `crm-dat`, `crm-providers`, `crm-convert`, `crm-core::config`).
  It never reimplements hashing, planning, or archive handling.
- **No new behaviour in the GUI.** If a screen needs something the
  engine cannot do, it lands in a library crate first and the CLI gets
  it too. The GUI is a third adapter, like `crm-cli`.
- Config is read/written only through `crm-core::config`, so CLI and
  GUI cannot drift. Settings UI edits the TOML file; it does not keep
  a shadow copy.
- Long-running work (`import`, `verify`, `merge`, `export`, art/DAT
  fetch, convert) runs off the UI thread. Progress arrives as
  `Message::JobProgress { id, done, total, label }`; completion as
  `Message::JobDone { id, report }` / `JobFailed { id, error }`.
  Cancel is a token checked between files — safe because the journal
  makes every run resumable and originals are quarantined last.

## 3. Global layout

```
┌──────────────────────────────────────────────────────────────┐
│ crm   [Library] [Import] [Scan] [Convert] [DATs] [Art] [⚙] │  top nav
├──────────────┬───────────────────────────────────────────────┤
│ system list  │  screen content                              │
│ (sidebar,    │                                               │
│  collapsible)│                                               │
├──────────────┴───────────────────────────────────────────────┤
│ status bar: last job, errors, DAT versions, config path      │
└──────────────────────────────────────────────────────────────┘
```

- Sidebar shows systems from the config (`[systems.<id>]`) with
  completeness counts; it is context for every screen, not a
  navigation tree.
- Status bar always shows the active job (progress bar + label) and
  the last error, so a failure in a background job is never silent.
- Keyboard-first: every action reachable without the mouse (arrow
  keys in lists, `Ctrl+I` import, `Esc` cancels a job). The GUI is a
  tool, not a showcase.

## 4. Screens

### 4.1 Library (home)

Systems table: id, DAT (name + version), present / missing / unknown /
duplicate counts, last verified, storage. Selecting a system shows its
entries with artwork thumbnails served from
`library/<system>/artwork/` (read from disk, no base64 round-trip).
Entries carry provenance badges (see §5): e.g.
`converted from bin/cue · chdman 0.289`.

### 4.2 Completeness (the "what am I missing" view)

Per system, from DAT + library scan: present (by tier), missing,
unknown files, duplicates. This is read-only and lands first — it
proves the iced plumbing against real data before any writes exist.

### 4.3 Import workbench (flagship)

Flow: pick source folder → pick system/DAT → **dry-run plan preview**
(destination paths, tier per file, conflicts, what will be quarantined)
→ confirm → job with progress → result summary (placed / skipped /
errors, with links into the journal). Dry-run is mandatory and
unskippable: it is the safety story. Mode toggle: copy / move.
Options on this screen only:

- **Archive format** for loose files: zip / 7z / tar.xz / keep loose.
  This is a library preference (§6), shown here because it affects
  the preview.
- **Convert disc images to CHD** (disc systems only, default off).
  When on, conversion is staged → verified (`chdman verify` +
  extractraw re-hash) → originals quarantined under the journal →
  CHD placed, with a provenance note written (§5). CHD only; RVZ is
  never offered here (lossy junk discard).

### 4.4 Convert

Single-file tool: pick a file, target detected by extension
(CHD kind by cue/iso, RVZ for GameCube/Wii), lossy inputs
(`.ciso`, `.cso`, `.wbfs`, `.nkit*`) refused with a plain explanation.
Same stage → verify → place guarantees as the CLI.

### 4.5 Verify / Merge / Export

- **Verify**: system picker → re-hash job → diff report (changed,
  missing, extra), tier-aware.
- **Merge**: group preview (title → candidate files), dry-run, then
  apply; existing containers never clobbered.
- **Export**: filter builder (regions, languages, trusted-only,
  include BIOS, goodtools) → 1G1R projection job. Defaults come from
  `[export]` in the config.

### 4.6 DATs & Art

- DATs: installed list with group, version, release count; fetch
  buttons for Redump / libretro-database mirror (never DAT-o-Matic).
  Stale fetches are refused by the engine; the GUI shows the reason.
- Art: per-system fetch with kind checkboxes (box / logo /
  screenshot / title), missing-art report. Existing files are a
  cache and are not re-fetched.

### 4.7 Settings

Config file editing through `crm-core::config`: library root, DAT
dir, `[convert]` tool paths (with detected versions shown, same
gates as the CLI), `[export]` defaults, `[art]` providers,
per-system `convert_to_chd` defaults, library archive format.
Saving validates; an invalid file is never written.

## 5. Provenance: "this was bin/cue before import"

Source of truth: **per-entry sidecar** `library/<system>/meta/<Entry
Name>.toml` (location already reserved in docs/05 §4). It records:

```toml
[provenance]
original_format = "bin/cue"          # iso | gdi | ccd | img | ...
original_files  = ["game.bin", "game.cue"]
original_crc32  = "A1B2C3D4"         # DAT hashes, recorded pre-conversion
original_md5    = "..."
original_sha1   = "..."
converted_to    = "chd"
converted_at    = "2026-12-28T14:30:00Z"
tool            = "chdman 0.289"
```

Rationale: portable (travels with the library), human-readable,
survives any index rebuild, and the recorded original hashes keep the
entry DAT-verifiable after the original file is gone. There is **no
database** in the project; if one is ever added it must be a derived,
rebuildable cache from DATs + meta files + a filesystem scan — never
the authority. The Library screen renders provenance as a badge;
`crm verify` reports it.

## 6. Library settings (policies vs. facts)

| Setting | Scope | Effect |
|---|---|---|
| Archive format (zip / 7z / tar.xz / none) | `[library]`, per-system override | New imports of loose files and `crm merge`. Never silently repacks existing files — that is an explicit pass. |
| Convert disc images to CHD | Per-import toggle, per-system default | Import flow only, with the stage/verify/quarantine guarantees of §4.3. |
| Everything else | Existing config sections | Unchanged; GUI edits through `crm-core::config`. |

`tar.xz` is new engine work: `ArchiveKind` today is only
`Zip`/`SevenZip` (crates/crm-core/src/plan.rs), so `crm-archive`
needs a tar+xz writer and dispatch before the setting can offer it.

## 7. Build order

1. **Shell + completeness view** — `crm-gui` crate, iced app, sidebar,
   read-only scan against a real DAT. Proves plumbing. **Done**
   (commit `d85891a`).
2. **Import workbench** — dry-run preview, jobs, cancel. Most testing
   goes here; preview output is property-tested against the CLI.
   **Done** (commit `247297f`): `src/import.rs` previews via
   `crm_fs::prepare::build` and applies the exact previewed plan
   through `crm_fs::execute::apply`; editing any input invalidates the
   preview. Note: `execute::apply` has no cancellation hook yet, so a
   running apply is not interruptible from the GUI — the journal
   makes a re-run after a crash safe instead.
3. **Verify / Merge / Export** — same job pattern. **Done**
   (commit `c638530`): `src/store_screens.rs` — Verify is read-only
   against `crm_store::verify`; Merge and Export preview via dry run
   and apply the same inputs, invalidating the preview on any edit.
   Export filters parse comma-separated regions/languages and expose
   trusted-only / BIOS / GoodTools toggles.
4. **Convert / DATs / Art** — same job pattern, lower risk. **Done**
   (commit `c314e04`): `src/phase4.rs` — Convert resolves the tool from
   an optional override field, else PATH (config lookup lands with
   phase 5 settings); DATs calls `crm_providers::fetch` with the
   Redump code / libretro official-name input; Art loads the DAT
   through the shared `load_dat` helper and fetches into
   `<library>/<slug>/artwork/`. Network/tool screens have no live
   unit tests; the pure helpers (slug, input validation) do.
5. **Settings + polish** — config editing, first-run onboarding
   (pick library → fetch a DAT → import a folder), keyboard map.
   **Done** (commit `44b9b59`): `Config::save` in crm-core validates,
   serializes and atomically renames, so the GUI never touches TOML
   directly. `src/settings.rs` edits a `Config` draft (General,
   Sources, Systems, Convert with probed tool versions, Export,
   Art) and saves only through `Config::save`; `src/onboarding.rs`
   is the first-run Welcome shown when no `config.toml` exists, and
   hands off to the DATs screen. Keyboard map: Ctrl+1..9 switch
   screens, Ctrl+I imports, Ctrl+S saves, Esc returns to Library.
   The shell gained a header bar and accent-styled navigation.

## 8. Non-goals

- No web version, no remote access, no accounts.
- No emulation or frontend features (artwork is for RetroArch /
  ES-DE, displayed only as thumbnails).
- No settings shadow state: the config file is the only truth.
- No GUI-only engine features; see §2.
