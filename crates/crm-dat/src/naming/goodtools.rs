//! GoodTools naming convention — the legacy tier (docs/03 §5, FR-LEGACY-1).
//!
//! `Title (region-code) [flags]`, e.g. `Sonic Advance (USA) [!]`,
//! `003 by Richard Nixon (2011-06-03) (SMW1 Hack) [b1]`,
//! `Sonic & Knuckles (U) [t1S]`, `Game (PAL) (HES)`.
//!
//! Legacy flags carry meaning the modern DATs dropped, and this parser's whole
//! job is to preserve it without inventing a second naming model:
//!
//! * `[b…]` → `bad_dump` (the one flag export filters must honor),
//! * hack / cheat / train / translation / homebrew → `Devstatus::Aftermarket`,
//! * `[p…]` → `Pirate`, `[o…]` overdump and `[!]` verified → markers only,
//! * **every raw flag token is kept verbatim** in `special`, so nothing is lost
//!   even where the canonical model has no slot for it.
//!
//! Flag grammar (from `GoodCodes.txt` and the OpenGood DATs — observed counts in
//! `poc/dats/OpenSNES.dat`: `[hN]` 646, `[!N]`→`[!]` 1930, `[fN]` 1363,
//! `[tN]` 1060, `[aN]` 952, `[oN]` 445, `[bN]`, `[T+LANG]`, `[FN+C]`, `[HNI]`):
//!
//! ```text
//! flag := ('T' ('+'|'-') | '!' | letter{1,2}) [digits] ['+'|'-'] [extra text]
//! ```

use crm_core::naming::{Devstatus, ParsedName, Region};

use super::{Field, Segment, comma_parts, devstatus_in, head_word, is_date, join_title, scan};

/// GoodTools region codes → canonical regions. Single letters are the classic
/// form; the long spellings appear in later OpenGood releases.
const REGION_CODES: &[(&str, Region)] = &[
    ("U", Region::Usa),
    ("E", Region::Europe),
    ("J", Region::Japan),
    ("F", Region::France),
    ("G", Region::Germany),
    ("I", Region::Italy),
    ("S", Region::Spain),
    ("P", Region::Netherlands),
    ("C", Region::China),
    ("K", Region::Korea),
    ("B", Region::Brazil),
    ("As", Region::Asia),
    ("USA", Region::Usa),
    ("Europe", Region::Europe),
    ("Japan", Region::Japan),
    ("World", Region::World),
    ("Australia", Region::Australia),
    ("Canada", Region::Canada),
    ("England", Region::Uk),
    ("France", Region::France),
    ("Germany", Region::Germany),
    ("Italy", Region::Italy),
    ("Spain", Region::Spain),
    ("Netherlands", Region::Netherlands),
    ("Korea", Region::Korea),
    ("China", Region::China),
    ("Brazil", Region::Brazil),
    ("Sweden", Region::Sweden),
    ("Poland", Region::Poland),
    ("Russia", Region::Russia),
];

/// Broadcast standards and hardware pseudo-regions. Not regions: `(PAL)` says
/// nothing about *where*, and treating it as a region would make a "USA only"
/// export silently include PAL titles.
const STANDARDS: &[&str] = &[
    "PAL",
    "NTSC",
    "HES",
    "NTSC-J",
    "NTSC-U",
    "PAL-A",
    "Super Famicom",
];

pub fn parse(raw: &str) -> ParsedName {
    let mut out = ParsedName::unknown(String::new());
    let mut title_parts: Vec<String> = Vec::new();

    // GoodTools' "uncategorized" bucket prefix (ZZZ_…).
    let (raw, zzz) = match raw.split_once('_') {
        Some(("ZZZ", rest)) => (rest.trim_start(), true),
        _ => (raw, false),
    };
    if zzz {
        out.special.push("ZZZ".to_string());
    }

    for seg in scan(raw) {
        match seg {
            Segment::Text(t) => title_parts.push(t),
            Segment::Group(g) => {
                if g.raw.starts_with('[') {
                    // A GoodTools quality flag: always recorded verbatim, and
                    // mapped onto the canonical model only where the mapping is
                    // unambiguous.
                    if g.text.starts_with('b') {
                        out.bad_dump = true;
                    }
                    if let Some(status) = flag_devstatus(&g.text) {
                        if out.devstatus == Devstatus::Unknown {
                            out.devstatus = status;
                        }
                    }
                    out.special.push(g.raw.clone());
                    continue;
                }
                let field = classify_paren(&g.text);
                match &field {
                    Field::Regions(r) => out.regions.extend(r.iter().cloned()),
                    Field::Languages(l) => out.languages.extend(l.iter().cloned()),
                    Field::Devstatus(s) => {
                        if out.devstatus == Devstatus::Unknown {
                            out.devstatus = *s;
                        }
                        // "(SMW1 Hack)" says *which* hack: keep the text.
                        if !out.special.contains(&g.raw) {
                            out.special.push(g.raw.clone());
                        }
                    }
                    Field::Revision(r) => {
                        out.revision.get_or_insert_with(|| r.clone());
                    }
                    Field::Bios => out.bios = true,
                    Field::Disc { number, side } => {
                        out.disc.get_or_insert(crm_core::naming::Disc {
                            number: *number,
                            of: None,
                            side: *side,
                        });
                    }
                    Field::Special(s) | Field::Additional(s) => {
                        // Keep the exact token: a legacy field we only partly
                        // understand is still evidence.
                        if !out.special.iter().any(|v| *v == g.raw || *v == *s) {
                            out.special.push(g.raw.clone());
                        }
                        if matches!(field, Field::Additional(_)) {
                            out.additional.push(s.clone());
                        }
                    }
                    Field::Title => title_parts.push(g.raw.clone()),
                }
            }
        }
    }

    out.title = join_title(&title_parts);
    if out.title.is_empty() {
        out.title = raw.trim().to_string();
    }
    out
}

/// `[b1]`, `[!]`, `[h1C]`, `[t1S]`, `[T+ENG]`, `[FN+C]`, `[o2]`.
///
/// Returns the devstatus a flag implies, if any. `[b…]` is handled by the
/// caller (it sets `bad_dump`, not a devstatus), and markers like `[!]`,
/// `[o1]`, `[a1]`, `[S]`, `[C]` imply no channel change.
fn flag_devstatus(token: &str) -> Option<Devstatus> {
    let lower = token.to_ascii_lowercase();
    // Translations: [T+lang] a new translation, [T-lang] an older one.
    if lower.starts_with('t') && lower[1..].starts_with(['+', '-']) {
        return Some(Devstatus::Aftermarket);
    }
    match lower.chars().next() {
        Some('h') => Some(Devstatus::Aftermarket), // hack / cheat
        Some('t') => Some(Devstatus::Aftermarket), // trained
        Some('f') => Some(Devstatus::Aftermarket), // fixed / cracked: not a retail dump
        Some('p') => Some(Devstatus::Pirate),
        _ => None,
    }
}

fn classify_paren(text: &str) -> Field {
    if text.eq_ignore_ascii_case("bios") {
        return Field::Bios;
    }
    if STANDARDS.iter().any(|s| s.eq_ignore_ascii_case(text)) {
        return Field::Special(text.to_string());
    }
    let parts = comma_parts(text);
    if parts.len() == 1 {
        if let Some(region) = REGION_CODES
            .iter()
            .find(|(code, _)| code.eq_ignore_ascii_case(&parts[0]))
        {
            return Field::Regions(vec![region.1.clone()]);
        }
        // Legacy kinds are usually qualified: "(SMW1 Hack)", "(TSB Hack)",
        // "(Super Mario Hack)", so the devstatus word may be any token, not just
        // the first.
        if let Some(status) = devstatus_in(text) {
            return Field::Devstatus(status);
        }
        let word = head_word(text);
        let lower = word.to_ascii_lowercase();
        if lower == "rev"
            || (lower.starts_with('v')
                && text[1..].chars().next().is_some_and(|c| c.is_ascii_digit()))
        {
            return Field::Revision(text.to_string());
        }
        if is_date(text) {
            return Field::Additional(text.to_string());
        }
    } else if let Some(regions) = all_region_codes(&parts) {
        return Field::Regions(regions);
    }
    Field::Additional(text.to_string())
}

fn all_region_codes(parts: &[String]) -> Option<Vec<Region>> {
    parts
        .iter()
        .map(|p| {
            REGION_CODES
                .iter()
                .find(|(code, _)| code.eq_ignore_ascii_case(p))
                .map(|(_, r)| r.clone())
        })
        .collect()
}

/// Does this parsed name look like something the GoodTools leftovers folder
/// should accept? (FR-LEGACY-1: prototypes, hacks, bad dumps, translations.)
///
/// A thin convenience over `ParsedName`/`Verdict` so the store layer does not
/// re-derive the rule.
pub fn is_leftover_candidate(p: &ParsedName) -> bool {
    p.bad_dump
        || matches!(
            p.devstatus,
            Devstatus::Proto
                | Devstatus::Beta
                | Devstatus::Demo
                | Devstatus::Sample
                | Devstatus::Aftermarket
                | Devstatus::Pirate
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names copied from `poc/dats/OpenSNES.dat` (OpenGood v3.27).
    #[test]
    fn verified_good_dump() {
        let p = parse("Sonic & Knuckles (USA) [!]");
        assert_eq!(p.title, "Sonic & Knuckles");
        assert_eq!(p.regions, vec![Region::Usa]);
        assert!(!p.bad_dump);
        assert!(!is_leftover_candidate(&p));
    }

    #[test]
    fn known_bad_flag_sets_the_flag_that_filters_honor() {
        let p = parse("003 by Richard Nixon (2011-06-03) (SMW1 Hack) [b1]");
        assert!(p.bad_dump);
        assert_eq!(p.devstatus, Devstatus::Aftermarket);
        assert_eq!(p.title, "003 by Richard Nixon");
        assert_eq!(p.additional, vec!["2011-06-03".to_string()]);
        assert!(p.special.contains(&"[b1]".to_string()), "{:?}", p.special);
        assert!(
            p.special.contains(&"(SMW1 Hack)".to_string()),
            "{:?}",
            p.special
        );
        assert!(is_leftover_candidate(&p));
    }

    #[test]
    fn hack_flag_implies_aftermarket() {
        let p = parse("Super Mario World (Japan) [h1C]");
        assert_eq!(p.devstatus, Devstatus::Aftermarket);
        assert_eq!(p.regions, vec![Region::Japan]);
        assert!(p.special.contains(&"[h1C]".to_string()));
        assert!(is_leftover_candidate(&p));
    }

    #[test]
    fn trained_translation_flag() {
        let p = parse("Final Fantasy IV (U) [t1S]");
        assert_eq!(p.devstatus, Devstatus::Aftermarket);
        assert_eq!(p.regions, vec![Region::Usa]);
    }

    #[test]
    fn overdump_is_a_marker_not_a_channel() {
        let p = parse("Sonic Advance (USA) [o1]");
        assert_eq!(p.devstatus, Devstatus::Unknown);
        assert!(!p.bad_dump);
        assert!(p.special.contains(&"[o1]".to_string()));
    }

    #[test]
    fn pal_is_not_a_region() {
        let p = parse("Some Game (PAL) (HES)");
        assert!(p.regions.is_empty(), "{:?}", p.regions);
        assert!(
            p.special.contains(&"(PAL)".to_string()) || p.special.contains(&"(HES)".to_string()),
            "{:?}",
            p.special
        );
    }

    #[test]
    fn proto_and_beta_in_parens() {
        let p = parse("Street Fighter Alpha (J) (Proto 1)");
        assert_eq!(p.devstatus, Devstatus::Proto);
        assert_eq!(p.regions, vec![Region::Japan]);
        assert!(is_leftover_candidate(&p));
    }

    #[test]
    fn zzz_prefix_is_recorded() {
        let p = parse("ZZZ_Odd Name (U)");
        assert!(p.special.contains(&"ZZZ".to_string()), "{:?}", p.special);
        assert_eq!(p.title, "Odd Name");
    }

    #[test]
    fn multi_region_codes() {
        let p = parse("Some Game (U,E)");
        assert_eq!(p.regions, vec![Region::Usa, Region::Europe]);
    }

    #[test]
    fn never_panics_on_legacy_oddities() {
        for raw in [
            "",
            "[!]",
            "(U)",
            "ZZZ_",
            "Name [unclosed",
            "Name (unclosed",
            "[T+ENG] [b+]",
        ] {
            let _ = parse(raw);
        }
    }
}
