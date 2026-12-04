#!/usr/bin/env python3
"""PoC: metadata scraper writing sidecar TOML beside library containers
(docs/05-art-metadata.md §4-5).

Walks test_root/library/snes/*.7z, resolves each container's DAT releases
(parent + clones) via the match CSV, asks a provider per release, and writes
    test_root/library/snes/meta/<Game>.toml
with per-release fields + [release.prov] provenance. Containers are never
touched; sidecars are plain files, rewritten atomically.

Usage:
    python3 scrape_meta.py --provider mock [--limit N] [--jobs 8] [--refresh]
    python3 scrape_meta.py --provider screenscraper --limit 10
"""
import argparse
import csv
import importlib.util
import os
import sys
import tempfile
import threading
import tomllib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
from crmpoc.dats import load_dat            # noqa: E402
from crmpoc.providers import (MockProvider, ScreenScraperProvider,  # noqa: E402
                              AuthError)

# reuse the exact container -> DAT-release plan the library was built with
spec = importlib.util.spec_from_file_location("bl", HERE / "build_library.py")
bl = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bl)

LIB = bl.OUT / "library/snes"
META = LIB / "meta"

REGION_RANK = ["usa", "u", "europe", "e", "japan", "j"]


def rel_obj(entry, rom):
    """Provider-facing view of one DAT release (one rom hash)."""
    algo, h = "sha1", rom.sha1
    if not h:
        algo, h = ("md5", rom.md5) if rom.md5 else ("crc", rom.crc32)
    return SimpleNamespace(entry=entry.name, parent=entry.parent,
                           file=rom.name, size=rom.size or 0,
                           algo=algo, hash=h,
                           sha1=rom.sha1, md5=rom.md5, crc32=rom.crc32)


def rank(entry, parent):
    """Order releases inside a container: parent first, then by region."""
    r = 0 if (entry.parent is None or entry.name == parent) else 1
    low = entry.name.lower()
    for i, tag in enumerate(REGION_RANK):
        if f"({tag})" in low:
            return (r, i, low)
    return (r, len(REGION_RANK), low)


def plan_releases(dat_entries):
    """container game-key -> ordered list of DatEntry (DAT releases only;
    the goodtools layer gets no metadata, per docs/05 §4)."""
    by_name = {e.name: e for e in dat_entries}
    rows = list(csv.DictReader(open(bl.CSV, newline="")))
    games = {}
    for r in rows:
        if r["status"] != "nointro":
            continue
        name = r["matched_dat_name"]
        e = by_name.get(name)
        if e is None:
            continue
        key = r["parent"] or name
        games.setdefault(key, set()).add(name)
    out = {}
    for key, names in games.items():
        ents = [by_name[n] for n in names]
        out[key] = sorted(ents, key=lambda e: rank(e, key))
    return out


# ---- TOML sidecar writer (no external deps; validated by tomllib) -------

def to_val(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, int):
        return str(v)
    if isinstance(v, list):
        return "[" + ", ".join(to_val(x) for x in v) + "]"
    s = str(v)
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') \
                  .replace("\n", "\\n") + '"'


def dump_toml(entry_tbl, releases):
    L = ["# crm metadata sidecar — rebuildable cache, safe to delete.\n"]
    L.append("[entry]")
    for k, v in entry_tbl.items():
        L.append(f"{k} = {to_val(v)}")
    for rel in releases:
        L.append("\n[[release]]")
        for k, v in rel["fields"].items():
            if v not in (None, [], ""):
                L.append(f"{k} = {to_val(v)}")
        L.append("[release.prov]")
        for k, v in rel["prov"].items():
            L.append(f"{k} = {to_val(v)}")
    return "\n".join(L) + "\n"


def write_atomic(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), suffix=".tmp")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(text)
        tomllib.loads(text)                      # must be valid TOML
        os.replace(tmp, path)
    except Exception:
        os.unlink(tmp)
        raise


# ---- driver --------------------------------------------------------------

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--provider", default="mock",
                    choices=["mock", "screenscraper"])
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--refresh", action="store_true",
                    help="re-scrape existing sidecars")
    args = ap.parse_args()

    dat = load_dat(HERE / "dats/nointro-snes-pc.dat", key="ni", group="ni")
    games = plan_releases(dat.entries)
    keys = sorted(games)
    if args.limit:
        keys = keys[: args.limit]

    if args.provider == "mock":
        provider = MockProvider()
    else:
        provider = ScreenScraperProvider("snes", cache_dir=HERE / "out" / "sscache",
                                         refresh=args.refresh, min_interval=1.1)

    todo, skipped = [], 0
    for k in keys:
        out = META / (bl.sanitize(k) + ".toml")
        if out.exists() and not args.refresh:
            skipped += 1
            continue
        todo.append((k, out))
    print(f"games: {len(keys)}  todo: {len(todo)}  (sidecars exist: {skipped})")

    stats = {"written": 0, "releases": 0, "hits": 0, "misses": 0, "fields": 0}
    lock = threading.Lock()

    def do(item):
        key, out = item
        try:
            releases, primary = [], None
            for e in games[key]:
                if not e.roms or not e.roms[0].sha1:
                    continue
                rel = rel_obj(e, e.roms[0])
                m = provider.lookup("snes", rel)
                fields = dict(m.fields) if m else {}
                prov = dict(m.prov) if m else {"provider": provider.name,
                                               "query": f"rom{rel.algo}",
                                               "hit": "none"}
                fields = {"rom_name": rel.file, "rom_sha1": rel.sha1,
                          "rom_size": rel.size, **fields}
                if m:
                    fields["matched"] = True
                releases.append({"fields": fields, "prov": prov})
                if primary is None:
                    primary = rel
                with lock:
                    stats["releases"] += 1
                    stats["hits" if m else "misses"] += 1
                    stats["fields"] += len(m.fields) if m else 0
            if primary is None:
                return key, "no-hash", None
            text = dump_toml({"name": key, "key_sha1": primary.sha1}, releases)
            write_atomic(str(out), text)
            with lock:
                stats["written"] += 1
            return key, "ok", None
        except AuthError as ex:
            return key, "fatal", ex
        except Exception as ex:
            return key, "error", ex

    fatal = None
    work = ThreadPoolExecutor(1 if args.provider == "screenscraper"
                              else args.jobs)
    with work as pool:
        for key, state, ex in pool.map(do, todo):
            if state == "fatal":
                fatal = ex
                break
            if state not in ("ok",):
                print(f"{state}: {key}: {ex}")
    print(f"written: {stats['written']}  releases: {stats['releases']}  "
          f"provider hits: {stats['hits']}  misses: {stats['misses']}  "
          f"metadata fields: {stats['fields']}")
    if fatal:
        print(f"FATAL (auth/quota — fix credentials before rerunning): {fatal}")
        sys.exit(2)


if __name__ == "__main__":
    main()
