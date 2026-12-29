//! Field parsing shared by both DAT formats: hash/size/crc coercion and
//! component-role inference.
//!
//! DATs are sloppy about types: an absent hash may be missing *or* the empty
//! string, sizes may be absent for `nodump` entries, and a multi-file release's
//! roles are implied by filename extension. Coercions here are deliberately
//! forgiving on *presence* and strict on *value*: a malformed hash is dropped
//! (and the component then simply is not indexable by that algorithm), because
//! keeping a wrong value would create phantom matches.

use crm_core::dat::ComponentRole;

/// CRC-32 as 1..8 hex digits. `0x`-prefixed and `_`/space-separated forms are
/// accepted; anything non-hex is `None`.
pub fn crc(raw: &str) -> Option<u32> {
    let s = clean(raw)?;
    if s.len() > 8 {
        return None;
    }
    u32::from_str_radix(&s, 16).ok()
}

/// md5 (32 hex) or sha1 (40 hex), normalized to lowercase, or `None`.
pub fn hash(raw: &str) -> Option<String> {
    let s = clean(raw)?;
    if (s.len() == 32 || s.len() == 40) && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(s.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn size(raw: &str) -> Option<u64> {
    clean(raw).and_then(|s| s.parse().ok())
}

/// `true`/`yes`/`1` → true; `false`/`no`/`0` → false; empty/absent → `None`.
pub fn flag(raw: &str) -> Option<bool> {
    match clean(raw).as_deref() {
        None => None,
        Some("") => None,
        Some("true") | Some("yes") | Some("1") => Some(true),
        Some("false") | Some("no") | Some("0") => Some(false),
        Some(_) => None,
    }
}

/// Non-empty after trimming, and never the empty string.
fn clean(raw: &str) -> Option<String> {
    let s = raw.trim().replace(['_', ' '], "");
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(&s)
        .to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Role of a component, inferred from its name when the DAT does not say.
///
/// Cartridge DATs are all [`ComponentRole::Data`]. Disc sets are grouped by
/// role because they are moved and converted as units (docs/02): the cue sheet
/// is not interchangeable with a track image.
pub fn role(file_name: &str) -> ComponentRole {
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "cue" => ComponentRole::Cue,
        "gdi" => ComponentRole::Gdi,
        "ccd" => ComponentRole::Data, // CCD is a cue-sheet equivalent; treated as primary
        "sub" | "sbi" | "wav" => ComponentRole::Sub,
        "key" | "cdikey" => ComponentRole::Key,
        // Anything whose name marks it as a numbered track part.
        _ if is_track_name(file_name) => ComponentRole::Track,
        _ => ComponentRole::Data,
    }
}

/// `foo (track 01).bin`, `foo-track03.bin`, `foo.t02` — Redump/TOSEC track
/// naming, i.e. the word followed by a number.
///
/// The digits are load-bearing: real cartridge DATs contain games literally
/// named "Stellar Track" and "Track and Field", and classifying those as tracks
/// silently removes them from the hash index (found against the libretro 2600
/// DAT — see tests below).
fn is_track_name(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let stem = lower.rsplit_once('.').map(|(s, _)| s).unwrap_or(&lower);
    // "track", then optional separators (Redump writes "(Track 01)"), then a digit.
    let mut from = 0;
    while let Some(at) = stem[from..].find("track") {
        let at = from + at + "track".len();
        let mut rest = stem[at..].chars().peekable();
        while rest
            .peek()
            .is_some_and(|c| matches!(c, ' ' | '_' | '-' | '.'))
        {
            rest.next();
        }
        if rest.next().is_some_and(|c| c.is_ascii_digit()) {
            return true;
        }
        from = at;
    }
    false
}

/// Role for a release that has exactly one component.
///
/// A lone file is a ROM whatever its name suggests: extension- and
/// name-based inference only makes sense when several files travel together.
pub fn sole_role() -> ComponentRole {
    ComponentRole::Data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_values_are_parsed_or_dropped() {
        assert_eq!(crc("12345678"), Some(0x1234_5678));
        assert_eq!(crc("0"), Some(0));
        assert_eq!(crc("  0000ABCD "), Some(0xabcd));
        assert_eq!(crc(""), None);
        assert_eq!(crc("notahash"), None);
        assert_eq!(crc("123456789"), None); // wider than u32: refuse, do not truncate
    }

    #[test]
    fn hashes_must_have_the_right_width() {
        let h = "A".repeat(32);
        assert_eq!(hash(&h).unwrap(), h.to_lowercase());
        assert_eq!(hash(&"b".repeat(40)).unwrap().len(), 40);
        assert_eq!(hash(""), None);
        assert_eq!(hash(&"z".repeat(40)), None);
        assert_eq!(hash(&"g".repeat(40)), None); // right width, not hex
        assert_eq!(hash("deadbeef"), None); // too short for either algorithm
    }

    #[test]
    fn sizes_and_flags() {
        assert_eq!(size("1048576"), Some(1_048_576));
        assert_eq!(size(""), None);
        assert_eq!(size("big"), None);
        assert_eq!(flag(""), None);
        assert_eq!(flag("yes"), Some(true));
        assert_eq!(flag("no"), Some(false));
        assert_eq!(flag("maybe"), None);
    }

    #[test]
    fn roles_come_from_names() {
        assert_eq!(role("Super Metroid (USA).sfc"), ComponentRole::Data);
        assert_eq!(role("Disc 1.cue"), ComponentRole::Cue);
        assert_eq!(role("game.gdi"), ComponentRole::Gdi);
        assert_eq!(role("game.CCD"), ComponentRole::Data);
        assert_eq!(role("game.sub"), ComponentRole::Sub);
        assert_eq!(role("game.track 03.bin"), ComponentRole::Track);
        assert_eq!(role("game (track 2).bin"), ComponentRole::Track);
        assert_eq!(role("game.key"), ComponentRole::Key);
        // A name we cannot classify defaults to Data: dropping a ROM because its
        // extension is unfamiliar would make whole systems unmatchable.
        assert_eq!(role("weird.romext"), ComponentRole::Data);
    }
}
