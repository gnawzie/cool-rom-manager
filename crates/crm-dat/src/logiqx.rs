//! Logiqx XML DAT parser (`<datafile><header/><game><rom/></game>`).
//!
//! Groups that use it: No-Intro (official P/C), Redump, TOSEC, GoodTools
//! (OpenGood), plus several mirrors. Streaming pull-parse, so a 50 MB Redump DAT
//! never needs more than one release in memory at a time.

use crm_core::dat::{Component, ComponentRole, Dat, DatGroup, DatSet, Release, ReleaseId};
use crm_core::Error;

use crate::fields;

pub fn parse_logiqx<R: std::io::Read>(r: R, group: DatGroup) -> Result<Dat, Error> {
    let bytes = crate::sniff::read_all(r)?;
    let mut reader = quick_xml::Reader::from_reader(bytes.as_slice());

    let mut set = DatSet::unknown(group);
    let mut releases: Vec<Release> = Vec::new();

    let mut in_header = false;
    let mut current: Option<PendingRelease> = None;
    // Text-bearing elements we care about, and where they land.
    let mut text_target: Option<TextTarget> = None;

    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(e)) => {
                let name = e.name().as_ref().to_vec();
                let name = String::from_utf8_lossy(&name).into_owned();
                match name.as_str() {
                    "header" => in_header = true,
                    "game" | "machine" | "software" => {
                        let attrs = attr_map(&e);
                        current = Some(PendingRelease::new(&attrs));
                    }
                    "rom" if current.is_some() => {
                        let attrs = attr_map(&e);
                        if let Some(p) = current.as_mut() {
                            p.push_component(&attrs);
                        }
                    }
                    "name" if in_header => text_target = Some(TextTarget::SetName),
                    "description" if in_header => text_target = Some(TextTarget::SetDescription),
                    "version" if in_header => text_target = Some(TextTarget::SetVersion),
                    "author" if in_header => text_target = Some(TextTarget::SetAuthor),
                    "homepage" if in_header => text_target = Some(TextTarget::SetHomepage),
                    "comment" if in_header => text_target = Some(TextTarget::SetComment),
                    "description" if current.is_some() => {
                        text_target = Some(TextTarget::RelDescription)
                    }
                    "comment" if current.is_some() => text_target = Some(TextTarget::RelComment),
                    // <release> (Redump multi-region), <year>, <publisher>, …:
                    // recognized and ignored, never fatal (FR-DAT-4).
                    _ => {}
                }
            }
            // `<rom ... />` (the overwhelmingly common form in No-Intro DATs)
            // arrives as Empty, not Start.
            Ok(quick_xml::events::Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "rom" {
                    if let Some(p) = current.as_mut() {
                        p.push_component(&attr_map(&e));
                    }
                }
            }
            Ok(quick_xml::events::Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match name.as_str() {
                    "header" => in_header = false,
                    "game" | "machine" | "software" => {
                        if let Some(p) = current.take() {
                            releases.push(p.into_release(releases.len() as u32));
                        }
                    }
                    // Anything else closes a text-bearing element (or something we
                    // ignore); either way a pending text target is spent.
                    _ => text_target = None,
                }
            }
            Ok(quick_xml::events::Event::Text(t)) => {
                // Inter-element whitespace arrives as Text events too, so only
                // consume the target once we actually have content.
                if text_target.is_some() {
                    let text = unescaped(t.as_ref());
                    let text = text.trim().to_string();
                    if !text.is_empty() {
                        let target = text_target.take().unwrap();
                        apply_text(&mut set, &mut current, target, text);
                    }
                }
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(Error::Dat {
                    path: None,
                    reason: format!("XML parse error at byte {}: {e}", reader.buffer_position()),
                });
            }
        }
    }

    if releases.is_empty() {
        return Err(Error::DatInvalid {
            path: None,
            reason: "no <game>/<machine>/<software> entries found".into(),
        });
    }

    Ok(Dat { set, releases })
}

enum TextTarget {
    SetName,
    SetDescription,
    SetVersion,
    SetAuthor,
    SetHomepage,
    SetComment,
    RelDescription,
    RelComment,
}

fn apply_text(
    set: &mut DatSet,
    current: &mut Option<PendingRelease>,
    target: TextTarget,
    text: String,
) {
    match target {
        TextTarget::SetName => set.name = text,
        TextTarget::SetDescription => set.description = Some(text),
        TextTarget::SetVersion => set.version = Some(text),
        TextTarget::SetAuthor => set.author = Some(text),
        TextTarget::SetHomepage => set.homepage = Some(text),
        TextTarget::SetComment => set.comment = Some(text),
        TextTarget::RelDescription => {
            if let Some(p) = current.as_mut() {
                p.description = Some(text);
            }
        }
        TextTarget::RelComment => {
            if let Some(p) = current.as_mut() {
                p.comment = Some(text);
            }
        }
    }
}

struct PendingRelease {
    name: String,
    description: Option<String>,
    parent_name: Option<String>,
    comment: Option<String>,
    pending: Vec<PendingComponent>,
}

/// A `<rom>` before its role is decided: roles depend on how many components the
/// release has, which is only known once the whole `<game>` has been read.
struct PendingComponent {
    name: String,
    declared_type: Option<String>,
    size: Option<u64>,
    crc32: Option<u32>,
    md5: Option<String>,
    sha1: Option<String>,
    merged: Option<bool>,
}

impl PendingComponent {
    fn into_component(self, total: usize) -> Component {
        Component {
            name: self.name.clone(),
            role: role_from_attrs(self.declared_type.as_deref(), &self.name, total),
            size: self.size,
            crc32: self.crc32,
            md5: self.md5,
            sha1: self.sha1,
            // No-Intro header info comes from the header XMLs, not from this DAT
            // (FR-DAT-7); crm-identify fills it in later.
            header: None,
            merged: self.merged,
        }
    }
}

impl PendingRelease {
    fn new(a: &AttrMap) -> PendingRelease {
        PendingRelease {
            // Logiqx always names the entry; a nameless game would be unmatchable
            // and unreportable, so `into_release` falls back to its description.
            name: a.get("name").cloned().unwrap_or_default(),
            description: a.get("description").cloned(),
            parent_name: a.get("cloneof").or_else(|| a.get("romof")).cloned(),
            comment: None,
            pending: Vec::new(),
            // NOTE: Logiqx `isbios="true"` is deliberately not stored yet —
            // BIOS-ness belongs to `ParsedName.bios`, which the naming pass
            // (next milestone) fills in. Storing it here would create two
            // sources of truth.
        }
    }

    fn push_component(&mut self, attrs: &AttrMap) {
        self.pending.push(PendingComponent {
            name: attrs.get("name").cloned().unwrap_or_default(),
            declared_type: attrs.get("type").cloned(),
            size: attrs.get("size").and_then(|s| fields::size(s)),
            crc32: attrs.get("crc").and_then(|s| fields::crc(s)),
            md5: attrs.get("md5").and_then(|s| fields::hash(s)),
            sha1: attrs.get("sha1").and_then(|s| fields::hash(s)),
            merged: fields::flag(attrs.get("merge").unwrap_or(&String::new())),
        });
        // `status="nodump"` and friends carry no hashes; the entry stays in the
        // DAT and is reported as unhashable rather than vanishing.
    }

    fn into_release(self, id: u32) -> Release {
        Release {
            id: ReleaseId(id),
            name: if self.name.is_empty() {
                self.description.clone().unwrap_or_default()
            } else {
                self.name
            },
            parsed: None,
            components: {
                let total = self.pending.len();
                self.pending
                    .into_iter()
                    .map(|c| c.into_component(total))
                    .collect()
            },
            parent_name: self.parent_name,
            comment: self.comment.or(self.description),
        }
    }
}

type AttrMap = std::collections::HashMap<String, String>;

fn attr_map(e: &quick_xml::events::BytesStart<'_>) -> AttrMap {
    let mut out = AttrMap::new();
    for attr in e.attributes().flatten() {
        // Attribute *keys* are never escaped, values routinely are.
        let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
        let value = unescaped(&attr.value);
        out.insert(key, value);
    }
    out
}

/// Decode XML character references.
///
/// quick-xml deliberately hands back raw text and attribute values, so without
/// this every `&` in a DAT becomes `&amp;`: release names, descriptions and
/// export file names would all be wrong, and nothing would match by name.
/// A malformed reference is *data*, not a parse failure, so it is kept verbatim.
fn unescaped(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    match quick_xml::escape::unescape(&text) {
        Ok(decoded) => decoded.into_owned(),
        Err(_) => text.into_owned(),
    }
}

/// Role of one component of a release with `total` components.
///
/// A declared `<rom type="...">` (Redump) always wins. Otherwise name inference
/// is trusted only for *sets*: a release with a single file is a ROM whatever
/// its name looks like, which keeps cartridges like "Stellar Track" and
/// "Track and Field" matchable instead of silently unindexed.
fn role_from_attrs(declared_type: Option<&str>, name: &str, total: usize) -> ComponentRole {
    match declared_type {
        Some("CueSheet") | Some("CUE") => ComponentRole::Cue,
        Some("Track") => ComponentRole::Track,
        Some("SubChannel") | Some("Sub") => ComponentRole::Sub,
        Some("Key") => ComponentRole::Key,
        _ if total <= 1 => fields::sole_role(),
        _ => fields::role(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_core::dat::HashIndex;

    #[test]
    fn character_references_are_decoded_in_names_and_text() {
        // quick-xml returns raw text; a DAT full of `&amp;` must not reach the
        // naming pass or the export file names.
        let xml = r#"<?xml version="1.0"?>
<datafile>
  <header>
    <name>A &amp; B Collection &lt;2024&gt;</name>
    <description>Simon &amp; Garfunkel &quot;Vol. 1&quot; &#8212; live</description>
  </header>
  <game name="Probotector II (Europe) &amp; more">
    <description>Escaped &lt;description&gt; with a stray &amp;</description>
    <rom name="Chip 'n' Dale &amp; Critical Advantage (USA).sfc" size="1024" crc="00000001"/>
  </game>
</datafile>
"#;
        let dat = parse_logiqx(xml.as_bytes(), DatGroup::NoIntro).unwrap();
        assert_eq!(dat.set.name, "A & B Collection <2024>");
        assert_eq!(
            dat.set.description.as_deref(),
            Some("Simon & Garfunkel \"Vol. 1\" \u{2014} live")
        );
        assert_eq!(dat.releases[0].name, "Probotector II (Europe) & more");
        assert_eq!(
            dat.releases[0].comment.as_deref(),
            Some("Escaped <description> with a stray &")
        );
        assert_eq!(
            dat.releases[0].components[0].name,
            "Chip 'n' Dale & Critical Advantage (USA).sfc"
        );
    }

    #[test]
    fn a_malformed_reference_is_kept_verbatim_not_fatal() {
        let xml = r#"<?xml version="1.0"?>
<datafile>
  <header><name>Broken &amp#39; entity</name></header>
  <game name="Game (USA)"><rom name="g.sfc" size="1" crc="00000001"/></game>
</datafile>
"#;
        let dat = parse_logiqx(xml.as_bytes(), DatGroup::NoIntro).unwrap();
        assert_eq!(dat.set.name, "Broken &amp#39; entity");
    }

    #[test]
    fn role_prefers_declared_type_over_extension() {
        // Declared type wins over everything.
        assert_eq!(
            role_from_attrs(Some("Track"), "Disc 1.bin", 1),
            ComponentRole::Track
        );
        assert_eq!(
            role_from_attrs(Some("CueSheet"), "Disc 1.cue", 3),
            ComponentRole::Cue
        );
        // A lone file is Data, whatever its name suggests (real 2600 DAT games).
        assert_eq!(
            role_from_attrs(None, "Stellar Track (USA).a26", 1),
            ComponentRole::Data
        );
        // Inside a set, names decide.
        assert_eq!(
            role_from_attrs(None, "Foo (Track 01).bin", 3),
            ComponentRole::Track
        );
        assert_eq!(role_from_attrs(None, "Foo.cue", 3), ComponentRole::Cue);
    }

    #[test]
    fn machine_and_software_tags_count_as_games() {
        let xml = b"<datafile><machine name=\"m\"><rom name=\"a.zip\"/></machine>\
                    <software name=\"s\"><rom name=\"b.zip\"/></software></datafile>";
        let dat = parse_logiqx(&xml[..], DatGroup::Tosec).unwrap();
        assert_eq!(dat.releases.len(), 2);
        assert_eq!(dat.releases[1].name, "s");
    }

    #[test]
    fn dat_with_no_games_is_invalid() {
        let err = parse_logiqx(
            b"<datafile><header><name>x</name></header></datafile>".as_slice(),
            DatGroup::Redump,
        )
        .unwrap_err();
        assert!(err.to_string().contains("no <game>"), "{err}");
    }

    #[test]
    fn broken_xml_is_reported_with_a_position() {
        let err = parse_logiqx(
            b"<datafile><game name=\"x\"><rom/></datafile>".as_slice(),
            DatGroup::Redump,
        )
        .unwrap_err();
        assert!(err.to_string().contains("byte"), "{err}");
    }

    #[test]
    fn parsed_dat_feeds_the_hash_index() {
        // End-to-end for this crate: parse -> index -> lookup, the shape the
        // matching stage will use.
        let xml = br#"<datafile><header><name>Test</name></header>
<game name="Game A (USA)"><rom name="a.bin" size="4" crc="00000001" sha1="1111111111111111111111111111111111111111"/></game>
<game name="Game B (Japan)" cloneof="Game A (USA)"><rom name="b.bin" size="4" crc="00000002" sha1="2222222222222222222222222222222222222222"/></game>
</datafile>"#;
        let dat = parse_logiqx(&xml[..], DatGroup::NoIntro).unwrap();
        let idx = HashIndex::build(&dat);
        let hit = idx
            .lookup(
                Some("2222222222222222222222222222222222222222"),
                None,
                None,
                None,
            )
            .unwrap();
        assert_eq!(dat.release(hit.releases[0]).unwrap().name, "Game B (Japan)");
        assert_eq!(dat.parent_links().len(), 1);
    }
}
