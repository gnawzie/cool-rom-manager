//! No-Intro naming convention (docs/03-dat-ecosystem.md §2).
//!
//! `[BIOS] Title (Region[, Region…]) (En,Fr,…) (Rev N|vN) (Beta|Proto|…)
//! (Additional) (Special) [(Unl)] [[b]]`
//!
//! Only title and region are mandatory and the field order is not guaranteed, so
//! classification is per-group, never positional. The vocabulary below is taken
//! from the real DATs in `poc/dats/` (most common tokens: `(Japan)` 1872,
//! `(USA)` 1218, `(Europe)` 690, `(Beta)` 392, `(Rev N)` 300, `(En)` 186 …).

use crm_core::naming::{Devstatus, Disc, Lang, ParsedName, Region};

use super::{
    all_in, comma_parts, devstatus_in, has_trailing_number, head_word, is_date, join_title, scan,
    Field, Segment,
};

/// Region spellings No-Intro uses: full names. Single-letter codes belong to
/// GoodTools and are handled there.
const REGIONS: &[&str] = &[
    "USA",
    "Japan",
    "Europe",
    "World",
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
    "Uk",
];

pub fn parse(raw: &str) -> ParsedName {
    let mut out = ParsedName::unknown(String::new());
    let mut title_parts: Vec<String> = Vec::new();

    for seg in scan(raw) {
        match seg {
            Segment::Text(t) => title_parts.push(t),
            Segment::Group(g) => {
                let field = classify(&g.text);
                apply(&mut out, &field, &g.text);
                // Unrecognized groups stay in the title, in place.
                if matches!(field, Field::Title) {
                    title_parts.push(g.raw);
                }
            }
        }
    }

    // Bracket markers: `[BIOS]` prefix and `[b]` known-bad suffix (both occur
    // in real No-Intro DATs), recorded verbatim either way.
    for seg in scan(raw) {
        if let Segment::Group(g) = seg {
            if g.raw.starts_with('[') {
                match g.text.to_ascii_lowercase().as_str() {
                    "bios" => out.bios = true,
                    "b" => out.bad_dump = true,
                    _ => {}
                }
                out.special.push(g.raw.clone());
            }
        }
    }

    out.title = join_title(&title_parts);
    if out.title.is_empty() {
        out.title = raw.trim().to_string();
    }
    out
}

fn apply(out: &mut ParsedName, field: &Field, text: &str) {
    match field {
        Field::Regions(regions) => out.regions.extend(regions.iter().cloned()),
        Field::Languages(langs) => out.languages.extend(langs.iter().cloned()),
        Field::Devstatus(status) => {
            let collision = out.devstatus != Devstatus::Unknown;
            if !collision {
                out.devstatus = *status;
            }
            // The model holds exactly one devstatus, and "(Beta 2)" /
            // "(Aftermarket) (Unl)" carry more than a channel. Whatever the
            // model cannot hold is recorded rather than dropped.
            if collision || has_trailing_number(text) || text.split_whitespace().count() > 1 {
                out.additional.push(text.to_string());
            }
        }
        Field::Revision(rev) => {
            out.revision.get_or_insert_with(|| rev.clone());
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
    // Everything else is a single-token field.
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
        if matches!(lower.as_str(), "disc" | "side" | "cd") {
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
        if is_date(text) {
            return Field::Additional(text.to_string());
        }
        // Single-token, no prose: an unknown *marker* (real example: "(NP)").
        // Kept as a field so it is visible in reports.
        if !text.contains(' ') {
            return Field::Additional(text.to_string());
        }
    }
    // Prose in parentheses belongs to the title: No-Intro titles do contain
    // them, and eating them would rename the game.
    Field::Title
}

pub(crate) fn region_of(token: &str) -> Region {
    match token.to_ascii_lowercase().as_str() {
        "usa" => Region::Usa,
        "japan" => Region::Japan,
        "europe" => Region::Europe,
        "world" | "worldwide" => Region::World,
        "uk" => Region::Uk,
        "australia" => Region::Australia,
        "canada" => Region::Canada,
        "asia" => Region::Asia,
        "korea" => Region::Korea,
        "china" => Region::China,
        "sweden" => Region::Sweden,
        "finland" => Region::Finland,
        "netherlands" => Region::Netherlands,
        "germany" => Region::Germany,
        "france" => Region::France,
        "spain" => Region::Spain,
        "italy" => Region::Italy,
        "poland" => Region::Poland,
        "russia" => Region::Russia,
        "portugal" => Region::Portugal,
        "brazil" => Region::Brazil,
        other => Region::Other(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names copied from `poc/dats/nointro-snes-pc.dat`.
    #[test]
    fn plain_release() {
        let p = parse("Super Metroid (USA, Europe)");
        assert_eq!(p.title, "Super Metroid");
        assert_eq!(p.regions, vec![Region::Usa, Region::Europe]);
        // Retail is the default only because nothing said otherwise; a name with
        // no devstatus field is indistinguishable from an unparsed one, and that
        // is why `Devstatus::Unknown` exists separately.
        assert_eq!(p.devstatus, Devstatus::Unknown);
        assert!(p.additional.is_empty());
    }

    #[test]
    fn languages_and_revision() {
        let p = parse("Super Metroid (USA, Europe) (En,Fr,De) (Rev A)");
        assert_eq!(p.title, "Super Metroid");
        assert_eq!(
            p.languages.iter().map(|l| l.as_str()).collect::<Vec<_>>(),
            ["en", "fr", "de"]
        );
        assert_eq!(p.revision.as_deref(), Some("Rev A"));
    }

    #[test]
    fn numbered_devstatus_keeps_which_one() {
        let p = parse("Some Game (Japan) (Beta 2)");
        assert_eq!(p.devstatus, Devstatus::Beta);
        assert_eq!(p.additional, vec!["Beta 2".to_string()]);
        assert!(!p.devstatus.is_final());
    }

    #[test]
    fn bios_prefix_and_bad_dump_marker() {
        let p = parse("[BIOS] Super NES CD-ROM - Boot ROM (Japan) (En) (v0.95) (Proto)");
        assert!(p.bios);
        assert_eq!(p.devstatus, Devstatus::Proto);
        assert_eq!(p.revision.as_deref(), Some("v0.95"));
        assert_eq!(p.title, "Super NES CD-ROM - Boot ROM");

        let bad = parse("Zelda, The - A Link to the Past (USA) [b]");
        assert!(bad.bad_dump);
        assert_eq!(bad.title, "Zelda, The - A Link to the Past");
        assert_eq!(bad.special, vec!["[b]".to_string()]);
    }

    #[test]
    fn aftermarket_is_a_devstatus_and_unl_is_not_doubled() {
        let p = parse("16 BIT XMAS 2011 - Christmas Craze (World) (Aftermarket) (Unl)");
        assert_eq!(p.devstatus, Devstatus::Aftermarket);
        assert_eq!(p.title, "16 BIT XMAS 2011 - Christmas Craze");
        // "(Unl)" maps to a devstatus too, but the first devstatus wins and the
        // second is recorded as a marker rather than being silently dropped.
        assert!(
            p.special.contains(&"(Unl)".to_string()) || p.additional.contains(&"Unl".to_string()),
            "{:?} {:?}",
            p.special,
            p.additional
        );
    }

    #[test]
    fn unknown_parens_are_kept_verbatim() {
        // Real entry: "(NP)" is not a field this parser knows.
        let p = parse("Aretha (Japan) (Rev 1) (NP)");
        assert_eq!(p.title, "Aretha");
        assert_eq!(p.regions, vec![Region::Japan]);
        assert_eq!(p.revision.as_deref(), Some("Rev 1"));
        assert_eq!(p.additional, vec!["NP".to_string()]);
    }

    #[test]
    fn a_title_with_parentheses_keeps_them_in_place() {
        let p = parse("Some Game (Sound Restored) (USA)");
        assert!(p.title.contains("(Sound Restored)"), "{}", p.title);
        assert_eq!(p.regions, vec![Region::Usa]);

        // Order is preserved when the odd group comes first.
        let p = parse("Game (Special Edition) (USA) (Rev 1)");
        assert_eq!(p.title, "Game (Special Edition)");
        assert_eq!(p.regions, vec![Region::Usa]);
        assert_eq!(p.revision.as_deref(), Some("Rev 1"));
    }

    #[test]
    fn date_and_version_fields_do_not_become_regions() {
        let p = parse("Chrono Trigger (USA) (2011-06-03) (v1.1)");
        assert_eq!(p.title, "Chrono Trigger");
        assert_eq!(p.revision.as_deref(), Some("v1.1"));
        assert_eq!(p.additional, vec!["2011-06-03".to_string()]);
    }

    #[test]
    fn disc_and_side_are_parsed() {
        let p = parse("Some Multi (Japan) (Disc 2)");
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
    fn empty_and_odd_names_do_not_panic() {
        for raw in [
            "",
            "   ",
            "()",
            "[]",
            "No parens at all",
            "Trailing (",
            "Weird ]name[",
        ] {
            let p = parse(raw);
            assert!(
                !p.title.is_empty() || raw.trim().is_empty(),
                "title for {raw:?}"
            );
        }
    }
}
