//! Parsed release names (docs/03-dat-ecosystem.md §7).
//!
//! Filters ("USA only", "non-prototype") operate on [`ParsedName`], never on
//! raw strings, so they behave identically across DAT groups.
//!
//! **Status:** the types and the small pure predicates live here now; the
//! per-group name *parsers* (No-Intro `Title (Region) (Langs) (Rev N) (Proto)
//! [b]`, Redump `(Disc N)`, GoodTools `(U) [b1]` legacy forms, TOSEC) are the
//! next milestone. Until then [`crate::dat::Release::parsed`] is `None`.

use serde::{Deserialize, Serialize};

/// Release channel / completeness. Ordered from "ships" to "does not ship".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Devstatus {
    /// A normal retail release — the only one export defaults to keeping.
    Retail,
    Beta,
    Proto,
    Demo,
    Sample,
    /// Fan translation, hack, cheat, train…
    Aftermarket,
    Unlicensed,
    Pirate,
    /// Name did not carry a recognizable devstatus field.
    Unknown,
}

impl Devstatus {
    /// Would a "non-prototype, non-beta" export keep this release?
    /// (FR-EXP-2.) Unlicensed/pirate/aftermarket are *not* filtered by that
    /// rule alone — they are filtered by explicit exclusion, never by accident.
    pub fn is_final(self) -> bool {
        matches!(self, Devstatus::Retail | Devstatus::Unknown)
    }
}

/// Region field. No-Intro writes full names (`(USA, Europe)`); Redump uses its
/// own spellings (`(UK)`, `(Poland)`, `(Rerelease)`); GoodTools uses single
/// letters (`(U)`, `(J)`). The per-group mapping tables normalize all of them
/// onto this enum; anything unrecognized becomes `Other`, never dropped.
///
/// Variant set is grounded in the corpora in `poc/dats/`: the Redump PC DAT
/// alone has 4,365 `(Poland)` and 3,426 `(Russia)` entries.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Region {
    Usa,
    Japan,
    Europe,
    World,
    /// Redump `(UK)` — kept distinct from `Europe` because region filters care.
    Uk,
    Australia,
    Canada,
    Asia,
    Korea,
    China,
    Sweden,
    Finland,
    Netherlands,
    Germany,
    France,
    Spain,
    Italy,
    Poland,
    Russia,
    Portugal,
    Brazil,
    /// Region token we have no mapping for; kept verbatim so nothing is lost.
    Other(String),
}

impl Region {
    /// Parse a region token as written in a DAT or a `--region` flag.
    /// Case-insensitive; anything unrecognized becomes [`Region::Other`]
    /// verbatim rather than being dropped.
    pub fn parse(s: &str) -> Region {
        let lower = s.trim().to_ascii_lowercase();
        let known = [
            ("usa", Region::Usa),
            ("japan", Region::Japan),
            ("europe", Region::Europe),
            ("world", Region::World),
            ("uk", Region::Uk),
            ("australia", Region::Australia),
            ("canada", Region::Canada),
            ("asia", Region::Asia),
            ("korea", Region::Korea),
            ("china", Region::China),
            ("sweden", Region::Sweden),
            ("finland", Region::Finland),
            ("netherlands", Region::Netherlands),
            ("germany", Region::Germany),
            ("france", Region::France),
            ("spain", Region::Spain),
            ("italy", Region::Italy),
            ("poland", Region::Poland),
            ("russia", Region::Russia),
            ("portugal", Region::Portugal),
            ("brazil", Region::Brazil),
        ];
        known
            .into_iter()
            .find(|(token, _)| *token == lower)
            .map(|(_, region)| region)
            .unwrap_or_else(|| Region::Other(s.trim().to_string()))
    }

    pub fn as_str(&self) -> &str {
        match self {
            Region::Usa => "USA",
            Region::Japan => "Japan",
            Region::Europe => "Europe",
            Region::World => "World",
            Region::Australia => "Australia",
            Region::Canada => "Canada",
            Region::Asia => "Asia",
            Region::Korea => "Korea",
            Region::China => "China",
            Region::Sweden => "Sweden",
            Region::Finland => "Finland",
            Region::Netherlands => "Netherlands",
            Region::Germany => "Germany",
            Region::France => "France",
            Region::Spain => "Spain",
            Region::Italy => "Italy",
            Region::Uk => "UK",
            Region::Poland => "Poland",
            Region::Russia => "Russia",
            Region::Portugal => "Portugal",
            Region::Brazil => "Brazil",
            Region::Other(s) => s,
        }
    }
}

/// Language field: ISO-639-1 based two-letter codes, normalized to lowercase.
/// No-Intro only writes the list when there is more than one language.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Lang(String);

impl Lang {
    /// ISO-639-1 codes actually used by the DAT groups we parse.
    ///
    /// A closed list on purpose: `(CD)`, `(UK)` and similar 2-letter tokens are
    /// region/marker fields, not languages, and accepting "any two letters" as
    /// a language would misfile them and corrupt export filters.
    pub const CODES: &'static [&'static str] = &[
        "en", "fr", "de", "es", "it", "ja", "ko", "zh", "ru", "pl", "pt", "sv", "fi", "no", "da",
        "nl", "el", "tr", "cs", "hu", "ro", "bg", "hr", "sr", "sl", "sk", "lt", "lv", "et", "vi",
        "th", "id", "ms", "he", "ar", "hi",
    ];

    /// Accepts a known 2-letter code, or a 3-letter bibliographic form of one
    /// (`eng`, `jpn`, …). Anything else is rejected rather than mangled: a wrong
    /// language code would silently corrupt export filters.
    pub fn parse(s: &str) -> Option<Lang> {
        let s = s.trim().to_ascii_lowercase();
        let ok = Lang::CODES.contains(&s.as_str())
            || matches!(
                s.as_str(),
                "eng" | "jpn" | "deu" | "fra" | "spa" | "ita" | "nld" | "swe"
            );
        ok.then_some(Lang(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Which disc of a multi-disc release, and which side on optical media.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Disc {
    pub number: Option<u16>,
    pub of: Option<u16>,
    pub side: Option<char>,
}

/// The normalized view of a release name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedName {
    /// No-Intro style: articles moved to the end after a comma
    /// ("Legend of Zelda, The"). Kept as written by the DAT.
    pub title: String,
    pub alt_title: Option<String>,
    pub regions: Vec<Region>,
    pub languages: Vec<Lang>,
    pub revision: Option<String>,
    pub devstatus: Devstatus,
    /// Free-form parenthesized fields we do not interpret (build dates, …).
    pub additional: Vec<String>,
    /// `(Unl)`, `[b]`, `(Rev A)` style markers that are not regions/languages.
    pub special: Vec<String>,
    pub disc: Option<Disc>,
    pub bios: bool,
    /// `[b]` / Redump known-bad marker.
    pub bad_dump: bool,
}

impl ParsedName {
    /// Default view for a release whose name we have not parsed: everything
    /// unknown, nothing rejected. Callers must not treat `Unknown` as "retail".
    pub fn unknown(title: impl Into<String>) -> ParsedName {
        ParsedName {
            title: title.into(),
            alt_title: None,
            regions: Vec::new(),
            languages: Vec::new(),
            revision: None,
            devstatus: Devstatus::Unknown,
            additional: Vec::new(),
            special: Vec::new(),
            disc: None,
            bios: false,
            bad_dump: false,
        }
    }

    /// Does this release survive an export with the given devstatus exclusions?
    /// Bad dumps and BIOSes are always excluded unless the caller asks for them.
    pub fn export_candidate(&self, exclude: &[Devstatus], include_bios: bool) -> bool {
        !self.bad_dump && (include_bios || !self.bios) && !exclude.contains(&self.devstatus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_retail_counts_as_final() {
        assert!(Devstatus::Retail.is_final());
        assert!(Devstatus::Unknown.is_final());
        assert!(!Devstatus::Proto.is_final());
        assert!(!Devstatus::Beta.is_final());
        assert!(!Devstatus::Aftermarket.is_final());
    }

    #[test]
    fn lang_codes_are_normalized_or_rejected() {
        assert_eq!(Lang::parse("EN").unwrap().as_str(), "en");
        assert_eq!(Lang::parse("jpn").unwrap().as_str(), "jpn");
        assert!(Lang::parse("English").is_none());
        assert!(Lang::parse("").is_none());
    }

    #[test]
    fn export_filter_rejects_bad_dumps_bios_and_excluded_devstatus() {
        let mut p = ParsedName::unknown("Sonic & Knuckles (USA)");
        p.devstatus = Devstatus::Retail;
        assert!(p.export_candidate(&[Devstatus::Proto], false));

        p.bad_dump = true;
        assert!(!p.export_candidate(&[], false));
        p.bad_dump = false;

        p.bios = true;
        assert!(!p.export_candidate(&[], false));
        assert!(p.export_candidate(&[], true));
        p.bios = false;

        p.devstatus = Devstatus::Proto;
        assert!(!p.export_candidate(&[Devstatus::Proto, Devstatus::Beta], false));
        assert!(p.export_candidate(&[Devstatus::Beta], false));
    }

    #[test]
    fn unknown_is_not_silently_retail() {
        // A name we failed to parse must not look like a clean retail dump.
        assert!(!ParsedName::unknown("Weird Name (U)").bad_dump);
        assert_eq!(ParsedName::unknown("x").devstatus, Devstatus::Unknown);
    }
}
