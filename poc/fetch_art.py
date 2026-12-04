#!/usr/bin/env python3
"""PoC: artwork fetch from libretro-thumbnails (docs/05-art-metadata.md §2).

Images are sidecars beside containers, never inside:
    test_root/library/snes/artwork/<type>/<Game Key>.png

Keying: libretro names == No-Intro names with ``&/:`<>?\\|`` -> ``_`` (their
documented convention), exactly the corpus our library is named from, so
matching is deterministic — no fuzzy guessing:
    1. container key (parent) name, libretro-sanitized
    2. any DAT release name inside the container (region fallback:
       art may exist only under the clone's name)
Which name hit is recorded in the manifest + a sidecar .prov.toml.

Downloads raw from GitHub, parallel, resumable (existing files skipped),
PNG magic verified, written atomically.

Usage:
    python3 fetch_art.py --dry-run
    python3 fetch_art.py [--jobs 12] [--types box,screenshot,title,logo]
"""
import argparse
import concurrent.futures as cf
import csv
import hashlib
import importlib.util
import json
import os
import re
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))

spec = importlib.util.spec_from_file_location("bl", HERE / "build_library.py")
bl = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bl)

import scrape_meta  # reuse plan_releases / DAT loading  # noqa: E402

TREE = HERE / "out" / "libretro-snes-tree.json"
LIB = bl.OUT / "library/snes"
ART = LIB / "artwork"
MANIFEST = HERE / "out" / "art-manifest.csv"
REPO = ("https://raw.githubusercontent.com/libretro-thumbnails/"
        "Nintendo_-_Super_Nintendo_Entertainment_System/master/")

CATEGORIES = {                      # docs/05 type  -> libretro folder
    "box": "Named_Boxarts",
    "screenshot": "Named_Snaps",
    "title": "Named_Titles",
    "logo": "Named_Logos",
}

SS_CHARS = re.compile(r"[&/:`<>?\\|]")


def libretro_name(dat_name):
    return SS_CHARS.sub("_", dat_name)


def build_image_index():
    """category -> {lowercase filename-without-ext: repo path}."""
    tree = json.load(open(TREE))
    idx = {}
    for e in tree["tree"]:
        if e["type"] != "blob" or not e["path"].endswith(".png"):
            continue
        cat = e["path"].split("/")[0]
        idx.setdefault(cat, {})[os.path.basename(e["path"])[:-4].lower()] = e["path"]
    return idx


def resolve(game_key, release_names, idx, cat_folder):
    """-> repo path for this game/category, trying parent then clone names."""
    cat_idx = idx.get(cat_folder, {})
    for name in [game_key] + list(release_names):
        p = cat_idx.get(libretro_name(name).lower())
        if p:
            return p
    return None


# ---------------------------------------------------------------- download

lock = threading.Lock()
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def fetch(url, dest):
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(dest), suffix=".part")
    os.close(fd)
    try:
        for hop in range(5):          # git symlink blobs -> follow target
            req = urllib.request.Request(url, headers={
                "User-Agent": "crm-poc/0.1 (libretro-thumbnails art fetch)"})
            for attempt in (1, 2, 3):
                try:
                    with urllib.request.urlopen(req, timeout=60) as r:
                        body = r.read()
                    break
                except (urllib.error.HTTPError, urllib.error.URLError, OSError):
                    if attempt == 3:
                        raise
                    time.sleep(2 * attempt)
            if body[:8] == PNG_MAGIC:
                break
            # raw returns 200 text/plain with the target filename for
            # symlink blobs ("Zero X (Rev 1).png" -> "Zero X.png")
            target = body.decode("utf-8", "replace").strip()
            if "\n" in target or not target.endswith(".png") or len(target) > 300:
                raise RuntimeError(f"not a PNG, not a symlink: {target[:60]!r}")
            url = url.rsplit("/", 1)[0] + "/" + urllib.parse.quote(target)
        else:
            raise RuntimeError("symlink chain too deep")
        with open(tmp, "wb") as f:
            f.write(body)
        os.replace(tmp, dest)
        return url                      # final URL after symlink hops
    finally:
        if os.path.exists(tmp):
            os.unlink(tmp)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--jobs", type=int, default=12)
    ap.add_argument("--types", default="box,screenshot,title,logo")
    ap.add_argument("--refresh", action="store_true")
    args = ap.parse_args()
    types = [t for t in args.types.split(",") if t in CATEGORIES]

    dat = scrape_meta.load_dat(HERE / "dats/nointro-snes-pc.dat",
                               key="ni", group="ni")
    games = scrape_meta.plan_releases(dat.entries)
    idx = build_image_index()

    # resolve all (game, type) targets first: gives match-rate stats even
    # in --dry-run, and the download list otherwise
    jobs, misses = [], []
    for key in sorted(games):
        rel_names = [e.name for e in games[key][1:]]     # clones, for fallback
        for t in types:
            p = resolve(key, rel_names, idx, CATEGORIES[t])
            dest = ART / t / (bl.sanitize(key) + ".png")
            if p is None:
                misses.append((key, t))
            elif dest.exists() and not args.refresh:
                continue
            else:
                jobs.append((key, t, p, dest))
    n_games = len(games)
    print(f"games: {n_games}  types: {types}")
    for t in types:
        hit = sum(1 for k in games
                  if resolve(k, [e.name for e in games[k][1:]],
                             idx, CATEGORIES[t]))
        print(f"  match {t:10s}: {hit}/{n_games} "
              f"({100*hit//max(n_games,1)}%)")
    if args.dry_run:
        ex = [j for j in jobs if j[1] == "box"][:3]
        for k, t, p, d in ex:
            print(f"  e.g. {k} -> {p}")
        return

    print(f"downloading {len(jobs)} images -> {ART}")
    manifest_new = not MANIFEST.exists()
    mlock = threading.Lock()
    stats = {"ok": 0, "fail": 0}

    def do(job):
        key, t, p, dest = job
        url = REPO + urllib.parse.quote(p)
        try:
            final_url = fetch(url, str(dest))
            sha = hashlib.sha1(open(dest, "rb").read()).hexdigest()
            size = os.path.getsize(dest)
            with mlock:
                stats["ok"] += 1
                with open(MANIFEST, "a", newline="") as f:
                    csv.writer(f).writerows([[key, t, p, final_url, sha, size,
                                              time.strftime("%Y-%m-%dT%H:%M:%SZ",
                                                            time.gmtime())]])
        except Exception as ex:
            with mlock:
                stats["fail"] += 1
            print(f"FAIL {key} [{t}]: {ex}")

    if manifest_new:
        with open(MANIFEST, "w", newline="") as f:
            csv.writer(f).writerows([["game_key", "type", "libretro_path",
                                      "url", "sha1", "bytes", "fetched_at"]])
    with cf.ThreadPoolExecutor(args.jobs) as pool:
        list(pool.map(do, jobs))
    print(f"done: {stats['ok']} ok, {stats['fail']} failed")


if __name__ == "__main__":
    main()
