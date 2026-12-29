# Design Review of Description.txt

Critical pass over the original description: what holds up, what breaks under
scrutiny, and what's missing. Numbered sections; other docs cite them
(e.g. "review §7"). Resolutions are already folded into
`01…05-*.md` — this doc keeps the *why*.

## 1. What holds up (keep as-is)

- **Pipeline framing** (scan → DAT check → managed library → export) is
  exactly the right shape: it's the clrmamepro/igir model with a persistent
  library added, and the persistent-library twist is precisely the gap in
  existing tools. This is the design's core value.
- **Strict source→DAT assignment** is a genuinely good safety idea (prevents
  filing a Genesis ROM into SNES). Keep, and extend to *systems* per source.
- **GoodTools as a legacy acceptor with modern naming authority** is coherent;
  the Description's Sonic Advance example is a clean formalization target
  (see `03-dat-ecosystem.md` §8 — we adopted its rule set).
- **DAT updates with `.old` retention** and **rescan-library recalculation**
  match how DATs actually churn (constant renames/renumbering).
- **/tmp for heavy I/O** is right in principle (see §10 for the caveat).
- **TUI with a command box over basic functionality first** — sound, provided
  §12's constraint is honored.

## 2. Terminology drift to fix now

"Rom", "disk image", "archive" and "collection" are used loosely in the
description. The docs settle on: **Source** (dirty input), **Library** (managed,
DAT-named, canonical), **Export** (rendering for emulation), **Set** (multi-file
disc), **Container** (zip/7z), **Entry** (one library item), **Release** (one
DAT game/version), **Game/merge-group** (all releases of one title). Keeping
these separate prevents the worst class of bugs (treating a container as an
item, or a clone as a game).

## 3. Verification is only as strong as hashing rules

The description says "check against dats" — fine, but the non-obvious rules
must be explicit or the tool will lie about verdicts:

- CRC32 alone collides at library scale: match key is **(size, CRC32)** with
  SHA1/MD5 tie-breakers; SHA1-only DATs (Redump chds) need their own path.
- **Headered systems**: the same game exists as headered/headerless with
  different hashes; No-Intro header XMLs must be honored or thousands of
  handheld ROMs will falsely reject (see `03-dat-ecosystem.md` §1).
- **Bad dumps `[b]`** are *identified* but must not merge as good versions;
  "have" vs "have-but-bad" are different states.
- CHD files satisfy Redump by *stored original hashes* + `chdman verify`,
  not by hashing the CHD container bytes (container hash ≠ content hash).

## 4. Parent/clone merging: No-Intro gives it free, Redump doesn't

No-Intro P/C DATs provide clone→parent links, so cartridge-game merging
("all languages/releases of one game in one archive") is well-founded.
**Redump DATs have no merge links.** Options considered:

- a) never merge disc games in v1 (each disc/release its own entry) — boring,
  safe, honest for multi-disc sets;
- b) heuristic title-stem grouping with user confirmation per title.

→ v1 = **(a)**, with (b) designed-in as a confirmable suggestion later. A
silent heuristic merge of, say, `Game (Disc 1)`/`Game (Disc 1) (Rev 1)` vs
`Game (USA)`/`Game (Europe)` risks ugly false merges; keep the user in the
loop. (Cited from `03-dat-ecosystem.md` §3.)

## 5. "One archive per game" doesn't generalize to discs

Merging "all versions into one archive" works for cartridge ROMs (zips of
small files; emulators read them). Disc images are huge single files where
the *format itself is the container* (CHD/RVZ/ISO), emulators seek inside
them, and zipping a CHD is useless. Resolution: **storage classes per
system** (`02-architecture.md` FR-LIB-3): merged-archive (cartridges, opt-in),
single-file (CHD/RVZ/ISO discs), folder (legacy multi-file sets the user
refuses to convert), and the goodtools class. "Merging in library" thus means
one *entry* with multiple files for carts, and one *entry* linking multiple
disc artifacts for discs — never a zip containing ISOs.

## 6. Conversion is the riskiest feature; constrain it hard

The description casually offers "convert disk images into consistent formats".
In practice:

- Real implementations come from **external tools** — decided (2026-12-01):
  **`chdman`** (MAME, CHD) and **`dolphin-tool`** (DolphinTool, RVZ/GC/Wii);
  others (`wit`, NKit) only if/when their formats come into scope. The
  program must treat them as pinned, versioned dependencies with
  post-verification, never as fire-and-forget subprocesses (risk: tool
  version changes CHD internals,
  DAT hashes still validate because content is fine — that's OK; risk: tool
  bug truncates a track — not OK, caught by § SR-5 verification + quarantine
  instead of delete).
- **Lossy formats are a swamp**: `.ciso`/`.cso` drop zeroed sectors, `.wbfs`
  and `.nkit.*` strip "junk" that Redump *includes* in its hashes, `.cdi`
  applies lossy compression, `.gcz` is lossless but per-sector. Consequences
  baked into the rules (FR-CONV-3, `04-file-formats.md` §5): never present a
  lossy conversion as equivalent, never delete originals, always record the
  equivalence class and the original hash.
- GC/Wii → RVZ must run in *lossless* mode only; Dolphin offers
  "lossy audio" options — off, hard-coded.
- Defaults: **no conversion unless configured**; when configured
  (CHD / RVZ), it only applies to newly-imported items — retro-converting the
  existing library is an explicit, separate, resumable command.

## 7. DAT renames vs library filenames

DATs rename entries constantly (`Rev 1` additions, title fixes). If the
library physically renames files on every DAT update, we cause churn (and
break frontends' saved paths) and multiply failure modes. Resolution:
library names are **snapshotted at file-in time**; DAT updates update the
*DB* (aliases, verdicts, missing/have) and surface a "renamed in DAT" report;
an explicit `crm relabel [--system X]` command performs physical renames
(journaled, dry-runnable) when the user wants. (Cited from
`03-dat-ecosystem.md` §9.)

## 8. GoodTools fallback edge cases the description didn't cover

The Sonic Advance rule handles the common case. The docs pin down the rest
(`03-dat-ecosystem.md` §8): primary-known-bad `[b]` items, same-hash
multi-release, whether GoodTools *renames* anything (it never does — names
stay modern), and that "missing for goodtools" must subtract anything
accepted by the primary layer (Description's requirement, implemented via
hash join).

## 9. Goodtools directory placement

Description: "goodtools dir inside the roms dir". With our layout that means
`library/<system>/goodtools/...` (parallel to normal storage). Kept; it also
makes "exclude the legacy layer from an export" a one-path filter.

## 10. /tmp is not always a temp *disk*

On many systems `/tmp` is **tmpfs (RAM)** — converting 8 GB Wii ISOs there is
a memory bomb. Resolution: scratch dir = config value (default `$TMPDIR`
else `/tmp`), **free-space preflight** (needs ≈ 2× largest set, configurable
factor), and stale-run GC (scratch dirs carry the run-id; startup removes
leftovers from dead runs). The `.crm-journal` itself lives on the *library*
volume so recovery never depends on scratch surviving.

## 11. Config format: TOML, not JSON

Description offered "config.json (or yaml, or toml, whatever's best)".
**TOML**: comments (critical for a hand-edited file with per-source
stanzas), tool-ecosystem norm (Cargo itself), serde support, unambiguous
paths on Windows (`path = 'D:\roms'` literal strings). YAML is worse for
hand-editing (indentation, quoting traps); JSON has no comments. This also
matches how DATs' `.old` dotfile idea stays compatible with tooling.

## 12. TUI: keep it a skin

"Basic functionality first" + command box is fine — but the TUI must expose
the *same* command registry as the CLI (`crm <cmd> …` strings), so every
plan/dry-run/confirm guarantee holds identically. Consequence: ship the core
as a library with a documented command layer; the TUI is ~2k lines of
rendering, and "TBD" never stalls core development.

## 13. Things the description doesn't mention (now requirements/docs)

- **Duplicates across sources** (same dump in 3 dirty dirs): dedupe by hash;
  first-planned move wins, later ones become no-ops (idempotence SR-8).
- **Case-insensitive & long paths** (Windows): rename-collisions and
  >260-char paths (long-path prefix) — `crm-fs` problem, tested.
- **Unicode**: DAT names are ASCII by convention; TOSEC/GDRM names aren't —
  normalization + Windows-illegal char replacement table shared between
  renamer and matcher.
- **Symlinks** in sources: never followed for identity (hash target, treat as
  file), never created by the tool (portability).
- **BIOS/firmware sets**: Redump publishes BIOS dats; treat as a normal
  system category (`bios = true` flag exists in No-Intro naming) — filing
  yes, export opt-in.
- **Multi-disc & dual-sided discs** are Releases with multiple components;
  exports must copy *all* discs of a selected game (or fail loudly).
- **Digital vs physical**: same systems have both (No-Intro eShop dumps vs
  Redump discs); both file fine; 1G1R preferences should be able to say
  "physical only".
- **Reports**: every command emits structured summaries (FR-RPT-1); the
  missing/have matrix per DAT is the killer feature for library owners.
- **DAT revision pinning**: store which DAT revision produced verdicts so
  reports are reproducible across runs (`dat_revisions` table).
- **Performance targets** (NFR-3): hashing is the floor (~2–5 GB/s across
  NVMe with CRC32c-ish throughput); plan UX assumes minutes for big scans,
  seconds for cached ops.
- **`crm propose-format`** for the "log an error so it can be implemented
  later" loop (unknown formats backlog).

## 14. Suggested v1 scope

IN: local DAT parsing (all groups), scan/identify/match of loose files +
zip/7z, strict assignments, verdicts, journaled import (move/copy),
quarantine, library rescan, have/missing reports, merged-archive storage for
cartridges (No-Intro P/C), folder storage for discs, export with filters +
1G1R, GoodTools fallback, CLI.
LATER (designed-for, not built): CHD/RVZ conversion engine, DAT fetching,
art, TUI, TOSEC-centric home computers, Xbox/360/PS3/WiiU verification,
title-stem merge suggestions, Redump subchannel/SBI handling beyond hashing.

## 15. Open questions (need user/product decisions)

1. **Move vs copy from sources by default?** ✅ **Decided (2026-12-01):
   copy by default** — sources stay intact until the user sweeps them;
   `mode = "move"` is a per-source config override.
2. **Default library naming for merged cart archives**: parent's DAT name +
   `.7z`? (affects emulator auto-name display). Proposal: DAT parent name.
3. **Are we OK depending on external `chdman`/`rvz` binaries?** ✅ **Decided
   (2026-12-01): yes** — we depend on **`chdman`** (CHD create/verify) and
   **`dolphin-tool`** (DolphinTool CLI: RVZ create/verify/extract, GC/Wii
   handling) as user-provided binaries: detected from config/PATH, minimum
   versions checked at startup of conversion commands, output always
   verified by us (SR-5) before originals are released.
4. **Is Arcade (MAME/FBNeo) a real goal later**, or explicitly never? It's a
   big model difference (machines, BIOSes, CHD devices).
5. **GoodTools layer: per-system opt-in, or global default-on when a GDAT
   exists?** Proposal: opt-in per system.
6. **Multi-collection**: one tool managing several collection roots (e.g.
   per-machine libraries), or one root only? Current docs assume one root
   per config; multi-root may just be multiple configs.
7. **License** of the project itself? ✅ **Decided (2026-12-28):**
   **MIT OR Apache-2.0** for the Rust workspace. External tools are
   separate processes and DATs/artwork are fetched at runtime, never
   vendored, so no upstream license constrains the choice; `poc/` is
   carved out (its `iso2352.c` stays GPLv2-derived). unrar licensing
   still forces the external-helper route for RAR.
8. **`.iso`→raw reconstruction tier (PC/CD DATs): v1 or later?** The
   mechanics are PoC-proven (`04-file-formats.md` §3 case study;
   `poc/tools/iso2352.c`); it only fires on same-size DAT `.bin` candidates,
   so it's cheap to gate behind config. Proposal: v1 does direct-hash +
   identified tiers only; reconstruction lands as `crm verify --reconstruct`.
9. **DAT auto-update scope now that redump.info downloads are login-free**
   (verified 2026-12-03): auto-update Redump systems from day one, with
   No-Intro via mirrors/manual import only? (Dat-o-Matic must never be
   scraped — see `03-dat-ecosystem.md` §2.)
