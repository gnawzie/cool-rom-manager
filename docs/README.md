# Cool ROM Manager — Design Documents

Design and research documents derived from `Description.txt`. Written before
implementation so the design can be reviewed and corrected early.

## Document map

| Doc | Contents |
|-----|----------|
| [01-requirements.md](01-requirements.md) | Functional & non-functional requirements, safety requirements, non-goals |
| [02-architecture.md](02-architecture.md) | System architecture, domain model, state store, transactional file operations, crate layout, testing strategy |
| [03-dat-ecosystem.md](03-dat-ecosystem.md) | Research: No-Intro, Redump, TOSEC, GoodTools, Libretro DB — DAT formats, naming conventions, how to fetch/update, matching strategy |
| [04-file-formats.md](04-file-formats.md) | ROM & disk image formats, multi-file sets, archive handling, conversion policy (CHD/RVZ/etc.) |
| [05-art-metadata.md](05-art-metadata.md) | Cover art / boxart providers, matching strategy, storage layout, metadata model |
| [06-design-review.md](06-design-review.md) | Critical review of the original description: issues, resolutions, risks, open questions |

## Guiding principles (from Description.txt)

1. **Clean and concise code.** A small, well-layered core; thin frontends.
2. **Tested.** Rust tests at every level; the program's own test suite is the
   proof it works as intended.
3. **Incapable of catastrophic effects.** The user's ROM library can be
   inspected, planned against, and operated on without ever being silently
   damaged: dry-run plans, journaling, quarantine instead of delete,
   verification before removing originals.

## Primary research sources

- No-Intro wiki — Naming Convention: <https://wiki.no-intro.org/index.php?title=Naming_Convention>
- No-Intro DAT-o-MATIC daily downloads: <https://datomatic.no-intro.org/index.php?page=download&op=daily>
- Redump downloads (cuesheets/datfiles per system): <https://redump.org/downloads/>
- TOSEC naming convention & DAT packs: <https://www.tosecdev.org/tosec-naming-convention>, <https://www.tosecdev.org/downloads/category/22-datfiles>
- GoodTools background & codes: <https://emulation.gametechwiki.com/index.php/GoodTools>; OpenGood DATs: <https://github.com/SnowflakePowered/opengood>
- Libretro database: <https://github.com/libretro/libretro-database>, <https://docs.libretro.com/guides/databases/>
- igir DAT overview (practical DAT-group comparison): <https://github.com/emmercm/igir/blob/main/docs/dats/introduction.md>
- Libretro disc image guide: <https://docs.libretro.com/guides/disc-images/>
- Dolphin RVZ announcement: <https://dolphin-emu.org/blog/2020/07/05/dolphin-progress-report-may-and-june-2020/>
- Libretro thumbnails (art keyed to No-Intro/Redump names): <https://github.com/libretro-thumbnails>
