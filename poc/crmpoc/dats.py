"""DAT parsing: load No-Intro / GoodTools / libretro DATs into one model.

Supports the two on-disk formats we actually meet in the wild:

* logiqx XML (``<datafile><header>..``) — No-Intro official and OpenGood
* clrmamepro text (``game ( name ... rom ( ... ) )``) — libretro-dats mirrors

The point of this module (and of the PoC) is that *both* collapse into one
flat index of ROM hashes -> entries, and matching is pure hash lookup.
"""

from __future__ import annotations

import re
import xml.etree.ElementTree as ET
from dataclasses import dataclass, field
from pathlib import Path


@dataclass(frozen=True)
class RomDecl:
    """One ROM file as declared by a DAT entry."""
    name: str
    size: int | None = None
    crc32: str | None = None      # lowercase hex
    md5: str | None = None
    sha1: str | None = None


@dataclass
class DatEntry:
    """A <game>/game declaration. For cart DATs: one game version."""
    dat: str                      # owning DatFile.key
    name: str                     # DAT game name, e.g. "Super Metroid (USA, Europe) (En,Fr,De)"
    parent: str | None = None     # cloneof / romof if present
    roms: list[RomDecl] = field(default_factory=list)
    is_bios: bool = False
    is_device: bool = False


@dataclass
class DatFile:
    key: str                      # short id, e.g. "nointro-snes"
    group: str                    # "nointro" | "goodtools" | ...
    name: str
    version: str
    entries: list[DatEntry]

    def index(self) -> "HashIndex":
        return HashIndex.build(self.key, self.entries)


class HashIndex:
    """sha1 / md5 / (crc32,size) -> entries, built from one DAT."""

    def __init__(self, dat_key: str):
        self.dat_key = dat_key
        self.by_sha1: dict[str, list[DatEntry]] = {}
        self.by_md5: dict[str, list[DatEntry]] = {}
        self.by_crc_size: dict[tuple[str, int], list[DatEntry]] = {}

    @classmethod
    def build(cls, dat_key: str, entries: list[DatEntry]) -> "HashIndex":
        idx = cls(dat_key)
        for e in entries:
            for r in e.roms:
                if r.sha1:
                    idx.by_sha1.setdefault(r.sha1, []).append(e)
                if r.md5:
                    idx.by_md5.setdefault(r.md5, []).append(e)
                if r.crc32 and r.size is not None:
                    idx.by_crc_size.setdefault((r.crc32, r.size), []).append(e)
        return idx

    def lookup(self, sha1: str | None, md5: str | None,
               crc32: str | None, size: int | None) -> DatEntry | None:
        """Best available hash lookup (sha1 > md5 > crc+size)."""
        if sha1 and (hits := self.by_sha1.get(sha1)):
            return hits[0]
        if md5 and (hits := self.by_md5.get(md5)):
            return hits[0]
        if crc32 and size is not None and (hits := self.by_crc_size.get((crc32, size))):
            return hits[0]
        return None


# --------------------------------------------------------------------------
# Format: logiqx XML
# --------------------------------------------------------------------------

def parse_logiqx_xml(path: Path, key: str, group: str) -> DatFile:
    entries: list[DatEntry] = []
    header_name = header_version = ""
    for _event, el in ET.iterparse(path, events=("end",)):
        if el.tag == "header":
            header_name = (el.findtext("name") or "").strip()
            header_version = (el.findtext("version") or "").strip()
            el.clear()
        elif el.tag == "game":
            name = el.get("name", "")
            parent = el.get("cloneof") or el.get("romof") or None
            entry = DatEntry(dat=key, name=name, parent=parent or None)
            for rom in el.iter("rom"):
                entry.roms.append(RomDecl(
                    name=rom.get("name", ""),
                    size=_int_or_none(rom.get("size")),
                    crc32=_hex_or_none(rom.get("crc")),
                    md5=_hex_or_none(rom.get("md5")),
                    sha1=_hex_or_none(rom.get("sha1")),
                ))
            entries.append(entry)
            el.clear()
    return DatFile(key, group, header_name, header_version, entries)


# --------------------------------------------------------------------------
# Format: clrmamepro text
# --------------------------------------------------------------------------

_GAME_BLOCK_RE = re.compile(r"^game\s*\(\s*\n(.*?)^\)", re.M | re.S)
_NAME_RE = re.compile(r'^\s*name\s+"((?:[^"\\]|\\.)*)"', re.M)
_ATTR_RE = re.compile(r'(\w+)\s+(?:"([^"]*)"|(\S+))')


def parse_clrmamepro_text(path: Path, key: str, group: str) -> DatFile:
    text = path.read_text(encoding="utf-8", errors="replace")
    header_name = header_version = ""
    m = re.search(r'^clrmamepro\s*\(\s*\n(.*?)^\)', text, re.M | re.S)
    if m:
        attrs = _cmpro_attrs(m.group(1))
        header_name = attrs.get("name", "")
        header_version = attrs.get("version", "")

    entries: list[DatEntry] = []
    for block in _GAME_BLOCK_RE.findall(text):
        # first `name "..."` in the block is the game name
        nm = _NAME_RE.search(block)
        if not nm:
            continue
        entry = DatEntry(dat=key, name=nm.group(1))
        # clrmamepro puts each rom ( ... ) on its own line; a naive regex
        # breaks on parentheses inside quoted names, so parse per line.
        for line in block.splitlines():
            line = line.strip()
            if not line.startswith("rom ("):
                continue
            inner = line[len("rom ("):].rstrip()
            if inner.endswith(")"):
                inner = inner[:-1]
            a = _cmpro_attrs(inner)
            entry.roms.append(RomDecl(
                name=a.get("name", ""),
                size=_int_or_none(a.get("size")),
                crc32=_hex_or_none(a.get("crc")),
                md5=_hex_or_none(a.get("md5")),
                sha1=_hex_or_none(a.get("sha1")),
            ))
        entries.append(entry)
    return DatFile(key, group, header_name, header_version, entries)


def _cmpro_attrs(block: str) -> dict[str, str]:
    out: dict[str, str] = {}
    for m in _ATTR_RE.finditer(block):
        key, quoted, bare = m.group(1), m.group(2), m.group(3)
        out[key] = quoted if quoted is not None else (bare or "")
    return out


def _int_or_none(s: str | None) -> int | None:
    try:
        return int(s) if s else None
    except ValueError:
        return None


def _hex_or_none(s: str | None) -> str | None:
    s = (s or "").strip().lower()
    return s or None


# --------------------------------------------------------------------------

def load_dat(path: str | Path, key: str, group: str) -> DatFile:
    """Auto-detect format and load a DAT file."""
    path = Path(path)
    with path.open("r", encoding="utf-8", errors="replace") as f:
        first = f.readline()
        if not first.strip():
            first = f.readline()
    if first.lstrip().startswith("<?xml") or "<datafile" in first:
        return parse_logiqx_xml(path, key, group)
    return parse_clrmamepro_text(path, key, group)
