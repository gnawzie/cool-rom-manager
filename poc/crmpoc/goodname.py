"""GoodTools filename parser (PoC subset of the crm 'legacy name model').

Parses names like:
    Sonic Advance (USA) [b+]
    3x3 Eyes - Seima Kourinden (J) [o1]
    Game (USA) (Proto 1)
    Level 9 by X (2010-02-28) (SMW1 Hack)
    ZZZ_Odd Name (U)

into structured metadata. Real GoodTools flags are documented in
test_source/_reference/GoodCodes.txt. The parser is deliberately lenient:
everything unrecognised lands in ``unknown_paren`` / ``unknown_bracket``
so it can be reported instead of silently dropped.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field

# Quality flags (letter then optional counter/plus, e.g. [a1], [b+], [o2C])
QUALITY = {
    "!": "verified",
    "a": "alternate",
    "b": "known-bad",
    "f": "fixed",
    "h": "hack/cheat",
    "o": "overdump",
    "p": "pirate",
    "t": "trained",
    "T+": "newer-translation",
    "T-": "old-translation",
    "S": "super-16 enhancement",   # gb only, harmless elsewhere
    "C": "color-enhancement",      # gb only
    "BF": "bung-fix",              # gb only
}

REGION_CODES = {
    "U": "USA", "E": "Europe", "J": "Japan", "F": "France", "G": "Germany",
    "I": "Italy", "S": "Spain", "P": "Netherlands", "C": "Chinese",
    "K": "Korea", "B": "Brazil", "Q": "Unknown2", "X": "World?",
    "As": "Asia", "Asiam": "Asia", "Asia": "Asia",
    "USA": "USA", "Europe": "Europe", "Japan": "Japan", "World": "World",
    "Brazil": "Brazil", "Australia": "Australia", "Canada": "Canada",
    "England": "England", "Scandinavia": "Scandinavia", "France": "France",
    "Germany": "Germany", "Italy": "Italy", "Spain": "Spain",
    "Netherlands": "Netherlands", "Korea": "Korea", "China": "China",
    "Unl": "Unlicensed-region", "PAL": "PAL", "NTSC": "NTSC", "Asia": "Asia",
}

# Whole-parenthesis categories (substring match, case-insensitive)
KIND_PATTERNS: list[tuple[str, re.Pattern[str]]] = [
    ("proto",      re.compile(r"\bproto", re.I)),
    ("demo",       re.compile(r"\bdemo\b", re.I)),
    ("beta",       re.compile(r"\bbeta\b", re.I)),
    ("sample",     re.compile(r"\bsample\b", re.I)),
    ("preview",    re.compile(r"\bpreview\b", re.I)),
    ("hack",       re.compile(r"\bhack\b", re.I)),
    ("aftermarket", re.compile(r"\baftermarket\b", re.I)),
    ("unlicensed", re.compile(r"\bunl\b", re.I)),
    ("pirate",     re.compile(r"\bpirate\b", re.I)),
    ("trained",    re.compile(r"\btrainee?\b|\btrain\b", re.I)),
    ("translation", re.compile(r"\[?T-|translation|\bby .+ v[\d.]", re.I)),
    ("bios",       re.compile(r"\bbios\b", re.I)),
    ("multicart",  re.compile(r"\d+ ?in ?\d+|\b2 Pak\b", re.I)),
    ("cheat",      re.compile(r"\bcheat\b|\bsv9\b|\bsram\b.*(cheat)|\b999999\b", re.I)),
    ("fixed",      re.compile(r"\bcrack\b|\bfixed\b", re.I)),
    ("bad",        re.compile(r"\bbad\b", re.I)),
    ("homebrew",   re.compile(r"\bhomebrew\b", re.I)),
]

_PAREN_RE = re.compile(r"\(([^()]*)\)")
_BRACKET_RE = re.compile(r"\[([^\[\]]*)\]")
_CHECKSUM_RE = re.compile(r"^\(\d{8}\)$")        # (########) crc code
_ROMSIZE_RE = re.compile(r"^\(\d{1,4}[KkMm]?\)$")  # (512k), (1.5M)... loose
_LANG_RE = re.compile(r"^(?:[A-Za-z]{2})(?:,[A-Za-z]{2})*$")  # (En,Fr,De)


@dataclass
class GoodName:
    original: str
    title: str = ""
    regions: list[str] = field(default_factory=list)
    languages: list[str] = field(default_factory=list)
    quality: list[str] = field(default_factory=list)   # canonical labels
    kinds: list[str] = field(default_factory=list)     # proto/demo/hack/...
    flags_raw_brackets: list[str] = field(default_factory=list)
    unknown_paren: list[str] = field(default_factory=list)
    zzz: bool = False

    @property
    def quality_class(self) -> str:
        """Coarse bucket used in reports — mirrors 'should No-Intro have it?'."""
        q = set(self.quality)
        if "known-bad" in q:
            return "known-bad dump"
        if "overdump" in q:
            return "overdump"
        if "hack/cheat" in q:
            return "hack/cheat"
        if "trained" in q:
            return "trained"
        if "alternate" in q:
            return "alternate"
        if "fixed" in q:
            return "fixed"
        if "pirate" in q:
            return "pirate"
        if "verified" in q:
            return "verified good"
        return "unflagged"


def parse_good_filename(name: str) -> GoodName:
    """Parse a GoodTools-style file/game name. Never fails."""
    g = GoodName(original=name)
    s = name.strip()
    if s.startswith("ZZZ_"):
        g.zzz = True
        s = s[4:]

    for m in _BRACKET_RE.finditer(s):
        token = m.group(1).strip()
        g.flags_raw_brackets.append(token)
        # leading flag char, then counters/variants: !, a1, b+, o1C, h1C, T+, t1 ...
        mm = re.match(r"^(T[+-]|[A-Za-z]{1,2}|!)(?:\d*[+C]*)?[\w .+-]*$", token)
        if mm and mm.group(1) in QUALITY:
            label = QUALITY[mm.group(1)]
            if label not in g.quality:
                g.quality.append(label)

    for m in _PAREN_RE.finditer(s):
        token = m.group(1).strip()
        low = token.lower()
        if _CHECKSUM_RE.match(f"({token})") and re.fullmatch(r"[0-9a-fA-F]{8}", token):
            continue                              # (checksum) code
        if re.fullmatch(r"[\d.]+[KkMm]", token):  # (512k), (1.5M) rom size
            continue
        if re.fullmatch(r"\d{4}-\d{2}-\d{2}", token) or re.fullmatch(r"\d{4}", token):
            continue                              # date
        parts = [p.strip() for p in token.split(",")]
        if all(p in REGION_CODES for p in parts) and parts[0]:
            g.regions.extend(REGION_CODES[p] for p in parts)
            continue
        if _LANG_RE.fullmatch(token) and not token.isupper():
            g.languages.extend(p for p in parts)
            continue
        matched_kind = False
        for kind, pat in KIND_PATTERNS:
            if pat.search(token):
                if kind not in g.kinds:
                    g.kinds.append(kind)
                matched_kind = True
        if not matched_kind and not re.fullmatch(r"\d+(?: ?- ?\d+)?", token):
            g.unknown_paren.append(token)

    title = _PAREN_RE.sub("", s)
    title = _BRACKET_RE.sub("", title)
    g.title = re.sub(r"\s{2,}", " ", title).strip(" -_,.")
    return g
