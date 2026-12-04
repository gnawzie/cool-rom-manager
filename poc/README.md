# crm concept PoC (Python, throwaway)

Purpose: validate the core matching pipeline from `docs/` before writing
Rust — specifically the two-tier **No-Intro first, GoodTools fallback**
model against the real-world sets in `../test_source/`.

Questions it answers:

1. Can one flat hash index model (sha1 / md5 / crc32+size) match messy
   real-world ROMs against DATs? (Yes/no + how matches happened.)
2. How much does each tier capture? Does GoodTools-only content really
   consist of bad dumps, hacks, protos, overdumps, etc.?
3. What do the two DAT formats (logiqx XML, clrmamepro text) actually
   look like in the wild, and how painful is a lenient GoodTools name
   parser?

## Layout

```
run_poc.py            driver/CLI
crmpoc/dats.py        DAT model + logiqx-XML and clrmamepro-text parsers
crmpoc/goodname.py    GoodTools filename parser (flags/regions/kinds)
crmpoc/source.py      scanner: loose files + archives via `7z`/`unrar`, hashes + header-strip variants
crmpoc/match.py       classifier: nointro -> good-only(reasons) -> unmatched
dats/                 DAT inputs (see provenance below)
out/                  per-system CSV + markdown reports
tools/iso2352.c       .iso -> MODE1/2352 reconstructor (EDC/ECC per unecm; PC DAT tier)
```

## DAT provenance

| File | Source | Notes |
|---|---|---|
| `nointro-snes.dat`, `nointro-snes-pc.dat` | official No-Intro P/C XML 2024-03-17, via igir test fixtures | canonical format sample incl. `cloneof` |
| `nointro-snes-libretro.dat`, `nointro-2600-libretro.dat` | `libretro-database metadat/no-intro/*.dat` (2026.11.14) | clrmamepro text, hash-complete No-Intro mirror |
| `OpenSNES.dat` v3.27, `Open2600.dat` v3.14 | `SnowflakePowered/opengood/dats` | GoodTools DATs (logiqx XML), freely hosted |
| `redump-pc.dat` | `https://redump.info/datfile/PC` (2026-12-03) | "IBM - PC compatible", 62,582 games; logiqx XML in a zip, no login needed |

Dat-o-Matic itself is deliberately **not** fetched from: its downloads are
login-gated and anti-scraped (verified: probing triggers a multi-day ban).

## Run

```
python3 run_poc.py --system 2600 --jobs 16 [--limit N] [--report]
python3 run_poc.py --system snes --jobs 16 --report
```

Stdlib only; needs `7z` (p7zip/7zip full) on PATH for `.7z` sets.

## Known simplifications vs. the Rust design

* Header stripping is a size heuristic (first/last 512 B variants), not
  No-Intro header-XML signatures — production must use signatures.
* Overdumps `[o]` are expected to match only via the GoodTools DAT (the
  file is longer than any DAT'd size; prefix-hashing is out of scope).
* One DAT per group; no cross-DAT *set* management, storage, or merging —
  that's the library layer, not the matcher.
* `sha1` is a DAT *identifier*, not a security boundary (unchanged from
  the design docs).

## Results (full runs, 2026-12-02)

| | ROM files | No-Intro | GoodTools-only | unmatched |
|---|---|---|---|---|
| SNES (GoodSNES v2.04 set) | 11,337 | 3,184 (28.1%) | 8,035 (70.9%) | 118 (1.0%) |
| 2600 (Good2600 v3.14 set) | 7,202 | 776 (10.8%) | 6,426 (89.2%) | 0 |

Key observations:

1. **Flat hash lookup (sha1 > md5 > crc+size) matched everything** that
   should match — one index per DAT, no name fuzzy logic in the hot path.
2. **The GoodTools-only long tail is exactly the predicted content**:
   SNES good-only DAT entries break down as hack/cheat 11,675 +
   known-bad 1,321 + fixed 1,224 + trained 971 + beta 854 + overdump 404
   + demo 373 + proto 28 … — the user hypothesis ("GoodTools records bad
   dumps, prototypes, hacks") validated against a 24,486-entry DAT.
3. **67% of good-only files are extra *versions* of games whose No-Intro
   copy is also present** (5,385/8,035 SNES) — the merge/1G1R layer earns
   its keep.
4. **All 3,184+776 No-Intro matches were raw-byte hits**; the header-strip
   variants never fired — for this corpus, GoodSNES `.smc`s and the
   No-Intro DAT hash identical (headerless) bytes. FR-DAT-7 stays for
   N64/NES/GBA, but SNES is a non-issue.
5. 47% of SNES No-Intro matches are **clones** (1,503) → parent/clone
   links from the P/C DAT are essential.
6. The 118 SNES unmatched are `t#S`/`a#`/`h#C` oddballs present in
   GoodSNES 2004 but dropped from OpenGood 3.27 — legacy residue; correct
   behavior is report-only, never error.
7. Parser gotchas found by real data: parentheses inside quoted names in
   clrmamepro DATs; `[!]`, `[t1S]`, `[h1C]` flag shapes; `(PAL)`/`(HES)`
   pseudo-fields.

## Disc-image test vs Redump PC DAT (2026-12-03)

Hashed the user's `Games/PC/` disc images (12 `.iso` + 1 ISO inside a `.7z`)
against `redump-pc.dat`. **2 verified, 11 identified-only**, every non-match
explained (full analysis in `docs/04-file-formats.md` §3 case study):

* ✅ `Grezzo2FINAL.iso` and `Myst III … (DVD-ROM).iso` (streamed out of a
  `.7z`) sha1-match DAT `iso` entries directly — DVD-era discs hash as `.iso`.
* The 11 CD-era misses are all cue/bin DAT releases: the ISOs are data-only
  (2048 B/sector), patched repacks (RCT2), Mac/PC hybrids (Math Blaster), or
  multi-session track sets (Half-Life GOTY, 28 bins). None *can* hash-match.

`tools/iso2352.c` is the reusable artifact: it rebuilds MODE1/2352 (and
MODE2/FORM1) sectors with EDC/ECC generated from a 2048 B/sector ISO using
Neill Corlett's proven core (verbatim from `unecm`, GPLv2). It's the seed of
crm's `.iso`→raw *reconstruction* tier — deterministic, so a clean
single-MODE1-track backup reproduces the Redump `.bin` byte-for-byte. Build:
`gcc -O2 -o iso2352 tools/iso2352.c`; run `./iso2352 in.iso [m1|z0|m2f1] |
sha1sum` and compare to the DAT rom hash.

## Managed-library assembly test (2026-12-03)

`build_library.py` turns the SNES match results into the library layout the
docs propose — run from `poc/`:

```
python3 build_library.py [--limit N] [--jobs 14] [--mx 3] [--skip-unmanaged]
```

Result on the full corpus (0 failures, sources untouched):

* `test_root/library/snes/<Game>.7z` — **1,796 containers**, named by the
  No-Intro parent. Root holds the canonical DAT-named ROMs (3,184 files;
  737 containers merge parent+clone regional entries via the P/C XML links);
  `goodtools/` subdir inside the 7z holds same-game GoodTools-only variants
  under their GoodTools names (3,048 files, in 645 containers). Total 2.1 GB
  at `-mx3`.
* `test_root/unmanaged/snes/` — 5,105 files whose game has no DAT-verified
  ROM in this corpus (1,923 hacks/cheats, 389 trains, 684 bad dumps, 1,993
  translations/misc, 19 verified-good-but-uncataloged). Copied, never dropped.
* Round-trip check: random root files re-extracted from containers and
  re-hashed — **8/8 sha1-exact vs the No-Intro DAT**.

GoodTools-name → game attachment: exact normalized stem match against DAT
entry heads (leading-article stripping), plus longest-prefix fallback in
either direction (≥ 12 chars) — attaches 3,048/8,035 good-only files; the
rest are variants of games with no clean copy present, which belong in
`unmanaged/` by design.

Sample container (`Super Baseball 2020 (USA).7z`):

```
2020 Super Baseball (Japan).smc              <- clone, DAT-named
Super Baseball 2020 (USA).smc                <- parent, DAT-named
goodtools/2020 Super Baseball (U) [b1].smc   <- GoodTools-named extra
```

## Metadata scraper test (2026-12-03)

`scrape_meta.py` + `crmpoc/providers.py` model docs/05 §4–5: sidecar TOML
beside containers, never inside; one `[[release]]` per DAT rom hash;
per-field-set provenance. Reuses the exact container plan from
`build_library.py`, so sidecar keys can never drift from container content.

```
python3 scrape_meta.py --provider mock --refresh --jobs 8
python3 scrape_meta.py --provider screenscraper --limit 10   # needs creds
```

Mock run over the built library: **1,796 sidecars / 3,184 releases**
(737 multi-release = parent+clone), 7.1 MB, 0 TOML-validation failures,
`key_sha1` = sha1 of primary (parent) rom in every file. GoodTools-layer
files correctly receive no metadata.

ScreenScraper `api2/jeuInfos.php` provider implemented (hash-exact queries
only — `romsha1`/`rommd5`/`romcrc` + `romnom`/`romtaille`/`regiontest`,
region-aware picking of dev/publisher/date, response cache, 1 req/s).
Tested live: transport + error paths work; `test/test` dev credentials are
**rejected** ("Erreur de login"), so real hits need a registered devid/
devpassword (free on screenscraper.fr). Credentials via `CRM_CREDS=path.toml`
or `credentials.toml [screenscraper] devid/devpassword`.

Model lessons baked into the code:

* api2 answers **plain text** (`Erreur de login …`), not JSON, on auth
  failure → non-JSON containing login-error text is raised as a *fatal*
  `AuthError` (repeat can't help), not silently counted as a miss.
* Every provider answer records `query = rom<algo>` + provider ids +
  `scraped_at`; fuzzy-name hits never auto-apply (not even implemented in
  the model), per docs/05 §1.

Full-library ScreenScraper pass ≈ 3,184 hash queries ≈ ~1 h at 1 req/s —
that run should be made with resumable `--missing` semantics once real
credentials exist (already: existing sidecars are skipped unless
`--refresh`).

## Artwork fetch test — libretro-thumbnails (2026-12-04)

`fetch_art.py` models docs/05 §2 Tier-A: art as **sidecars**,
`test_root/library/snes/artwork/<box|screenshot|title|logo>/<Game Key>.png`,
plus a provenance manifest (`out/art-manifest.csv`: game, type, source path,
final URL, sha1, bytes, timestamp).

Provider facts validated live (repo
`github.com/libretro-thumbnails/Nintendo_-_Super_Nintendo_Entertainment_System`,
~3.1 GiB):

* Categories on disk: `Named_Boxarts`, `Named_Logos`, `Named_Snaps`,
  `Named_Titles` — PNG, boxart ≤512 px, snaps/titles native res (256×224).
* Filenames = No-Intro names with ``&/:`<>?\|`` replaced by `_` — that
  single sanitization is the whole "Name Map" for DAT-keyed systems.
* **No bulk download needed**: one GitHub git-tree API call (~15k entries)
  gives the full filename index; images are then fetched one-by-one from
  `raw.githubusercontent.com`, only the ones that match.
* Duplicate images (e.g. `(Rev 1)` copies) are **git symlink blobs**: raw
  serves them as 200 `text/plain` containing the target filename — must
  follow the hop and record the final URL in provenance.

Matching (deterministic, no fuzzy): container key name → else any DAT
release name in the container (region fallback). Result over the 1,796-game
library: **box 1,755 (97%), screenshot 1,778 (98%), title 1,778 (98%),
logo 1,694 (94%) — 7,005 images, 642 MB, 0 failures** after symlink
handling; every file sha1-checked against the manifest. All 41 box misses
are protos/unlicensed/pirate carts that libretro-thumbnails by policy does
not carry — exactly the long tail reserved for ScreenScraper/manual import.

```
python3 fetch_art.py --dry-run          # match-rate report, no download
python3 fetch_art.py --jobs 12          # resumable; skips existing
```

