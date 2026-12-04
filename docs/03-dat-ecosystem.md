# DAT Ecosystem Research

How No-Intro, Redump, TOSEC, GoodTools, and the Libretro database work, what
their files look like, how the program obtains/updates them, and how the
program matches a messy collection against them. Requirement IDs refer to
`01-requirements.md`.

## 1. DAT files in general

A DAT is a catalog: *game → one or more files, each with size + checksums*.
Two dominant serializations (both often use the `.dat` extension):

**Logiqx XML** (No-Intro "P/C XML", Redump XML, Libretro mirrors):

```xml
<?xml version="1.0"?>
<!DOCTYPE datafile PUBLIC "-//Logiqx//DTD ROM Management Datafile//EN" ...>
<datafile>
  <header>
    <name>Nintendo - Super Nintendo Entertainment System</name>
    <version>20261125-001203</version>
    <date>2026-11-25 00:12 UTC</date>
    <category>Original</category>
  </header>
  <game name="Super Metroid (USA, Europe) (En,Fr,De) [!]">
    <description>...</description>
    <rom name="Super Metroid (USA, Europe) (En,Fr,De) [!].sfc"
          size="1048576" crc="92717274" md5="..." sha1="..."/>
    <!-- disk-based entries instead use multiple <rom>/<part> for cue/bin/chd/tracks -->
  </game>
  <!-- P/C dats: clones reference parent via <game cloneof="..."> / cmpro mergeof -->
</datafile>
```

**CLRMamePro text ("deprecated" format)** — same content in CMPro's s-expression
style (`clrmamepro ( name ... ) game ( name ... ) rom ( name ... crc ... )`),
plus merging info (`mergeof`, `cloneof`). Still widely used; Redump offers it
explicitly.

Parsing notes that bite in practice:

- Same hash can appear in multiple games (regional re-releases, hacks); the
  matcher must handle one hash → many Releases.
- Headered systems (handhelds, N64, some Sega): the DAT CRC covers
  *headered* bytes. CMPro uses external header XMLs (No-Intro publishes
  them; `auto-datfile-generator` mirrors). The identifier must be able to
  hash *file* and *file-minus-header* and accept both with a recorded tag.
- Disk DATs carry hashes for several equivalent serializations of the same
  disc (`.cue`+`.bin`s, `.chd`, sometimes `.nrg`/`.iso`); md5 of the `.cue`
  text file itself is one of the match keys — a re-saved CUE (line endings)
  breaks it, so we hash the *reformatted canonical cue* too and keep a
  fallback structural match (track table + data track hashes).
- `<comment>` fields are free text ("(64M)", "Requires SRAM", disc keys…) —
  capture, don't interpret, except known No-Intro comments.

## 2. No-Intro

- **Scope:** cartridge/handheld/digital-console systems ("to the closest
  representation of the original hardware"). Physical optical media belongs to
  Redump; No-Intro covers some digital/storefront and modern Nintendo media.
- **Authority:** de-facto standard for cartridge verification.
- **DAT availability (verified 2026-12):**
  - *DAT-o-MATIC* (`datomatic.no-intro.org`) sits behind a Terms-and-Conditions
    gate (session cookie), and its downloads are **aggressively anti-scraped** —
    unauthenticated probing returns an error page plus an automatic multi-day
    IP/client ban message. → **crm must not scrape it.** Fetch path is the
    registered-user API *only if the user configures credentials*; otherwise
    the user downloads manually and `crm dat import` ingests the file.
  - Header XMLs are plain public files at `datomatic.no-intro.org/stuff/`
    (e.g. `header_nes.zip`, `header_lynx.zip`, `header_fds.zip`) — safe to
    fetch from mirrors; the ban trap applies to the download pages only.
  - **Community mirrors** (scriptable, no ToS games): libretro-database
    `metadat/no-intro/*.dat` — clrmamepro-format, **hash-complete**
    (crc/md5/sha1), regenerated regularly (verified: 2026.11.14, e.g.
    `Atari - 2600.dat` 901 games, SNES 3,746 games). Caveat: derived
    snapshot — no parent/clone links, may lag or rename vs upstream; good
    as fallback/verification source, official P/C XML still preferred for
    merge decisions. `hugo19941994/auto-datfile-generator` publishes daily
    clrmamepro "WWW profile" XMLs (`no-intro.xml`,
    `no-intro_parent-clone.xml`, `redump.xml`) — a useful discovery
    mechanism, but the actual DAT download still lands on Dat-o-Matic.
  - Real-world official DATs (P/C XML incl.) are also committed as test
    fixtures in the igir repo (`test/fixtures/dats/snes/`) — convenient
    reference samples of the exact upstream format.
- **Naming convention** (the format the Description calls "modern naming"):
  `[BIOS flag] Title (Region[, Region…]) (En,Fr,…) (Rev N|vN) (Beta|Proto|Sample)
  (Additional) (Special) [(Unl)] [[b]]` — only Title and Region are mandatory.
  Key facts for the parser:
  - Regions: full names in parens — `(USA)`, `(Japan)`, `(Europe)`, `(World)`,
    multi `(USA, Europe)`; ISO-639-1-based language codes `(En,Ja)` (only when
    >1 language); `(Rev 1)`, `(v1.1)`.
  - Devstatus: `(Beta)`, `(Proto)`, `(Sample)`, numbered when multiple; build
    date may go in `(2020-01-01)` additional field.
  - `[b]` marks a known-bad dump; `(Unl)` unlicensed; `nodump` entries exist
    in DoM but not in DATs.
  - Titles use `(Uppercase)`, articles moved to the end with a comma
    ("Legend of Zelda, The"), Hepburn romanization for Japanese.
- **Parent/clone:** P/C dats mark each clone with its parent; clones are the
  additional regional/language/revision releases. This drives FR-DAT-5 merging
  and "one game" grouping.
- **Header XMLs:** No-Intro publishes header-detection XMLs per system used by
  CMPro/DAT-o-MATIC to identify and strip headers; `crm-identify` consumes
  them (FR: headered vs headerless matching).

## 3. Redump

- **Scope:** optical/disc-based systems — PS1/PS2/PSP, Saturn, Dreamcast,
  Mega-CD, PC-Engine CD, TurboGrafx CD, Neo Geo CD, 3DO, PC-FX, Pippin,
  GameCube, Wii, Xbox/360, FM Towns, Amiga CD/CD32/CDTV, X68000, arcade
  optical systems (Naomi, Chihiro, System 246, Triforce…), and BIOS sets.
- **Authority:** the standard for disc verification; recommends CHD for
  storage; coordinates with MPF (media handling) for dumping.
- **DAT availability (verified 2026-12-03):** the project moved to
  **`redump.info`** in June 2026; per-system DATs download directly as a zip
  with the logiqx XML inside and **no login**: `GET https://redump.info/datfile/<SYS>`
  (e.g. `/datfile/PC`, `/datfile/WII`; system codes match the old site). This
  is the clean scripted-update path for disc systems — no scraping etiquette
  problems. The old `redump.org/downloads/` layout (XML + cmpro DAT per system,
  cuesheets `/cues/<sys>/`, GDI `/gdi/dc/`, SBI/LSD subchannel data, PS3 disc
  keys, BIOS DATs, periodic "all DATs" bundle) still documents what a fetcher
  can ask for beyond the XML; support both plus manual `crm dat import`.
  Also verified: `https://redump.info/datfile/PC` = "IBM - PC compatible"
  (2026-12-03), 62,582 games, logiqx XML with `id` (disc ID), `serial`,
  `version` and per-rom `hash`/`serial` attributes.
- **Naming:** similar flag style to No-Intro (region, languages, disc number:
  `Game (USA) (En,Fr,De) (Disc 1)`, `(Rev 1)`, `(Beta 1)`, `(Proto)`,
  `(Demo)`, `(Aftermarket)`) but *not* identical — e.g. multi-disc naming,
  side-of-disc (`(Side 1)`/`(Side 2)`), and the trailing `!`-style markers
  differ across eras of the project. The parser must be lenient and
  redump-specific where needed.
- **DAT structure:** each game references the *exact files* of the release:
  cue + track files (`.bin`), or the `.chd`, with sha1+md5+crc per file plus a
  header hash on cue; dual-layer DVDs, .gdi+track sets for Dreamcast/Naomi,
  and DVD-ISO for GC/Wii (`iso` with application-partition hashes, update
  partition excluded on Wii). GC/Wii dats hash the raw `.iso` — meaning `.rvz`/`.ciso`
  never hash-match and need structural verification (compare extracted data
  partitions or `wit`/`nkit` equivalence tooling). → Conversion/reversibility
  rules in `04-file-formats.md`.
- **IBM PC DAT reality (verified 2026-12-03 against a real collection):** the
  "IBM - PC compatible" DAT is the messiest of them all: ~141k `.bin` + ~51k
  `.cue` entries vs only ~11.4k `.iso` entries (the latter mostly DVDs). PC
  releases are heavily multi-session / multi-track / mixed-mode / Mac-hybrid,
  so most CDs are cataloged as raw 2352 B/sector track sets; a single
  data-only `.iso` of such a disc **cannot** hash-match even when it is a
  perfect backup of the same release. Consequences for matching are worked out
  in the case study in `04-file-formats.md` §3 (`.iso`→raw reconstruction
  tier, tri-state classification, archive-member hashing).
- **No parent/clone merging** in redump dats: clones (regional ports of a disc
  game) are separate entries; "game grouping" for merging must come from the
  shared *title stem* + manual overrides. (Design decision: title-stem
  grouping is a heuristic that the user can confirm/correct per game — see
  review doc.)

## 4. TOSEC

- **Scope:** everything, including home computers (Amiga, Atari ST, C64,
  Spectrum, …), which No-Intro/Redump don't cover. Cataloging project — no
  ROM hosting.
- **State:** effectively archival since ~2010s; last DAT pack release
  2024-05-17 (4,245 dats, >1M sets). Still valuable for computers and
  obscure systems.
- **DAT availability:** `tosecdev.org` → Downloads → DATfiles (zipped packs
  per project: TOSEC-Main, TOSEC-ISO, etc.; site account may be required).
  "ISO" dats are *not* the roms — they're dats describing disc sets.
- **Naming (TNC):** `Item (Platform) (Year Developer) [version flags]`, e.g.
  `Some Game (Sega Genesis)(1992)(Sega)[!].bin`. Differences that matter:
  flags in **square brackets** (`[!]` verified, `[b]` bad, `[r1]` rev,
  `[!]`-vs-`[]`, `[demo]`, `[beta]`, `[a]` alt, region/country codes like
  `(USA)`, `(France)`), platform naming is long and inconsistent across set
  ages ("Sega Mega Drive", "Sega Genesis", "Sega-Genesis"…). TNC prescribes
  flag ordering; old items violate it. Parser: lenient, best-effort, and TOSEC
  names are never authoritative for *our* library naming when a modern DAT
  also covers the item.
- **Matching:** TOSEC hashes are mostly CRC32; SHA1 coverage is thin. So TOSEC
  matching is (size,crc32) + name-structure corroboration; ambiguous matches
  must be reported, not silently filed.

## 5. GoodTools (legacy)

- **Scope:** Gen 1–5 consoles + classic home computers; the original naming
  scheme, e.g. `Sonic Advance (USA) [b+]`, `Sonic Advance (U)(Prototype 1)`.
- **Structure:** a suite of Windows shareware tools (`GoodNES`, `GoodGEN`,
  `GoodGBA`, `GoodN64`, …) each implementing its own merge/rename rules.
  The DATs (not the tools) are what we need — and note: the official
  downloads contain **no `.dat` file** (verified against GoodSNES v2.04:
  it ships the `.exe`, docs, and Have/Miss lists). Community mirrors supply
  the generated DATs — verified working source: `SnowflakePowered/opengood`
  repo, `dats/Open<SYS>.dat` raw logiqx XML with crc/md5/sha1 (OpenSNES
  v3.27: 24,486 games; Open2600 v3.14: 7,204), also Eggmansworld Datfiles
  release. Treat one DAT per Good* tool per system. `GoodCodes.txt` (in
  `test_source/_reference/`) is the canonical flag legend.
- **Flag mapping (subset the parser must know):**
  - Region: `(U)`, `(E)`, `(J)`, `(U,E)`, `(Asia)`, … → map to canonical
    regions. Older sets (GoodSNES v2.04, verified in `test_source/`) use
    one-letter codes `(J)`/`(U)`/`(E)` plus `(PAL)`; newer ones spell full
    names — the parser must accept both.
  - Quality: `[!]` (good), `[b]`/`[b+]` (bad/known-bad-but-identified), `[ ]`.
  - Kind: `(Beta)`, `(Beta 2)`, `(Demo)`, `(Demo X)`, `(Proto)`,
    `(Prototype 1)`, `(Sample)`, `(Aftermarket)`, `(Pirate)`, `(Unl)`,
    `(Hack)`, `(Fixed)`, `(Trainer)`, `(En,Fr)`, `(Rev 1)`, `(v1.0)`.
  - GoodTools' *merged sets* (one zip per game with all variants) prefigure
    our merge feature; its DAT `merge` relationships are parseable by
    `crm-dat`.
- **Role in the design (FR-LEGACY-*):** fallback acceptor. Never names items;
  never overrides primary verdicts. Mapping goodtools→modern "same release"
  is by hash intersection; when hashes are equal the item is marked have for
  both (Description's "Sonic Advance" rule).

## 6. Libretro database (secondary source)

- `github.com/libretro/libretro-database`: mirrors of No-Intro/Redump/MAME
  DATs, custom curated dats, compiled `.rdb` (protobuf) used by RetroArch,
  and **metadats** (developer/publisher/original publisher per name). Also
  the base of RetroAchievements hash identification.
- Role: (a) easy-to-fetch DAT mirror when upstream sites are awkward
  (raw.githubusercontent URLs, per-system files); (b) developer/publisher
  metadata enrichment; (c) thumbnail naming reference (see
  `05-art-metadata.md`). Not an authority for verdicts.

## 7. Canonical internal model

All DAT groups parse into one model (`crm-dat` → `crm-core` types):

```text
DatSet   { group: NoIntro|Redump|Tosec|GoodTools|Libretro|Custom,
           system, name, version, date, source_path, sha256 }
           // `name` = the DAT header's official system name, e.g.
           // "Nintendo - Super Nintendo Entertainment System" — used as the
           // library dir / display name default (see 02-architecture.md)
Release  { id, dat_set, name_raw,
           parsed: ParsedName { title, alt_title?, regions[], languages[],
                                version?, devstatus: Release|Beta|Proto|Demo|Sample|Aftermarket|Pirate|Unl|Hack?,
                                additional[], special[], revision?, bad_dump: bool,
                                disc: { disc_no?, side? }?, bios: bool },
           components: [FileSpec { name, role: Data|Cue|Gdi|Track|Sub|Key,
                                   size, crc32?, md5?, sha1?, header?, merge? }],
           parent: ReleaseId?   // P/C info where available
           comment: string? }
```

Rules:

- **Identity of a release** = (dat_set revision, DAT entry). **Identity of a
  physical thing** = hash set of its components. Cross-group joins happen via
  hash sets (`sha1 ∩` preferred, `crc32+size` for GoodTools/TOSEC).
- **Canonical display name** for a game = name from the *primary* DAT of its
  system; other groups' names are aliases (goodtools name stored as alias —
  Description's naming rule).
- Filter predicates (export: "USA only", "non-prototype") operate on
  `ParsedName`, never on raw strings, so they work across groups. Region and
  language codes normalize to internal enums (`Region::Usa`, `Lang::English`
  …) with a mapping table per group.

## 8. Primary + GoodTools fallback algorithm

Per system with `primary = nointro|redump` and optional `legacy = goodtools`
(FR-LEGACY-2):

```
1. Identify all candidates; match against primary DAT.
   accepted_primary = candidates with trusted match
2. Library filing: accepted_primary → library entries, names = primary names.
3. rest = candidates not accepted by primary
4. Match rest against goodtools DAT (hash join).
   accepted_legacy = trusted-or-known-good matches per goodtools rules
5. accepted_legacy → library/<system>/goodtools/ (merge rules apply)
6. Verdict bookkeeping per release:
     have[primary]  = primary releases matched by step 1
     have[legacy]   = goodtools releases matched by step 1 (hash join) ∪ step 4
     missing[g]     = releases of g − have[g]
7. Anything unmatched by both = leftovers → report; quarantine only if user
   orders it (SR-2).
```

Edge cases handled explicitly:

- **Primary `[b]` entries** (known-bad dumps in No-Intro): a file matching a
  bad-dump hash is *identified* but filed as `BadDump`, never merged as a
  good version; if GoodTools lists it as `[b]` too it stays rejected (good
  tools agree it's bad); if GoodTools considers it good, it lands in the
  goodtools layer (it is exactly the kind of prototype/bad-dump leftover the
  Description wants collected).
- **Same hash in two primary releases** (identical content under different
  regional names): file once, record both Release links, prefer the
  region-priority name.
- **Bad dumps masquerading across sources** (same CRC in multiple dirty
  dirs): duplicate detection dedupes by content hash before planning moves.

## 9. DAT update lifecycle

- Fetch → verify header (parse, version newer than installed) → stage in
  scratch → atomic replace in `dats/<system>/`; with `delete_old_dats = false`
  the previous file is renamed `.datN.dat.old` exactly as the Description
  sketches (dotfile so tools that glob `*.dat` skip it).
- After any DAT change, `scan-library` re-matches by hash:
  - release renamed in DAT → entry alias updated (files *not* auto-renamed in
    merged archives unless `crm relabel` is run — see review doc §7);
  - release dropped from DAT → entry marked `Stale { reason: removed_from_dat }`,
    shown in reports, never auto-quarantined;
  - release added → appears in `missing`.
