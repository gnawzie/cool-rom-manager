# Artwork & Metadata

FR-ART-* in `01-requirements.md`. Design goal: artwork is a **cache, not a
commitment** — never required for library integrity, always rebuildable from
providers, stored so frontends (RetroArch/ES-DE/…) can find it too.

## 1. Why DAT-keyed artwork works for us

Because the library names entries with canonical No-Intro/Redump names
(FR-DAT-4, `03-dat-ecosystem.md` §7), we can use the artwork databases that
are themselves keyed by those names — exact matching by hash/identity, no
fuzzy scraping guesswork for the vast majority of items. Fuzzy providers are
the fallback for items outside the DATs (prototypes in the goodtools layer,
home-computer stuff).

## 2. Provider survey

### Tier A — DAT-name-keyed (best fit)

| Provider | What | How | Cost/terms notes |
|---|---|---|---|
| **Libretro Thumbnails** (`github.com/libretro-thumbnails`, formerly thumbnails under libretro/) | Per-system repo, per-type folders (`Named_Boxarts/Logos/Snaps/Titles`); boxart ≤512 px PNG. Named by **No-Intro / Redump / TOSEC** names with ``&/:`<>?\|`` → `_` (that replacement *is* the Name Map for DAT-keyed systems) | Index with one git-tree API call; fetch only matching images from `raw.githubusercontent.com` (duplicates are git symlink blobs — follow them). No bulk clone needed | Free, git hosting; PoC measured 94–98% coverage on a No-Intro-named SNES library |
| **GDRM / GameDB (RetroMaster)** ("GameDB" successors — curated cover/cart/disc packs) | High-quality curated scans, folders named per **No-Intro/Redump/TOSEC** conventions | Distributed as large torrents (many GB/TB) — user downloads manually, imports dir; tool matches names to entries | Community pack; manual import only (we never automate torrenting) |
| **No-Intro / Redump themselves** | Some systems have official scans hosted/linked from DAT pages | manual import mostly | respect site terms |

### Tier B — API metadata+art (fallback, fuzzy)

| Provider | Coverage | API | Auth | Notes |
|---|---|---|---|---|
| **ScreenScraper** (screenscraper.fr) | Very broad retro incl. prototypes/regional oddities; box front/back/3D, screenshots, logos | REST `api2` endpoints (game & media by ID, search by name/ISO/serial) | registered user + app credentials, per-user rate limits | Best retro-specific API; be polite, cache aggressively |
| **TheGamesDB** (thegamesdb.net) | Broad retro; box art, screenshots | REST API v3 (api.thegamesdb.net) | API key | Name-based matching, no hashes |
| **MobyGames** | Deep PC + classic consoles, metadata (developer, release info) | API v2 | API key (free tier) | Great metadata, hit-or-miss boxart for exact regional scans |
| **IGDB** (igdb.com) | Everything modern; retro patchy | OAuth2 (Twitch) | API key | Low priority for our niche |
| **LaunchBox CDN** (images.launchbox.gg style) | Broad; curated PNGs | plain CDN paths by game/platform | none public/official | usable for manual imports; not a formal API |
| **RetroAchievements / libretro metadats** | Hash-keyed game identification + developer/publisher metadata | dumps of `libretro-database` | none | Great for *metadata* joins by hash; art only via libretro thumbnails |

### Recommendation

v1 ships **Libretro Thumbnails** (automated, offline-friendly after a per-system
bulk download) + **manual art import** (drop files named `<Entry name>.png` or
configured suffixes into `library/<system>/artwork/...`, or point at a GDRM
dir). v2 adds ScreenScraper (best coverage for the long tail, where DAT
names don't exist — goodtools layer) and TheGamesDB. IGDB/MobyGames only if
metadata enrichment is wanted.

## 3. Matching strategy

1. **Exact by entry**: canonical DAT name of the LibraryEntry (+ aliases)
   → name-match against Libretro thumbnails (after Name Map normalization)
   or GDRM folder names. This is deterministic and testable.
2. **Alias sweep**: try each stored alias (goodtools name, TOSEC name,
   alt_title, name without `(Rev)`/`(Beta)` suffixes).
3. **Provider search** (optional, off by default): fuzzy search on
   ScreenScraper/TheGamesDB by cleaned title + system + region; **never**
   auto-apply results below a similarity threshold — queue for confirmation
   (`crm art review`).
4. **Manual override**: per-entry `<entry>.art.json` sidecar mapping types →
   files; always wins.

## 4. Storage layout

**Rule: scraped data never lives inside LibraryEntry containers.** A
container (`.7z`/CHD/WBFS…) stores immutable DAT-identity bytes only;
artwork and metadata are sidecars beside it. Reasons:

- *Mutable vs immutable.* ScreenScraper entries improve, users edit fields;
  mutating data inside a container means rewriting it — up to 4.7 GB for a
  Wii entry — for a text-field change, adding journaled-write risk against
  the "never destroy the library" guarantee for zero benefit.
- *Container identity stays content-determined.* Two libraries holding the
  same games should be comparable/dedupable by container hash; metadata
  inside would make identical libraries hash-differently.
- *Read/write locality.* A TUI browsing art across thousands of entries
  wants instant random access to one PNG, not an archive extract per image;
  scrapers want resumable partial writes.
- *Frontend compatibility.* Plain sidecar trees are consumable by
  RetroArch/ES-DE directly; nothing but crm can read inside our containers.
- *Release-level keying.* A container holds multiple releases (parent +
  clones + goodtools layer); ScreenScraper answers per ROM hash
  (`api2` accepts `romsha1`/`rommd5`/`romcrc`), so metadata is keyed per
  release hash — which lives in the DB/sidecar, not in the container layout.

```
library/<system>/artwork/
    box/            <Entry Name>.png        (front)
    box-back/       …
    cart/           …
    disc/           …
    screenshot/     …
    title/          …
    logo/           …
    marquee/        …

library/<system>/meta/
    <Entry Name>.toml        structured metadata + provenance (below)
```

- Directory names follow the common frontend convention (ES-DE / RetroArch
  "Named thumbnails" compatible), so a populated `artwork/` tree is directly
  consumable by other tools.
- Format: keep provider PNG; optionally generate WebP/JPEG derivatives later.
- The DB stores `(lib_entry, type, path, provider, fetched_at, sha256)`;
  artwork files are cache → prunable/GC-able (`crm art gc`) without touching
  ROMs.
- Export can optionally mirror selected artwork next to exported ROMs
  (per-frontends' directory expectations).

## 5. Metadata model (beyond the DAT)

The DAT gives us: name, region, language, version/devstatus, merge
relationships. Useful additions, all cached from Tier B providers *per
Release* (hash/name keyed), all optional:

- developer, publisher, release date(s), genre(s), players, ratings,
  overview/summary, franchise.
- Use cases: export filtering by genre/publisher ("all Capcom GBA games"),
  human-friendly reports, TUI browsing.

Sidecar file `library/<system>/meta/<Entry Name>.toml` (canonical copy —
the SQLite rows are its rebuildable index):

```toml
[entry]
name = "Super Baseball 2020 (USA)"          # mirrored by `crm relabel`
key_sha1 = "…"                              # sha1 of primary rom: relabel-safe id

[[release]]                                  # one per DAT rom hash in container
rom_sha1 = "…"
synopsis = "…"
genre = ["Sports"]
publisher = "Acclaim"                        # …players, rating, dates, …
[release.prov]
provider = "screenscraper"
ss_game_id = 123456
ss_region_id = 1
query = "romsha1"                            # exact-hash hit, not fuzzy
scraped_at = 2026-12-03T00:00:00Z
tool = "crm-providers 0.1"
```

`crm meta scrape --missing` re-fetches per provider query policy; provenance
makes every field's origin and staleness auditable, and a later ScreenScraper
schema or content change never invalidates the files we already have.
`crm relabel` renames `artwork/` + `meta/` files in the same journal
transaction as the container rename, so sidecars never orphan.

Design rule: metadata never affects file identity or verdicts — pure
annotation, re-fetchable, per-provider provenance recorded.

## 6. Legal & etiquette notes

- Box scans are community-scan databases with murky-but-tolerated provenance;
  the tool downloads from public APIs/repos, caches locally, and does not
  redistribute. No-Intro/Redump sites ask for polite rates — implement
  token-bucket limiter + honest User-Agent in `crm-providers`.
- ScreenScraper requires registered credentials in config; store the token
  in a separate `credentials.toml` (mode 0600), never in `config.toml`.
- Respect per-provider ToS for redistribution/attribution; document each
  provider's terms link in the code.
