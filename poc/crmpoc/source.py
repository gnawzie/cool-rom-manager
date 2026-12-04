"""Source scanning: walk a dirty directory, hash every ROM payload.

Handles loose files and archive containers (.7z/.zip via `7z`, .rar via
`unrar`) by streaming payloads through subprocess pipes — no extraction to
disk. For small files we additionally hash header-stripped *variants*
(drop first/last 512 bytes). NOTE: the PoC uses a size heuristic for
stripping; production crm matches No-Intro header XML signatures instead.
"""

from __future__ import annotations

import hashlib
import subprocess
import zlib
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

ARCHIVE_EXTS = {".7z", ".zip", ".rar"}
BANNER_MARKS = (b"UNRAR ", b"7-Zip ")


@dataclass(frozen=True)
class Variant:
    label: str                 # "raw" | "strip-head-512" | "strip-tail-512"
    size: int
    crc32: str
    md5: str
    sha1: str


@dataclass
class FileDigest:
    container: str             # archive path or "" for loose
    inner: str                 # file name (archive entry or basename)
    ext: str
    variants: list[Variant] = field(default_factory=list)


def _variant(label: str, data: bytes) -> Variant:
    return Variant(
        label=label,
        size=len(data),
        crc32=f"{zlib.crc32(data):08x}",
        md5=hashlib.md5(data).hexdigest(),
        sha1=hashlib.sha1(data).hexdigest(),
    )


def variants_for(data: bytes, ext: str, strip_variants: bool) -> list[Variant]:
    out = [_variant("raw", data)]
    if strip_variants and len(data) > 512:
        out.append(_variant("strip-head-512", data[512:]))
        out.append(_variant("strip-tail-512", data[:-512]))
    return out


def _run_pipe(cmd: list[str]) -> bytes:
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          check=True)
    data = proc.stdout
    # `unrar p`/`7z e -so` can prefix a banner on stdout; strip known banners.
    for mark in BANNER_MARKS:
        if data.startswith(mark):
            idx = data.find(b"\n\n")
            if 0 <= idx < 4096:
                data = data[idx + 2:]
    return data


def _list_7z(path: Path) -> list[tuple[str, int]]:
    """(entry_path, uncompressed_size) for files in a 7z/zip."""
    out = subprocess.run(["7z", "l", "-slt", "-y", str(path)],
                         stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                         check=True).stdout.decode(errors="replace")
    entries: list[tuple[str, int]] = []
    cur_name: str | None = None
    cur_size: int | None = None
    for line in out.splitlines():
        line = line.strip()
        if line.endswith("-----------"):
            cur_name = cur_size = None
        elif line.startswith("Path = "):
            cur_name = line[7:]
        elif line.startswith("Size = "):
            try:
                cur_size = int(line[7:])
            except ValueError:
                cur_size = None
        elif line.startswith("Attributes = "):
            attrs = line[13:]
            if cur_name and "D" not in attrs.split()[0][:2] and cur_size:
                if cur_name != path.name:      # 7z lists the archive itself first
                    entries.append((cur_name, cur_size))
            cur_name = cur_size = None
    return entries


def _list_rar(path: Path) -> list[tuple[str, int]]:
    out = subprocess.run(["unrar", "lb", str(path)],
                         stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                         check=True).stdout.decode(errors="replace")
    # `lb` prints names only; sizes come from the extraction anyway
    return [(l.strip(), -1) for l in out.splitlines() if l.strip()]


def read_entries(container: Path, entry: str, max_bytes: int) -> bytes | None:
    suffix = container.suffix.lower()
    try:
        if suffix in (".7z", ".zip", ".gz", ".bz2", ".xz"):
            data = _run_pipe(["7z", "e", "-so", "-y", str(container), "--", entry])
        elif suffix == ".rar":
            data = _run_pipe(["unrar", "p", "-idp", "-y", str(container), entry])
        else:
            data = container.read_bytes()
    except subprocess.CalledProcessError:
        return None
    if max_bytes and len(data) > max_bytes:
        return None
    return data


def digest_one(job: tuple[str, str | None, set[str], int, bool]) -> list[FileDigest]:
    """Worker entry: (dir_or_archive, inner_entry, rom_exts, max_bytes, strips)."""
    base, inner, rom_exts, max_bytes, strips = job
    path = Path(base)
    results: list[FileDigest] = []

    def digest_bytes(container: str, name: str, data: bytes) -> None:
        ext = Path(name).suffix.lower()
        fd = FileDigest(container=container, inner=Path(name).name, ext=ext)
        # strip variants only pay off for cart-size files; discs are pointless
        do_strips = strips and len(data) <= 16 * 1024 * 1024
        fd.variants = variants_for(data, ext, do_strips)
        results.append(fd)

    try:
        if path.suffix.lower() == ".rar":
            entries = _list_rar(path)
        elif path.suffix.lower() in ARCHIVE_EXTS or path.suffix.lower() in {".gz", ".bz2", ".xz"}:
            entries = _list_7z(path)
        else:
            entries = None

        if entries is not None:
            for name, _size in entries:
                if Path(name).suffix.lower() not in rom_exts:
                    continue
                data = read_entries(path, name, max_bytes)
                if data is not None:
                    digest_bytes(str(path), name, data)
        elif inner is None and path.is_file():
            if path.suffix.lower() in rom_exts:
                data = read_entries(path, path.name, max_bytes)
                if data is not None:
                    digest_bytes("", str(path), data)
    except Exception as exc:  # noqa: BLE001 — PoC: report, never crash the pool
        results.append(FileDigest(container=str(path), inner=f"ERROR: {exc}", ext=""))
    return results


def scan(source_dirs: list[str], rom_exts: set[str], *, max_bytes: int = 16 * 1024 * 1024,
         jobs: int = 8, limit: int | None = None,
         verbose: bool = False) -> list[FileDigest]:
    """Scan dirs, return one FileDigest per ROM payload found."""
    work: list[tuple[str, None, set[str], int, bool]] = []
    for d in source_dirs:
        root = Path(d)
        for p in sorted(root.rglob("*")):
            if p.is_file():
                work.append((str(p), None, rom_exts, 0 if p.suffix.lower() not in ARCHIVE_EXTS else max_bytes, True))
    if limit:
        work = work[:limit]

    out: list[FileDigest] = []
    done = 0
    with ProcessPoolExecutor(max_workers=jobs) as pool:
        for results in pool.map(digest_one, work, chunksize=4):
            out.extend(results)
            done += 1
            if verbose and done % 250 == 0:
                print(f"  scanned {done}/{len(work)} containers, "
                      f"{len(out)} payloads...", flush=True)
    return out
