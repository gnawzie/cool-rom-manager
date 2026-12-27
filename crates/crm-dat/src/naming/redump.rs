//! Redump naming convention (docs/03-dat-ecosystem.md §3).
//!
//! `Title (Region) (Disc N) (Side A) (Rev N) (Rerelease) (Alt) (Languages…)`,
//! with release dates as `(YYYY-MM-DD)`. Redump DATs carry no parent/clone
//! links, so disc numbering is the only thing that groups a multi-disc game —
//! which is why `(Disc N)` is parsed rather than kept as free text.
//!
//! Vocabulary grounded in `poc/dats/redump-pc.dat` (62,582 entries):
//! `(USA)` 16662, `(Disc N)` 15319, `(Germany)` 8284, `(Europe)` 8019,
//! `(Rerelease)` 6182, `(Poland)` 4365, `(Alt)` 1970, `(UK)` 1748,
//! `(Covermount)` 1039, `(Side A/B)` 182/329.

use crm_core::naming::{Disc, Lang, ParsedName};

use super::nointro::region_of;
use super::{
    Field, Segment, all_in, comma_parts, devstatus_in, head_word, is_date, join_title, scan,
};

/// Redump uses No-Intro's region spellings plus a few of its own (`UK`).
const REGIONS: &[&str] = &[
    "USA",
    "Japan",
    "Europe",
    "World",
    "Worldwide",
    "Australia",
    "Canada",
    "Asia",
    "Korea",
    "China",
    "Sweden",
    "Finland",
    "Netherlands",
    "Germany",
    "France",
    "Spain",
    "Italy",
    "Poland",
    "Russia",
    "Portugal",
    "Brazil",
    "UK",
    "England",
    "Greece",
    "Hungary",
    "Czech Republic",
    "Taiwan",
];

/// Redump markers that describe the *release*, not the game's channel. They are
/// kept verbatim: export filters today exclude prototypes and betas, and a
/// guess here would silently change what gets exported.
const RELEASE_MARKERS: &[&str] = &[
    "Rerelease",
    "Alt",
    "Covermount",
    "Serialized",
    "Promo",
    "Sample",
    "Jewel Case",
    "Slim Case",
    "Bonus",
    "Limited",
];

pub fn parse(raw: &str) -> ParsedName {
    let mut out = ParsedName::unknown(String::new());
    let mut title_parts: Vec<String> = Vec::new();

    for seg in scan(raw) {
        match seg {
            Segment::Text(t) => title_parts.push(t),
            Segment::Group(g) => {
                let field = classify(&g.text);
                match &field {
                    Field::Regions(r) => out.regions.extend(r.iter().cloned()),
                    Field::Languages(l) => out.languages.extend(l.iter().cloned()),
                    Field::Devstatus(s) => {
                        if out.devstatus == crm_core::naming::Devstatus::Unknown {
                            out.devstatus = *s;
                        }
                    }
                    Field::Revision(r) => {
                        out.revision.get_or_insert_with(|| r.clone());
                    }
                    Field::Disc { number, side } => {
                        out.disc.get_or_insert(Disc {
                            number: *number,
                            of: None,
                            side: *side,
                        });
                    }
                    Field::Bios => out.bios = true,
                    Field::Special(s) => out.special.push(s.clone()),
                    Field::Additional(s) => out.additional.push(s.clone()),
                    Field::Title => {}
                }
                if matches!(field, Field::Title) {
                    title_parts.push(g.raw);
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

fn classify(text: &str) -> Field {
    if text.eq_ignore_ascii_case("bios") {
        return Field::Bios;
    }
    if all_in(text, REGIONS) {
        return Field::Regions(comma_parts(text).iter().map(|p| region_of(p)).collect());
    }
    let parts = comma_parts(text);
    if !parts.is_empty() && parts.iter().all(|p| Lang::parse(p).is_some()) {
        return Field::Languages(parts.iter().filter_map(|p| Lang::parse(p)).collect());
    }
    if parts.len() == 1 {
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
        match lower.as_str() {
            "disc" | "cd" => {
                let rest = text[word.len()..].trim();
                return Field::Disc {
                    number: rest.parse::<u16>().ok(),
                    side: rest
                        .chars()
                        .next()
                        .filter(|c| c.is_alphabetic())
                        .map(|c| c.to_ascii_uppercase()),
                };
            }
            "side" => {
                let rest = text[word.len()..].trim();
                return Field::Disc {
                    number: None,
                    side: rest.chars().next().map(|c| c.to_ascii_uppercase()),
                };
            }
            _ => {}
        }
        if RELEASE_MARKERS.iter().any(|m| m.eq_ignore_ascii_case(text)) {
            return Field::Special(text.to_string());
        }
        if is_date(text) {
            return Field::Additional(text.to_string());
        }
    }
    Field::Additional(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_core::naming::{Devstatus, Region};

    /// Names copied from `poc/dats/redump-pc.dat`.
    #[test]
    fn single_disc_release() {
        let p = parse("BioShock (Australia)");
        assert_eq!(p.title, "BioShock");
        assert_eq!(p.regions, vec![Region::Australia]);
    }

    #[test]
    fn multi_disc_numbering_is_structured() {
        let p = parse("Bioscopia - Where Science Conquers Evil (USA) (Disc 2)");
        assert_eq!(p.title, "Bioscopia - Where Science Conquers Evil");
        assert_eq!(
            p.disc,
            Some(Disc {
                number: Some(2),
                of: None,
                side: None
            })
        );
    }

    #[test]
    fn side_is_a_side_not_a_disc_number() {
        let p = parse("Some Optical Media (Japan) (Side B)");
        assert_eq!(
            p.disc,
            Some(Disc {
                number: None,
                of: None,
                side: Some('B')
            })
        );
    }

    #[test]
    fn languages_with_multi_region() {
        let p = parse("Some Game (Germany) (En,Fr,De,Es,It) (Rerelease)");
        assert_eq!(p.regions, vec![Region::Germany]);
        assert_eq!(
            p.languages.iter().map(|l| l.as_str()).collect::<Vec<_>>(),
            ["en", "fr", "de", "es", "it"]
        );
        assert_eq!(p.special, vec!["Rerelease".to_string()]);
    }

    #[test]
    fn uk_is_not_a_language_and_not_europe() {
        let p = parse("Some Game (UK)");
        assert_eq!(p.regions, vec![Region::Uk]);
        assert!(p.languages.is_empty());
    }

    #[test]
    fn release_markers_are_kept_not_guessed() {
        let p = parse("Some Game (USA) (Covermount) (Alt)");
        assert_eq!(p.special, vec!["Covermount".to_string(), "Alt".to_string()]);
        // Nothing here may look like a clean retail release filter decision.
        assert_eq!(p.devstatus, Devstatus::Unknown);
    }

    #[test]
    fn dates_stay_additional() {
        let p = parse("Some Game (USA) (2003-04-11)");
        assert_eq!(p.additional, vec!["2003-04-11".to_string()]);
        assert_eq!(p.title, "Some Game");
    }
}
