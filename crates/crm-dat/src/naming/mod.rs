//! Name-convention parsers: raw DAT names → [`ParsedName`].
//!
//! Filters ("USA only", "non-prototype") must behave identically across DAT
//! groups, so each group's convention is parsed onto the one canonical model
//! (docs/03-dat-ecosystem.md §7). Dispatch is by [`DatGroup`]:
//!
//! * No-Intro / Libretro mirrors / Custom → [`nointro`]
//! * Redump → [`redump`]
//! * GoodTools → [`goodtools`] (legacy flags `[b1]`, `[t1S]`, `(PAL)`, …)
//! * TOSEC → the No-Intro parser as a stopgap; TOSEC's `(1993)(Company)(Disk A)`
//!   shape deserves its own parser (TODO, not needed for v1).
//!
//! Two rules govern every parser here:
//!
//! 1. **Unrecognized fields are kept, never guessed.** They land in
//!    `additional`/`special` verbatim, so a report can show what we did not
//!    understand instead of silently misfiling it.
//! 2. **A parenthesized group is only a field if we can name it.** Titles
//!    legitimately contain parentheses, so an unclassifiable group stays part of
//!    the title rather than vanishing into metadata.

use crm_core::dat::DatGroup;
use crm_core::naming::{Devstatus, Lang, ParsedName, Region};

pub mod goodtools;
pub mod nointro;
pub mod redump;

/// Parse a raw DAT name according to its DAT group's convention. Never fails:
/// an unparseable name yields a `ParsedName` that keeps the raw text and marks
/// everything unknown.
pub fn parse(group: &DatGroup, raw: &str) -> ParsedName {
    match group {
        DatGroup::Redump => redump::parse(raw),
        DatGroup::GoodTools => goodtools::parse(raw),
        DatGroup::NoIntro | DatGroup::Libretro | DatGroup::Custom(_) => nointro::parse(raw),
        // TOSEC names carry no region/devstatus fields in the shape we assume;
        // the lenient parser keeps every unrecognized field visible.
        DatGroup::Tosec => nointro::parse(raw),
    }
}

/// Fill `Release::parsed` for every release in a DAT, using the DAT's own group.
///
/// Kept separate from parsing the file: `crm_dat::load` produces the DAT as
/// written, and annotation is a second, repeatable pass. Re-annotating after a
/// DAT update is therefore cheap and idempotent.
pub fn annotate(dat: &mut crm_core::dat::Dat) {
    for release in &mut dat.releases {
        release.parsed = Some(parse(&dat.set.group, &release.name));
    }
}

// ---------------------------------------------------------------------------
// Shared scanning
// ---------------------------------------------------------------------------

/// One `(...)` or `[...]` group lifted out of a name, with its original text.
#[derive(Debug, Clone)]
pub(crate) struct Group {
    /// Inner text, trimmed.
    pub text: String,
    /// Original text including brackets, e.g. `[b1]`.
    pub raw: String,
}

/// One piece of a name, in original order: literal text or a `(...)`/`[...]`
/// group. Order matters because titles may legitimately contain parentheses —
/// a group we cannot classify has to go back into the title *where it was*.
#[derive(Debug, Clone)]
pub(crate) enum Segment {
    Text(String),
    Group(Group),
}

/// Split a name into text and balanced `(...)` / `[...]` groups, in order.
///
/// Parentheses may nest inside a title; only the outermost group is a candidate
/// field, and the caller decides whether it *is* a field at all.
pub(crate) fn scan(name: &str) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    let mut buf = String::new();
    let mut chars = name.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '[' => {
                let mut inner = String::new();
                let closed = loop {
                    match chars.next() {
                        Some(']') => break true,
                        Some(ch) => inner.push(ch),
                        None => break false,
                    }
                };
                if closed {
                    push_text(&mut segments, &mut buf);
                    segments.push(Segment::Group(Group {
                        text: inner.trim().to_string(),
                        raw: format!("[{inner}]"),
                    }));
                } else {
                    // Unterminated: the remainder is title text, brackets included.
                    buf.push('[');
                    buf.push_str(&inner);
                }
            }
            '(' => {
                let mut inner = String::new();
                let mut depth = 1usize;
                let closed = loop {
                    match chars.next() {
                        Some('(') => {
                            depth += 1;
                            inner.push('(');
                        }
                        Some(')') => {
                            depth -= 1;
                            if depth == 0 {
                                break true;
                            }
                            inner.push(')');
                        }
                        Some(ch) => inner.push(ch),
                        None => break false,
                    }
                };
                if closed {
                    push_text(&mut segments, &mut buf);
                    segments.push(Segment::Group(Group {
                        text: inner.trim().to_string(),
                        raw: format!("({inner})"),
                    }));
                } else {
                    buf.push('(');
                    buf.push_str(&inner);
                }
            }
            _ => buf.push(c),
        }
    }
    push_text(&mut segments, &mut buf);
    segments
}

fn push_text(segments: &mut Vec<Segment>, buf: &mut String) {
    if !buf.is_empty() {
        segments.push(Segment::Text(std::mem::take(buf)));
    }
}

/// Reassemble the title from the fragments left after field extraction.
pub(crate) fn join_title(parts: &[String]) -> String {
    parts
        .iter()
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .trim_matches(|c: char| c == ',' || c == '-' || c == '_')
        .trim()
        .to_string()
}

// ---------------------------------------------------------------------------
// Field classification helpers
// ---------------------------------------------------------------------------

/// What a parenthesized group means, once recognized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Field {
    Regions(Vec<Region>),
    Languages(Vec<Lang>),
    Devstatus(Devstatus),
    Revision(String),
    Disc {
        number: Option<u16>,
        side: Option<char>,
    },
    Bios,
    /// Kept verbatim in `ParsedName::additional`.
    Additional(String),
    /// Kept verbatim in `ParsedName::special`.
    Special(String),
    /// Not a field: leave it in the title.
    Title,
}

/// Split on commas and trim; `(USA, Europe)` → `["USA", "Europe"]`.
pub(crate) fn comma_parts(text: &str) -> Vec<String> {
    text.split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Is every comma-separated token in `vocab` (case-insensitive)?
pub(crate) fn all_in(text: &str, vocab: &[&str]) -> bool {
    let parts = comma_parts(text);
    !parts.is_empty()
        && parts
            .iter()
            .all(|p| vocab.iter().any(|v| v.eq_ignore_ascii_case(p)))
}

/// A trailing build/edition number: `(Beta 2)`, `(Proto 1)`, `(Rev 3)`.
pub(crate) fn head_word(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c.is_ascii_digit())
        .next()
        .unwrap_or("")
        .to_string()
}

pub(crate) fn has_trailing_number(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_digit())
}

/// Date-ish token: `(2011-06-03)`, `(2010)`, `(20110603)`.
pub(crate) fn is_date(text: &str) -> bool {
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    let separators = text.len() - digits.len();
    // Exactly these shapes: `(2011)`, `(20110603)`, `(2011-06-03)`. A 4-digit
    // token with separators (`(20-11)`) is *not* a date.
    matches!((digits.len(), separators), (4, 0) | (8, 0) | (8, 2))
}

/// Find a devstatus mentioned anywhere in a parenthesized field.
///
/// Real names put the word in surprising places: `"(Beta1)"`, `"(Beta-A)"`,
/// `"(Demo-CD)"`, `"(Interactive Demo)"`, `"(Beta-Dec1994)"`. So each token is
/// split on separators and only its **leading alphabetic run** is matched
/// exactly against the vocabulary — which is what keeps `"(Protonic Energy)"`,
/// `"(Demon Table)"` and `"(Unlimited Lives)"` out of the Proto/Demo buckets.
pub(crate) fn devstatus_in(text: &str) -> Option<Devstatus> {
    for token in text.split_whitespace() {
        for piece in token.split(['-', '_', '/']) {
            let alpha: String = piece.chars().take_while(|c| c.is_alphabetic()).collect();
            if let Some(status) = devstatus_word(&alpha) {
                return Some(status);
            }
        }
    }
    None
}

/// Map a vocabulary word onto a `Devstatus`, or `None`.
pub(crate) fn devstatus_word(word: &str) -> Option<Devstatus> {
    match word.to_ascii_lowercase().as_str() {
        "beta" => Some(Devstatus::Beta),
        "proto" | "prototype" => Some(Devstatus::Proto),
        "sample" => Some(Devstatus::Sample),
        "demo" => Some(Devstatus::Demo),
        // GoodTools/No-Intro use several words for "not a retail release a
        // fan made": hacks, cheats, trains, translations, homebrew. They are
        // one bucket for export filtering, but the raw token is preserved.
        "aftermarket" | "hack" | "hacks" | "homebrew" | "trained" | "trainee" | "translation"
        | "untranslated" => Some(Devstatus::Aftermarket),
        "unl" | "unlicensed" => Some(Devstatus::Unlicensed),
        "pirate" => Some(Devstatus::Pirate),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(segs: &[Segment]) -> Vec<&str> {
        segs.iter()
            .filter_map(|s| match s {
                Segment::Group(g) => Some(g.text.as_str()),
                Segment::Text(_) => None,
            })
            .collect()
    }

    #[test]
    fn scan_lifts_parens_and_brackets_and_keeps_order() {
        let segs = scan("Super Metroid (USA, Europe) [b] (Rev A)");
        assert_eq!(groups(&segs), ["USA, Europe", "b", "Rev A"]);
        assert!(matches!(segs[0], Segment::Text(ref t) if t.trim() == "Super Metroid"));
    }

    #[test]
    fn nested_parens_stay_together() {
        let segs = scan("Game (Extra (Info)) (USA)");
        assert_eq!(groups(&segs), ["Extra (Info)", "USA"]);
    }

    #[test]
    fn unterminated_group_stays_in_the_title_rather_than_being_dropped() {
        let segs = scan("Broken Name (USA");
        assert!(groups(&segs).is_empty(), "an unclosed group is not a field");
        assert!(matches!(&segs[0], Segment::Text(ref t) if t == "Broken Name (USA"));
    }

    #[test]
    fn unterminated_bracket_does_not_swallow_the_name() {
        let segs = scan("Weird [name");
        assert!(groups(&segs).is_empty());
        assert!(matches!(&segs[0], Segment::Text(ref t) if t == "Weird [name"));
    }

    #[test]
    fn title_collapses_whitespace_and_trailing_separators() {
        assert_eq!(
            join_title(&["  Foo   ".into(), "-".into(), String::new()]),
            "Foo"
        );
    }

    #[test]
    fn devstatus_mention_is_found_wherever_it_sits() {
        // Shapes observed in poc/dats/OpenSNES.dat and redump-pc.dat.
        assert_eq!(devstatus_in("Beta1"), Some(Devstatus::Beta));
        assert_eq!(devstatus_in("Beta-A"), Some(Devstatus::Beta));
        assert_eq!(devstatus_in("Demo-CD"), Some(Devstatus::Demo));
        assert_eq!(devstatus_in("Interactive Demo"), Some(Devstatus::Demo));
        assert_eq!(devstatus_in("Beta-Dec1994"), Some(Devstatus::Beta));
        assert_eq!(devstatus_in("SMW1 Hack"), Some(Devstatus::Aftermarket));
        // Near-misses must NOT match: prefix matching would corrupt reports.
        assert_eq!(devstatus_in("Protonic Energy"), None);
        assert_eq!(devstatus_in("Demon Table"), None);
        assert_eq!(devstatus_in("Unlimited Lives"), None);
        assert_eq!(devstatus_in("Unlocked"), None);
        assert_eq!(devstatus_in("Virtual Console"), None);
    }

    #[test]
    fn devstatus_vocabulary_is_intentional() {
        assert_eq!(devstatus_word("Beta"), Some(Devstatus::Beta));
        assert_eq!(devstatus_word("PROTOTYPE"), Some(Devstatus::Proto));
        assert_eq!(devstatus_word("homebrew"), Some(Devstatus::Aftermarket));
        assert_eq!(devstatus_word("Unl"), Some(Devstatus::Unlicensed));
        // Not devstatuses: these are distribution/platform markers.
        assert_eq!(devstatus_word("Virtual Console"), None);
        assert_eq!(devstatus_word("Rerelease"), None);
        assert_eq!(devstatus_word("PD"), None);
    }

    #[test]
    fn dates_and_numbered_fields() {
        assert!(is_date("2011-06-03"));
        assert!(is_date("2010"));
        assert!(is_date("20110603"));
        assert!(!is_date("Rev 1"));
        assert_eq!(head_word("Beta 2"), "Beta");
        assert!(has_trailing_number("Proto 1"));
        assert!(!has_trailing_number("Proto"));
    }

    #[test]
    fn all_in_requires_every_token() {
        assert!(all_in("USA, Europe", &["USA", "Europe", "Japan"]));
        assert!(!all_in("USA, En", &["USA", "Europe"]));
        assert!(!all_in("", &["USA"]));
    }
}
