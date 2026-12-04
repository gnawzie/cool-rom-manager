# File Formats

What the program must recognize, how it groups files into logical sets, and
the rules for storage & conversion. Requirement IDs refer to
`01-requirements.md`; the FR-CONV-* rules govern conversions.

## 1. Identification layers

1. **Magic sniffing** (fixed-offset signatures) — the only reliable signal.
   Examples: GC/Wii DVD images: "Disc Magic" `0x00D8E701` at offset
   `0x1FF00400`; ISO9660: `CD001` at `0x8002`; CHD: file magic `MCA-` +
   version, info structs like `MCDI`; Sega IP.BIN headers (`SEGA …`
   strings) inside track 3 for Saturn/DC/3DO self-boots; ASCII cuesheet
   `(FILE|TRACK)` lines for `.cue`.
2. **Extension** — a hint used to pick candidate parsers and to render
   unknown-format reports. Never authoritative (`FR` in general).
3. **DAT hashes** — ground truth when the item matches a DAT.
4. **Structural probing** — for anything left: read container TOC (cue track
   table, gdi table, zip central directory, chd `MKVE` mapping header).

Every candidate gets a `Format` tag plus a `confidence` so Match can prefer
hash identity over probe identity.

## 2. Logical sets (multi-file formats)

A **Set** is one logical disc/system unit whose components must live together.
The set engine (in `crm-identify`) owns these rules:

| Set type | Components | Detection / parse | Notes |
|---|---|---|---|
| CUE | `cue` + one data file per `FILE` entry (`.bin`/`.iso`/`.img`/`.raw`/audio) | CUE parser (hand-rolled, property-tested): `FILE`/`TRACK`/`INDEX`/`FLAGS`, `REM`/comment tolerant, quoted filenames, relative paths only | Track count/offsets vs actual file sizes are verified; mismatch ⇒ `IncompleteSet`/`BadSet`, never silently filed |
| GDI + tracks | `gdi` + `trackNN` files | GDI table parsed; validate LBA/sector-size arithmetic | Dreamcast / Naomi / Triforce / Chihiro |
| CCD | `.ccd` + `.img` (+ optional `.sub`) | CCD INI parser | Subchannel in `.sub` or inline |
| MDS/MDF | `.mds` + `.mdf` | MDS reader (structure walk) | Alcohol 120% images |
| NRG | single `.nrg` | Nero format reader | single file |
| MDS/XBI etc. | (per-system, later) | — | |

Set rules:

- Sets are moved/copied/converted **as units**; planning a move of one
  component moves all of them.
- Inside archives, sets are extracted to scratch for verification and then
  handled as one logical item.
- **Orphans**: track/bin files with no owning cue/gdi *anywhere in the scan*
  are reported as `OrphanComponent`; never moved alone.
- CUE canonicalization: when hashing `.cue` for DAT matching, also hash a
  canonicalized form (stable line endings, stable quoting) — Redump cue hashes
  are byte-exact, and user cue files often differ only in line endings. The
  canonicalized hash is a *secondary* match with a recorded `cue-resaved`
  tag (structure identical, text differs).

## 3. Disc image formats (per logical system)

Goal column = canonical library format when `convert_to` is enabled
(FR-CONV-1). "Equivalent check" describes how a non-bit-identical format can
still be verified against Redump.

| System | Inputs to accept | Goal | Verification of goal format |
|---|---|---|---|
| PS1 | bin/cue, ccd/img(/sub), nrg, mds/mdf, iso(+cue), pbp, chd, ecm, compressed (gz/bz2/zip/7z) | **chd** | `chdman verify`; DAT hashes include chd md5 *and* original component hashes |
| PSP | iso, cso (lossy), chd, pbp | **chd** | `chdman verify`; `cso → iso` first (lossy: flag it) |
| PS2 | iso, bin/cue, zso?, chd | **chd** | chdman verify |
| Saturn | bin/cue, chd, (ccd, nrg) | **chd** | chdman verify |
| Mega-CD | bin/cue, chd | **chd** | chdman verify |
| PC Engine CD / TurboGrafx CD | bin/cue, chd, (iso+cue) | **chd** | chdman verify |
| 3DO | iso, bin/cue, chd | **chd** | chdman verify |
| Neo Geo CD | bin/cue (PDF), chd | **chd** | chdman verify |
| PC-FX / Pippin / CD-i / Amiga CD(32/CDTV) / FM Towns / X68000(CD) | bin/cue variants, iso, chd | **chd** | chdman verify |
| Dreamcast | **gdi + tracks**, cdi, chd, (mkdisc raw) | **chd** (gdi→chd) | chdman verify; `.cdi` lossy (DC's own compression) — keep original hash, flag `lossy-source` |
| GameCube | iso/gcm, gcz (lossless), ciso (lossy), rvz, nkit.iso/nkit.gcz (junk-stripped) | **rvz** | expand + compare application-partition hashes (wit `--compare` or equivalent); DAT hashes are raw-iso based |
| Wii | iso, rvz, wbfs (junk-stripped), ciso (lossy), wia, nkit.iso | **rvz** | as GC |
| Wii U | iso (raw), wud, wux, nkit.wud | **rvz?** (later phase) | redump covers; conversion tools exist (wit); consider out-of-v1-scope |
| Xbox / Xbox 360 | raw iso, xiso, god (360), chd | keep (out of v1) | DAT hashes are raw-data based; v1 = identify + report only |
| PS3 | iso, bin/cue, ps3iso | keep (out of v1) | |
| Xbox One / PS4/5, Switch digital | nsp/xci, nsp etc. | keep | covered by No-Intro (digital), no conversion |

(v1 scope note: rows marked "out of v1" get **identification, filing and
reporting** only — no verification/conversion — matching the
Description's "log an error if it encounters a new one so it can be
implemented later" philosophy.)

### Case study: WBFS (PoC-verified 2026-12-02, `Endless Ocean_[RFBE01].wbfs`)

Format ("WBFS blob" as read by Dolphin — distinct from the libwbfs
partition layout): 512 B header (`WBFS`, BE u32 hd-sector count,
u8 hd_sector_shift=9, u8 cluster_shift=21, disc table @0x0C); at
`0x200` a **copy of the first 0x100 disc bytes** (game ID, title!); at
`0x300` the WLBA: 4482 BE-u16 entries, `0` = not stored, `N` = stored at
file offset `N << cluster_shift` (last block may be short); data blocks
follow. Tools append private extensions inside the disc-header copy
(e.g. WiiBackupManager's `MD5#` marker @0x2EC — a *tool-internal* hash,
not a Redump-matchable one; crm must not treat it as verification).

Reconstruction (implemented + run in Python): placing stored clusters
back at `wlba_index << 21` and zero-filling yields a structurally
walkable ISO — **but it can never hash-match a Redump dump**, for two
independent reasons, both observed in the sample: (1) WBFS drops
"unused" 2 MiB clusters (junk, and the anti-piracy junk holes *inside*
partitions), restoring them as zeroes; (2) real circulating WBFS files
were made from already-scrubbed ISOs — the DAT-matching attempt produced
CRC `A6E36A93` vs Redump `AD392B40`.

Scrub level of this sample, read from the rebuilt image (the first probe
of these fields was wrong: the signature mode/length u32 pair at `+0x00`
is intact and must **not** be read as the partition magic, which lives at
`+0x08`). Actual layout of the sample:

| field | ISO offset | state |
|---|---|---|
| disc header (ID `RFBE01`, title) | `0x00000` | intact ⇒ identification works |
| ticket | `0x1A240` | **all zero** — scrubbed |
| TMD | `0x30000` | **all zero** — scrubbed |
| partition 0 signature + lengths | `0x40000` (`+0x00`) | intact — kept so tools can find partitions |
| partition magic `ROPU` | `+0x08` | zeroed |
| ancillary/apploader offsets, data size | `+0x20..+0x38` | only the first field survives ⇒ layout garbage |
| H4 root digest, `verification.bin` SHA1 | `+0x60`, `+0x74` | zeroed |
| UPDATE partition | `~0x2300000` | absent — exactly one partition signature in 128 MiB, 0 `ROPU` hits in 512 MiB |

So for a scrubbed source like this, *neither* DAT hashing nor disc
self-verification is possible: `identified` is the ceiling, and crm must
say so instead of claiming "verified" or "bad dump".

**Design rule (matches FR-LEGACY two-tier thinking): disc matching is
tri-state, not binary.** For trimmed/lossy disc formats
(wbfs/ciso/zso/nkit; rvz stores originals CRC so it's better):

- `verified` — hash (or expanded-image hash) matches the DAT;
- `identified` — disc header game ID + DAT `serial` pin the exact
  release (RFBE01 → `RVL-RFBE-USA` → "Endless Ocean (USA) (En,Fr,Es)"),
  integrity only assertable via the disc's own partition hash tree
  (H3/self-verification, Dolphin/wit style) or by comparison against
  another copy;
- `unknown` — nothing matched; report.

A trimmed format must therefore **never** be reported as "bad dump" on
hash mismatch; and Redump DATs hash the trimmed-size dump (4,699,979,776
B for Wii single layer = 2,294,912 × 2048), a detail the matcher must
use when expanding images for hashing. libretro's Redump Wii mirror
(carries `serial` fields) is sufficient for identification; official
DATs additionally carry P/C + version metadata.

### Case study: PC collection vs Redump "IBM - PC compatible" DAT (PoC-verified 2026-12-03)

Run against the user's `/mnt/.../Games/PC/` (66 GB): 12 `.iso` files + 1 ISO
inside a `.7z`, hashed against the freshly downloaded 2026-12-03 DAT (62,582
games). Result: **2 verified, 11 identified-only — and every non-match
explained.**

- ✅ `Grezzo2FINAL.iso` → sha1 match `Grezzo 2 (Italy) (En,It).iso`.
- ✅ `Myst III - Exile (...).7z` → inner `Myst III - Exile (USA) (...) (DVD-ROM).iso`
  sha1-matches the DAT **through the archive** (stream `7z x -so` → hash; no
  temp file). This validates archive-member-level matching for the DAT tier.
- ❌ `RCT2.ISO`: raw size exactly equals the DAT `RollerCoaster Tycoon 2
  (USA).bin` (282,498 sectors × 2352) — same disc geometry — but all three
  header/ECC reconstruction variants hash differently. The ISO filesystem
  explains it: volume created 2002-09-04, `American/rct2.exe` dated
  2002-08-30 ⇒ a patched repack of the 2001-10 v1.0 disc. Content-level
  difference; no reconstruction can ever match. Classification: *identified
  (modified from original release)*, never "bad dump".
- ❌ `Math Blaster Episode 2.iso`: also exact raw size match with the DAT
  1997-01-08 bin, still no hash match — it is a **Mac/PC hybrid** (TOAST
  builder, Apple system id; ISO9660 volume occupies only the first 166.8 MB,
  Apple partition data appended after). Hybrid/mode2 payloads are not
  recoverable from a 2048 B/sector ISO.
- ❌ `Half-Life GOTY.iso` and similar multi-session CD releases: the DAT entry
  is 28 track `.bin`s (732 MB raw, multi-session); a data-only single-file
  ISO cannot match that file split, whatever the content.
- ❌ remaining ISOs: no DAT release with matching geometry at all (different
  edition/region, or the DAT doesn't carry that release; `rld-mrc2.iso` is a
  scene DVD rip, as expected).

**Design rules derived (PC/CD systems, generalize to all cue/binary DATs):**

1. Hash `.iso` directly first (covers DVD-era DAT `iso` entries — the two
   hits here were both DVDs).
2. On miss, offer the **`.iso`→raw reconstruction tier**: expand the 2048
   B/sector image to MODE1/2352 (and MODE2/FORM1) with regenerated EDC/ECC
   and hash-compare against same-size DAT `.bin` entries. Neill Corlett's
   EDC/ECC core (~150 lines, proven in unecm/CHD) is deterministic, so a
   clean single-MODE1-track backup of a DAT release *will* reproduce the
   dump byte-for-byte. Keep it opt-in (extra full-file pass), cache results.
   Reference implementation: `poc/tools/iso2352.c`.
3. Multi-member DAT releases (cue + N track bins): a match requires all
   members; a lone ISO ⇒ *identified*, never "bad dump".
4. Identification fallback for PC images: ISO9660 volume identifiers
   (`RCT2`, `LOSTCITY`, `PUTTZOO`, Joliet names) + title lookup in the DAT —
   exactly the same tri-state ladder as the WBFS case above.
5. Archive transparency pays off: the Myst III DAT match would be invisible
   to any tool that refuses to hash inside `.7z`.

## 4. Cartridge/handheld formats (v1 common set)

| Family | Formats (magic-level) | Header note |
|---|---|---|
| NES/Famicom | `.nes` (iNES `NES\x1A`), `.fds`, `.unf` | iNES header vs raw: No-Intro DATs hash *with* header; header XMLs cover rest |
| SNES/SFC | `.sfc` (raw), `.smc` (with 512B copier header), `.fig` | headerless canonical; `.smc` header stripped for hashing when DAT expects |
| GB/GBC/GBA | `.gb`, `.gbc`, `.sgb`, `.gba`, `.agb`, `.ngp`, `.ngpc`, `.ws`, `.wsc`, `.vb` | GBA: 156-byte NOP header variants; No-Intro hashes with whatever header the DAT covers — use header XML |
| N64 | `.z64` (big-endian native), `.v64` (byte-swapped), `.n64` (word-swapped), `.ndd` (7z'd N64DD) | same ROM, 3 byte orders — normalize to z64 for hashing |
| Genesis/SMS/GG/32X | `.md`, `.gen`, `.bin`, `.smd`, `.sms`, `.gg`, `.32x`, `.kcode` | `.bin`/`.smd` Mega-CD *ROM* region vs Sega-CD ambiguity — DAT decides |
| PCE/SGX | `.pce`, `.sgx` | header 32-byte variants (no-intro dats) |
| Atari 2600/7800/Lynx | `.a26`, `.a78`, `.lnx` | padding sizes vary — DAT hash decides |
| DS/3DS | `.nds`, `.dsi`, `.3ds`, `.cci`, `.cia` (No-Intro digital) | big files; hash stream |
| Switch | `.nsp`, `.xci` | No-Intro digital DATs; retail card hashes vs dump hashes differ |
| Home computers (later) | `.adf`/`.ipf` (Amiga), `.tap` (ZX), `.d64` (C64), `.t64` (C64 tape) | TOSEC territory; v1 = unknown-but-logged unless DAT provided |

Also handled: bare `.bin` everywhere (magic+DAT decide), `.7z` inside `.7z`,
`.gz`/`.bz2`/`.xz`/`.zst`/`.zip` wrapping any of the above, and No-Intro
"Pack" style `.7z` (No-Intro itself ships some large systems compressed).

## 5. Compression & conversion policy (FR-CONV-*)

### Lossless conversions (allowed as background default when enabled)

| Conversion | Tool | Notes |
|---|---|---|
| bin/cue, iso+cue, ccd, nrg, mds/mdf → **CHD** | `chdman createcd` | Lossless incl. subchannel/flag data. CHD is the universal target: emulators read it, DATs hash it. Verify `chdman verify` + recheck DAT's original-component hashes stored inside the CHD. |
| gdi + tracks → **CHD** | `chdman createcd -i *.gdi` | Same; frees users from folder-of-tracks. |
| cdi → (keep or lossy-flag) | — | CDI uses Sega's lossy compression; converting *to CHD* re-wraps lossy content — allowed only when the *original cdi hash* is recorded and shown. |
| iso/gcm/gcz/wbfs/ciso → **RVZ** | `dolphin-tool` (DolphinTool, nsisolo-based) | RVZ keeps all sectors by default (lossless container). Lossy options must never be enabled by us. Verify by expanding and comparing data-partition hashes against the DAT entry. |
| zip store ↔ zip deflate; tar repack | internal | metadata-only transformations |

### Lossy formats: identify, record, never "improve" silently

`.ciso` (zero-block dropping), `.cso` (same idea, PSP), `.wbfs` (junk/update
partition removal — game data intact), `.nkit.*` (junk removal, partial
recovery exists), `.cdi` (lossy compression), `.wia` (lossless container but
not DAT-hashable), `.zso` (PSX-specific compression).

Policy (FR-CONV-3): these are filed with a `lossy` tag and *their own* hash;
they satisfy Redump only via documented equivalence (expand and compare, or
NKit recovery). A `convert to chd/rvz` run may re-wrap them but the report
must state the equivalence class, and originals go to quarantine, never
deleted (SR-2).

### Never convert

- Anything without a stable verification path (v1: Xbox/360/PS3 media).
- Archives containing multiple logical items → extract, evaluate children,
  rewrap children (never re-compress a zip into 7z wholesale).

### Storage compression for cartridge ROMs

The library may keep cartridges inside `.7z`/`.zip` (emulators accept).
Rules: never compress disc images inside zip (streaming/seek pain);
prefer `.7z` (LZMA2) only when the user opts in; default for cartridges is
DAT-named files/containers with lossless inner bytes, DAT hash always
computable without re-compression ambiguity.

## 6. Archive engine (`crm-archive`)

- Read: zip (store/deflate/zstd), 7z (LZMA/LZMA2), tar.gz/bz2/xz/zst,
  single-file gz/bz2/xz/zst. RAR via external `unar`/`7z` binary (v1: read
  only, with "install helper" error if absent).
- Write: zip (store/deflate), 7z (LZMA2) via `sevenz-rust`, with `7z` binary
  fallback.
- Inner files are addressable (`container!inner/path`) throughout the
  pipeline; hashing never writes extraction to disk (streaming).
- **Zip-slip / symlink safety** (SR-7): reject absolute paths, `..`, and
  device entries; materialize with sanitized relative paths only.
- Encrypted archives: verdict `Encrypted`, file stays, is reported, and is
  never force-attempted.
- Nested archives recurse to configured depth (default 2) with cycle guard.

## 7. Unknown / future formats (FR-SCAN-4)

On any recognition failure, record and continue:

```json
{ "path": "...", "size": 123456, "sha1_head": "…", "magic": "hex…",
  "ext": ".xyz", "dir_context": "Sega Saturn/", "tried": ["cue","ccd","mds"] }
```

The `unknown_formats` table + report makes "so it can be implemented later"
a concrete backlog, and gives the (future) user-prompted
`crm propose-format <path>` hook.

## 8. ROM headers (FR-DAT-7/8)

Many DATs hash the dump **as dumped**, hardware header included (iNES
header, SNES copier `.smc` 512-byte header, GBA boot block, …). The header
machinery:

- **No-Intro header XMLs** (per system, published alongside the DATs and
  consumed by DAT-o-MATIC/clrmamepro) describe each header: signature bytes
  at a given offset, header size, and the expected hash of the *headered*
  file. They make two things possible and safe:
  1. **detection** — know with certainty whether a file carries the header;
  2. **lossless reheader/strip** — remove or re-add exactly the header bytes
     (the clrmamepro model).
- **Matching strategy:** try, in order — file as-is; file minus signature-
  matched header; file plus known header for the system — plus N64's three
  byte-order variants (`z64`/`v64`/`n64`). The successful transform is
  recorded on the match (`matched: header-stripped`), so reports explain
  themselves.
- **Storage policy:** the library keeps **DAT-exact bytes** — normally the
  headered original — so hashes match without transforms. Stripping is an
  explicit `crm reheader [--strip|--add]` command: planned, journaled,
  verified; originals to quarantine (SR-2).
- **Never** strip by heuristics (size mod 512 etc.) — false positives are
  silent data loss. Signature miss ⇒ leave bytes alone, match by whatever
  hash works, tag accordingly.
- `test_source/` fixtures include headered `.smc` dumps with `[o1]`
  overdump variants — real cases of "file bigger than the DAT size" that the
  matcher must not choke on.
