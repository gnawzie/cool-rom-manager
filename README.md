# Cool ROM Manager (crm)

A managed library for ROM and disc-image collections: scan messy source
directories, identify what they are against DATs, and build/clean a verified
library from them — without ever risking the originals.

Design and research live in [`docs/`](docs/README.md); the original concept is
[`Description.txt`](Description.txt). **Design is complete; implementation is
in progress** (status table below).

## Repository layout

```
Cargo.toml        cargo workspace
crates/           one crate per layer (docs/02-architecture.md §Crate layout)
docs/             design + research documents (the source of truth)
poc/              throwaway Python PoC that validated the design's assumptions
Description.txt   original concept
```

Test corpora are **not** in git: `test_source/` (4.2 GB of GoodSNES/Good2600
sets), `test_root/` (9.9 GB of built library) and `poc/{dats,out}/` are
gitignored. See `poc/README.md` for where every DAT came from and how the
corpora were produced.

## Build & test

```sh
cargo build --workspace
cargo test --workspace          # unit tests; no external data needed
cargo test -p crm-dat --test real_dats -- --ignored   # optional: real DATs
```

The `real_dats` integration test is `#[ignore]`d because it needs DAT files
that are not distributed with the repo. Point it at a local copy with
`CRM_DAT_DIR=...` (or keep them in `poc/dats/` as the PoC did).

## Status

| Crate | Purpose | State |
|---|---|---|
| `crm-core` | domain model: canonical DAT types, `ParsedName`, verdicts, matching, config | implemented (model + hash index + two-tier matcher + config validation) |
| `crm-dat` | DAT loaders (Logiqx XML, CLRMamePro text) + name-convention parsers | implemented, tested against real DATs |
| `crm-hash` | streaming CRC32/SHA-1/MD5 | implemented |
| `crm-identify` | format sniffing, multi-file set grouping, header-aware hashing | hashing + archive sniffing implemented |
| `crm-archive` | zip/7z read-write, zip-slip-safe | stub |
| `crm-fs` | discovery, journaled executor, quarantine, scratch | policy-free `walk` implemented; executor is the next milestone |
| `crm-store` | library layout, merge groups, export | stub |
| `crm-tools` | `chdman` / `dolphin-tool` / `7z` wrappers | stub |
| `crm-providers` | DAT fetch/update, artwork providers (network) | stub |
| `crm-cli` | `crm` binary, reference frontend | `crm dat info` and `crm scan` work; rest are clean stubs |

Layering rule: `crm-core` depends on nothing; frontends depend on everything
and contain no business logic.

### Verified against real data

`crm dat info` over the PoC's DAT corpus, cross-checked against the Python
PoC's documented counts:

| DAT | Format | Releases | Notes |
|---|---|---|---|
| No-Intro SNES P/C 2024-03-17 | Logiqx XML | 4,110 | 2,151 parent/clone links resolved |
| libretro Atari 2600 | CLRMamePro text | 901 | no parent links (as documented for mirrors) |
| OpenSNES v3.27 | Logiqx XML | 24,486 | matches the PoC exactly |
| Redump "IBM - PC compatible" | Logiqx XML | 62,582 | 51,171 multi-file disc sets, cue+track roles |

Name parsing (`crm dat info --examples N`, `crm_dat::annotate`) covers the
No-Intro, Redump and GoodTools conventions. Over all 92k names in that corpus:
every name yields a title, no region field is left unmapped, and the only
`additional` fields are deliberate records — a losing second devstatus
(`(Aftermarket) (Unl)`), a numbered one (`(Beta 2)`), or prose we refuse to
guess. Near-misses are matched on purpose *not*: `Protonic Energy`, `Demon
Table`, `Unlimited Lives` and `Protoman` stay out of the Proto/Demo buckets.

### Scanning a real collection

`crm scan` (read-only; nothing is written, moved or deleted) over the PoC's
GoodTools leftovers set:

```sh
crm scan test_root/unmanaged/snes \
  --dat poc/dats/nointro-snes-pc.dat --group nointro \
  --legacy-dat poc/dats/OpenSNES.dat --legacy-group goodtools --missing
```

5,105 files, 7.2 GB, hashed in about a second in a release build:

```
  files      5105 hashed, 0 archive(s) deferred, 0 unreadable
    matched     0 primary, 5003 legacy-only
    unmatched   102
    bad dumps   804
  releases   4110 (4110 matchable)
    have        0
    missing     4110
```

Zero primary matches is the *correct* answer here: `test_root/unmanaged/snes`
is exactly the GoodTools leftovers corpus — hacks, translations, overdemps and
demo discs that No-Intro rejects, which is why the legacy tier accounts for
5,003 of them and the 102 unmatched files are all `(PD)` homebrew demos present
in neither DAT. A scan of `test_source/…/2600Merge` reports 606 archives
*deferred* in 23 ms rather than hashing gigabytes that cannot be matched until
archive support lands.

Design bugs found *by* real files, all now fixed with regression tests:

* self-closing `<rom .../>` is an XML *empty* element, not a start element —
  missing it silently produced DATs with zero components;
* filename-based role inference must not apply to single-file releases, or
  cartridge ROMs named "Stellar Track" / "Track and Field" get classified as
  disc tracks and fall out of the hash index entirely;
* `ReleaseId` is an index *into one DAT*, so have/missing fed with legacy-tier
  ids reported 949 "have" releases for a corpus with **zero** primary matches —
  the ids of two unrelated DATs simply collided;
* quick-xml returns attribute values and text **still escaped**, so every `&` in
  a DAT arrived as `&amp;` — release names, parsed titles and export file names
  were all wrong, and nothing matched by name. Fixed in the loader, with tests
  for numeric references and for malformed ones (kept verbatim, never fatal).

## Next steps (docs/02 §Milestones)

1. ~~Naming parsers → `ParsedName`~~ done (TOSEC still uses the lenient parser).
2. ~~Discover/Identify over plain files: `crm scan`~~ done (have/missing report;
   duplicate and misplaced verdicts still need library state).
3. Executor + journal + quarantine: `crm import` for loose files.
4. Archives (zip/7z), nested sets, strict source-DAT assignment.

Open product questions are listed in `docs/06-design-review.md` §15.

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