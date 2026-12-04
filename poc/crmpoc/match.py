"""Classification: No-Intro first, GoodTools as legacy fallback.

Rules implemented (mirror of docs/03-dat-ecosystem.md §5 / FR-LEGACY-*):
  1. try to match every file against the No-Intro DAT (raw hashes first,
     then header-stripped variants);
  2. leftovers go to the GoodTools DAT; the GoodTools *name* explains why
     No-Intro does not have it (known-bad, overdump, hack, proto, ...);
  3. still unmatched => reported as unidentified.
"""

from __future__ import annotations

from dataclasses import dataclass, field

from .dats import DatEntry, HashIndex
from .goodname import GoodName, parse_good_filename
from .source import FileDigest


@dataclass
class MatchResult:
    file: FileDigest
    status: str                      # nointro | good-only | unmatched | error
    via_variant: str = ""            # raw / strip-head-512 / strip-tail-512
    via_algo: str = ""
    entry: DatEntry | None = None
    parent: str | None = None
    good: GoodName | None = None     # parsed name (good-only diagnostics)
    reasons: list[str] = field(default_factory=list)


def _lookup(file: FileDigest, index: HashIndex):
    """Return (entry, variant, algo) for the first hash that hits."""
    for v in file.variants:                       # raw is always first
        e = index.lookup(v.sha1, v.md5, v.crc32, v.size)
        if e:
            algo = ("sha1" if v.sha1 and index.by_sha1.get(v.sha1)
                    else "md5" if v.md5 and index.by_md5.get(v.md5)
                    else "crc+size")
            return e, v.label, algo
    return None, "", ""


def classify(file: FileDigest, nointro: HashIndex, good: HashIndex | None) -> MatchResult:
    if file.ext == "" and file.inner.startswith("ERROR"):
        return MatchResult(file=file, status="error")

    e, variant, algo = _lookup(file, nointro)
    if e:
        return MatchResult(file=file, status="nointro", via_variant=variant,
                           via_algo=algo, entry=e, parent=e.parent)

    if good is not None:
        e, variant, algo = _lookup(file, good)
        if e:
            g = parse_good_filename(e.name)
            reasons = list(dict.fromkeys(
                [g.quality_class, *g.kinds, *(["zzz-unclassified"] if g.zzz else [])]))
            return MatchResult(file=file, status="good-only", via_variant=variant,
                               via_algo=algo, entry=e, good=g, reasons=reasons)

    return MatchResult(file=file, status="unmatched",
                       good=parse_good_filename(file.inner))
