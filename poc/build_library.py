#!/usr/bin/env python3
"""PoC: assemble the managed library into test_root/ from the GoodSNES corpus.

For every game that has >=1 No-Intron-matched ROM, build one 7z container
at  test_root/library/snes/<Game>.7z  (Game = No-Intro parent name):

    <DAT entry name>.<ext>    canonical DAT-named ROMs at container root
                              (one per regional entry of the game)
    goodtools/<good name>     GoodTools-only variants of the same game,
                              kept under their GoodTools names

Anything belonging to no managed game (good-only/unmatched files whose title
has no No-Intro copy in this corpus) is extracted to test_root/unmanaged/snes/
flat. test_source/ is never modified.

Usage: python3 build_library.py [--limit N] [--jobs 12] [--mx 3]
"""
import argparse
import csv
import os
import re
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "poc"))
from crmpoc.dats import load_dat  # noqa: E402

MERGE = ROOT / ("test_source/Nintendo Super Famicom, SNES, SC, "
                "Satellaview (GoodSNES v2.04)/SNESMerge")
CSV = ROOT / "poc/out/snes-matches.csv"
OUT = ROOT / "test_root"

def sanitize(name):
    return re.sub(r'[\\/:*?"<>|]', "!", name).strip().rstrip(".")

def norm(s):
    return re.sub(r"[^a-z0-9]+", " ", s.lower()).strip()

def good_stem(fname):
    """'2020 Super Baseball (J) [a1][hI].smc' -> '2020 super baseball'"""
    s = re.sub(r"\[.*?\]", "", fname)
    s = re.sub(r"\([^)]*\)", " ", s)          # region/version parens
    s = re.sub(r"\.[a-z0-9]+$", "", s, flags=re.I)
    return norm(s)

def entry_key(e):
    return e.parent or e.name

def strip_leading_article(stem):
    return re.sub(r",?\s*\b(the|a|an)$", "", stem).strip()

class Resolver:
    """good-title stem -> DAT game key: exact, else longest prefix match
    either direction (prefix >= 12 chars, to avoid short-title collisions)."""
    def __init__(self, entries):
        self.stem2key = {}
        for e in entries:
            key = entry_key(e)
            head = strip_leading_article(norm(re.split(r"\s*\(", e.name, maxsplit=1)[0]))
            if head:
                self.stem2key.setdefault(head, key)
        self.stems = sorted(self.stem2key)
        self.by_prefix = {}  # memo

    def resolve(self, g):
        g = strip_leading_article(g)
        k = self.stem2key.get(g)
        if k:
            return k
        best_len, best_key = 0, None
        # DAT stem is a prefix of good stem: check word-prefixes of g
        words = g.split()
        for i in range(len(words) - 1, 1, -1):
            p = " ".join(words[:i])
            k = self.stem2key.get(p)
            if k and len(p) >= 12 and len(p) > best_len:
                best_key, best_len = k, len(p)
                break
        # good stem is a prefix of DAT stem: bisect into sorted DAT stems
        import bisect
        j = bisect.bisect_left(self.stems, g)
        while j < len(self.stems) and self.stems[j].startswith(g):
            if len(g) >= 12 and len(g) > best_len:
                best_key, best_len = self.stem2key[self.stems[j]], len(g)
                break
            j += 1
        return best_key

def build_plan(rows, entries):
    R = Resolver(entries)
    containers, unmanaged = {}, {}
    for r in rows:
        src7z = str(MERGE / r["container"])
        member = r["file"]
        ext = os.path.splitext(member)[1] or ".bin"
        if r["status"] == "nointro":
            key = r["parent"] or r["matched_dat_name"]
            target = sanitize(r["matched_dat_name"]) + ext
            c = containers.setdefault(key, {"root": {}, "good": {}})
            c["root"].setdefault(target, (src7z, member))
        else:
            key = R.resolve(good_stem(member))
            if key in containers:
                tgt = "goodtools/" + member      # GoodTools naming kept
                containers[key]["good"].setdefault(tgt, (src7z, member))
            else:
                unmanaged.setdefault(member, (src7z, member))
    return containers, unmanaged

def extract_to(src7z, member, dest_dir, as_name):
    os.makedirs(dest_dir, exist_ok=True)
    tmp = tempfile.mkdtemp(dir=dest_dir, prefix=".x_")
    subprocess.run(["7z", "e", "-y", "-bb0", f"-o{tmp}", src7z, member],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                   check=True)
    got = os.listdir(tmp)
    if len(got) != 1:
        raise RuntimeError(f"extract failed: {src7z}::{member}")
    shutil.move(os.path.join(tmp, got[0]), os.path.join(dest_dir, as_name))
    shutil.rmtree(tmp)

def build_container(game_key, spec, libdir, mx):
    out = os.path.join(libdir, sanitize(game_key) + ".7z")
    if os.path.exists(out):
        os.remove(out)
    with tempfile.TemporaryDirectory(prefix="crmli_", dir="/tmp/opencode") as st:
        for tgt, (src, mem) in spec["root"].items():
            extract_to(src, mem, st, tgt)
        gdir = os.path.join(st, "goodtools")
        for tgt, (src, mem) in spec["good"].items():
            extract_to(src, mem, gdir, os.path.basename(tgt))
        subprocess.run(["7z", "a", "-t7z", f"-mx={mx}", "-bsp0", out, "."],
                       cwd=st, stdout=subprocess.DEVNULL, check=True)
    return len(spec["root"]), len(spec["good"])

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--jobs", type=int, default=12)
    ap.add_argument("--mx", default="3")
    ap.add_argument("--skip-unmanaged", action="store_true")
    args = ap.parse_args()

    rows = list(csv.DictReader(open(CSV, newline="")))
    dat = load_dat(ROOT / "poc/dats/nointro-snes-pc.dat", key="ni", group="ni")
    containers, unmanaged = build_plan(rows, dat.entries)

    lib = OUT / "library/snes"
    lib.mkdir(parents=True, exist_ok=True)
    keys = sorted(containers)
    if args.limit:
        keys = keys[: args.limit]
    print(f"containers: {len(keys)}  roms(root): "
          f"{sum(len(containers[k]['root']) for k in keys)}  "
          f"goodtools extras: {sum(len(containers[k]['good']) for k in keys)}")

    def work(k):
        try:
            return k, build_container(k, containers[k], str(lib), args.mx), None
        except Exception as ex:
            return k, None, ex

    done = fails = 0
    with ThreadPoolExecutor(args.jobs) as pool:
        for k, res, ex in pool.map(work, keys):
            if ex:
                fails += 1
                print(f"FAIL {k}: {ex}")
            else:
                done += 1
    print(f"built {done} containers, {fails} failures")

    if not args.skip_unmanaged:
        uni = OUT / "unmanaged/snes"
        uni.mkdir(parents=True, exist_ok=True)
        def copy_un(item):
            tgt, (src, mem) = item
            try:
                extract_to(src, mem, str(uni), sanitize(mem))
                return True
            except Exception as ex:
                print(f"FAIL unmanaged {tgt}: {ex}")
                return False
        with ThreadPoolExecutor(args.jobs) as pool:
            ok = sum(pool.map(copy_un, unmanaged.items()))
        print(f"unmanaged copied: {ok}/{len(unmanaged)}")

if __name__ == "__main__":
    main()
