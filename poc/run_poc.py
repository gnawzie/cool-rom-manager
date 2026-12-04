"""Concept-test driver: No-Intro vs GoodTools capture analysis.

Usage:
    python3 run_poc.py --system snes [--jobs 16] [--limit N] [--csv-out ...]
    python3 run_poc.py --system 2600
    python3 run_poc.py --all
"""

from __future__ import annotations

import argparse
import csv
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))

from crmpoc.dats import HashIndex, load_dat            # noqa: E402
from crmpoc.match import MatchResult, classify          # noqa: E402
from crmpoc.source import scan                          # noqa: E402

ROOT = HERE.parent
DATS = HERE / "dats"
OUT = HERE / "out"

PRESETS = {
    "snes": dict(
        sources=[ROOT / "test_source/Nintendo Super Famicom, SNES, SC, Satellaview (GoodSNES v2.04)/SNESMerge"],
        nointro_dats=[DATS / "nointro-snes-pc.dat", DATS / "nointro-snes-libretro.dat"],
        good_dat=DATS / "OpenSNES.dat",
        rom_exts={".smc", ".sfc", ".bin", ".fig"},
    ),
    "2600": dict(
        sources=[ROOT / "test_source/Atari 2600 (Good2600 v3.14)/2600Merge"],
        nointro_dats=[DATS / "nointro-2600-libretro.dat"],
        good_dat=DATS / "Open2600.dat",
        rom_exts={".a26", ".bin", ".rom"},
    ),
}


def merge_nointro_indexes(paths: list[Path]) -> tuple[HashIndex, dict]:
    """Union index over several No-Intro DATs (e.g. official + mirror)."""
    by_sha1: dict[str, list] = {}
    by_md5: dict[str, list] = {}
    by_crc: dict[tuple, list] = {}
    info = {}
    for p in paths:
        dat = load_dat(p, key=p.stem, group="nointro")
        info[dat.key] = f"{dat.name} v{dat.version}: {len(dat.entries)} games"
        for e in dat.entries:
            for r in e.roms:
                if r.sha1:
                    by_sha1.setdefault(r.sha1, []).append(e)
                if r.md5:
                    by_md5.setdefault(r.md5, []).append(e)
                if r.crc32 and r.size is not None:
                    by_crc.setdefault((r.crc32, r.size), []).append(e)
    idx = HashIndex("nointro-merged")
    idx.by_sha1, idx.by_md5, idx.by_crc_size = by_sha1, by_md5, by_crc
    return idx, info


def analyze_dats(ni: HashIndex, good_dat) -> list[str]:
    """DAT-level question: what does GoodTools add over No-Intro?"""
    from crmpoc.goodname import parse_good_filename
    lines = ["", "## DAT-level: what is in the GoodTools DAT that No-Intro lacks?", ""]
    good_only = Counter()
    total = overlap = 0
    for e in good_dat.entries:
        total += 1
        rom = e.roms[0] if e.roms else None
        if rom and rom.sha1 and rom.sha1 in ni.by_sha1:
            overlap += 1
            continue
        g = parse_good_filename(e.name)
        cat = g.kinds[0] if g.kinds else g.quality_class
        good_only[cat] += 1
    lines.append(f"- GoodTools entries: **{total}**, of which already in No-Intro by sha1: "
                 f"**{overlap}** ({overlap / total:.1%})")
    lines.append(f"- GoodTools-**only** entries: **{total - overlap}**. Breakdown "
                 f"(by GoodTools name flags):")
    for cat, n in good_only.most_common():
        lines.append(f"  - {cat}: {n}")
    return lines


def run(system: str, args) -> list[MatchResult]:
    cfg = PRESETS[system]
    print(f"== {system}: loading DATs")
    ni, nointro_info = merge_nointro_indexes(cfg["nointro_dats"])
    for k, v in nointro_info.items():
        print(f"   nointro DAT {k}: {v}")
    good_dat = load_dat(cfg["good_dat"], key=cfg["good_dat"].stem, group="goodtools")
    good = HashIndex.build(good_dat.key, good_dat.entries)
    print(f"   good DAT   : {good_dat.name} v{good_dat.version}: "
          f"{len(good_dat.entries)} games, {len(good.by_sha1)} sha1s")
    print(f"   index sizes: nointro sha1={len(ni.by_sha1)} md5={len(ni.by_md5)} "
          f"crc+size={len(ni.by_crc_size)}")

    print(f"== {system}: scanning {', '.join(str(s) for s in cfg['sources'])}")
    files = scan([str(s) for s in cfg["sources"]], cfg["rom_exts"],
                 jobs=args.jobs, limit=args.limit, verbose=True)
    print(f"   payloads: {len(files)}")

    print(f"== {system}: matching")
    results = [classify(f, ni, good) for f in files]
    report(system, cfg, results, good_dat, ni, args)
    return results


def report(system: str, cfg, results: list[MatchResult], good_dat, ni: HashIndex, args) -> None:
    OUT.mkdir(exist_ok=True)
    status = Counter(r.status for r in results)
    total = len(results)

    print(f"\n===== {system.upper()} RESULTS ({total} ROM files) =====")
    for k in ("nointro", "good-only", "unmatched", "error"):
        if status.get(k):
            print(f"  {k:10s}: {status[k]:5d}  ({status[k] / total:.1%})")

    via = Counter((r.via_variant, r.via_algo) for r in results if r.status == "nointro")
    print("\n  how No-Intro matches happened (variant, algo):")
    for (variant, algo), n in via.most_common():
        print(f"    {variant:15s} {algo:8s}: {n}")

    reasons = Counter()
    for r in results:
        if r.status == "good-only":
            for reason in r.reasons or ["(no flags)"]:
                reasons[reason] += 1
    print("\n  why GoodTools-only files are not in No-Intro (name-flag reasons):")
    for reason, n in reasons.most_common(15):
        print(f"    {reason:22s}: {n}")

    un = [r for r in results if r.status == "unmatched"]
    print(f"\n  unmatched sample (of {len(un)}):")
    for r in un[:10]:
        print(f"    {r.file.inner}")

    # suspicious: good DAT flags them as clean but No-Intro has no hash
    sus = [r for r in results if r.status == "good-only"
           and r.good and "known-bad" not in r.good.quality
           and "overdump" not in r.good.quality
           and "hack/cheat" not in r.good.quality
           and "trained" not in r.good.quality
           and not r.good.kinds]
    print(f"\n  clean-looking GoodTools-only (worth eyeballing): {len(sus)}")
    for r in sus[:10]:
        print(f"    {r.entry.name}")

    # CSV dump
    csv_path = OUT / f"{system}-matches.csv"
    with csv_path.open("w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["container", "file", "status", "variant", "algo",
                    "matched_dat_name", "parent", "reasons"])
        for r in results:
            w.writerow([Path(r.file.container).name, r.file.inner, r.status,
                        r.via_variant, r.via_algo,
                        r.entry.name if r.entry else "", r.parent or "",
                        ";".join(r.reasons)])
    print(f"\n  CSV: {csv_path}")

    if args.report:
        lines = [f"# PoC report: {system}", "",
                 f"- ROM payloads scanned: {total}",
                 *[f"- {k}: {status.get(k, 0)}" for k in ('nointro', 'good-only', 'unmatched', 'error')]]
        lines += analyze_dats(ni, good_dat)
        md = OUT / f"{system}-report.md"
        md.write_text("\n".join(lines) + "\n")
        print(f"  MD : {md}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--system", choices=list(PRESETS))
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--limit", type=int, help="only first N containers (smoke test)")
    ap.add_argument("--report", action="store_true", help="write markdown report")
    args = ap.parse_args()

    systems = list(PRESETS) if args.all or not args.system else [args.system]
    for s in systems:
        run(s, args)


if __name__ == "__main__":
    main()
