//! DAT loaders: the two on-disk formats that cover everything we meet in the
//! wild (docs/03-dat-ecosystem.md), both collapsing into [`crm_core::dat::Dat`].
//!
//! * **Logiqx XML** — `<datafile><header>…<game><rom/></game>` — No-Intro
//!   official (P/C), OpenGood, Redump, TOSEC.
//! * **CLRMamePro text** — `clrmamepro ( … )` / `game ( … rom ( … ) )` —
//!   libretro-database mirrors.
//! * **`.rdb`** — the binary libretro-database format (MessagePack entries,
//!   raw-byte hashes), as installed by distro packages.
//!
//! Parsing rules learned from real files (poc/README.md §"Parser gotchas"), all
//! of which have a test in this crate:
//!
//! * parentheses occur *inside* quoted names (`rom ( name "Foo (Rev A).bin" …`)
//!   — so this is a tokenizer + recursive-descent parse, never a regex;
//! * hashes appear as `crc`/`md5`/`sha1` and may be absent (`<rom status="nodump">`);
//! * parent links are `cloneof` (Logiqx) or `romof` (CLRMamePro), by name;
//! * `<software>` / `<machine>` are synonyms of `<game>` depending on group;
//! * unknown attributes and elements are ignored, never fatal (FR-DAT-4: a DAT
//!   update must not break the tool).

pub mod cmpro;
pub mod fields;
pub mod logiqx;
pub mod naming;
pub mod rdb;
pub mod sniff;

pub use cmpro::parse_cmpro;
pub use logiqx::parse_logiqx;
pub use naming::{annotate, parse as parse_name};
pub use rdb::parse_rdb;

use crm_core::Result;

/// Parse a DAT from a byte stream, choosing the format by content.
///
/// `group` is declared by the caller (config), not guessed: guessing wrong
/// silently changes naming and tiering behaviour, which is worse than failing.
pub fn load<R: std::io::Read>(r: R, group: crm_core::dat::DatGroup) -> Result<crm_core::dat::Dat> {
    let bytes = sniff::read_all(r)?;
    match sniff::Format::of(&bytes) {
        sniff::Format::LogiqxXml => logiqx::parse_logiqx(bytes.as_slice(), group),
        sniff::Format::CmproText => cmpro::parse_cmpro(bytes.as_slice(), group),
        sniff::Format::Rdb => rdb::parse_rdb(bytes.as_slice(), group),
        sniff::Format::Unknown => Err(crm_core::Error::Dat {
            path: None,
            reason: "unrecognized DAT format (expected Logiqx XML, CLRMamePro text or .rdb)".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use crm_core::dat::DatGroup;

    use crate::{cmpro::parse_cmpro, load, logiqx::parse_logiqx, rdb::parse_rdb};

    /// A No-Intro-style P/C DAT: parent + clone, a known-bad dump, a nodump
    /// entry, and a name containing parentheses.
    const PC_XML: &str = r#"<?xml version="1.0"?>
<datafile>
  <header>
    <name>Nintendo - Super Nintendo Entertainment System</name>
    <description>Full No-Intro collection</description>
    <version>20240317-070131</version>
    <author>No-Intro</author>
    <homepage>https://no-intro.org/</homepage>
  </header>
  <game name="Super Metroid (USA, Europe)">
    <description>Super Metroid (USA, Europe)</description>
    <comment>Some comment</comment>
    <rom name="Super Metroid (USA, Europe).sfc" size="1048576" crc="12345678" md5="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" sha1="1111111111111111111111111111111111111111"/>
  </game>
  <game name="Super Metroid (Japan)" cloneof="Super Metroid (USA, Europe)">
    <rom name="Super Metroid (Japan).sfc" size="1048576" crc="12345678" md5="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" sha1="2222222222222222222222222222222222222222"/>
  </game>
  <game name="Zelda, The - A Link to the Past (USA) [b]">
    <rom name="A Link to the Past (USA) [b].sfc" size="1048576" crc="deadbeef" md5="" sha1=""/>
  </game>
  <game name="Unreleased SNES Game">
    <rom name="unknown.sfc" status="nodump"/>
  </game>
  <game name="Tourpa (USA) (v1.1) (Unl)">
    <rom name="Tourpa (USA) (v1.1) (Unl).sfc" size="524288" crc="00000001" sha1="3333333333333333333333333333333333333333"/>
  </game>
</datafile>
"#;

    /// The same content in CLRMamePro text, including the tricky cases.
    const CMPRO_TEXT: &str = r#"clrmamepro (
	name "Nintendo - Atari - 2600"
	description "Nintendo - Atari - 2600"
	version "2026.11.14"
	author "Libretro"
)

game (
	name "Adventure (1977) (Atari)"
	rom ( name "Adventure (1977) (Atari).a26" size 4096 crc 00000001 md5 44444444444444444444444444444444 sha1 4444444444444444444444444444444444444444 )
)

game (
	name "Pitfall! - The Jungle Hunter (1982) (Atari)"
	rom ( name "Pitfall! (1982) (Atari).a26" size 2048 crc a0000002 sha1 5555555555555555555555555555555555555555 )
)

game (
	name "Game With (Parens) In Name"
	rom ( name "Weird (Parens) [b1].a26" size 2048 crc a0000003 )
	rom ( name "Weird (Parens) disc 2.a26" size 2048 crc a0000004 )
)
"#;

    #[test]
    fn parses_logiqx_pc_dat() {
        let dat = parse_logiqx(PC_XML.as_bytes(), DatGroup::NoIntro).unwrap();
        assert_eq!(
            dat.set.name,
            "Nintendo - Super Nintendo Entertainment System"
        );
        assert_eq!(dat.set.version.as_deref(), Some("20240317-070131"));
        assert_eq!(dat.releases.len(), 5);

        let clone = &dat.releases[1];
        assert_eq!(
            clone.parent_name.as_deref(),
            Some("Super Metroid (USA, Europe)")
        );
        assert_eq!(
            dat.parent_links(),
            vec![(crm_core::dat::ReleaseId(1), crm_core::dat::ReleaseId(0))]
        );

        // Empty-string hashes are "absent", not "" keys.
        let bad = &dat.releases[2];
        assert_eq!(bad.components[0].md5, None);
        assert_eq!(bad.components[0].sha1, None);
        assert_eq!(bad.components[0].crc32, Some(0xdead_beef));

        // nodump: no hashes, still present and reported.
        assert_eq!(dat.unhashable_count(), 1);

        assert_eq!(
            dat.releases[4].components[0].name,
            "Tourpa (USA) (v1.1) (Unl).sfc"
        );
    }

    #[test]
    fn parses_cmpro_text() {
        let dat = parse_cmpro(CMPRO_TEXT.as_bytes(), DatGroup::Libretro).unwrap();
        assert_eq!(dat.set.name, "Nintendo - Atari - 2600");
        assert_eq!(dat.releases.len(), 3);
        assert_eq!(dat.releases[0].components[0].crc32, Some(1));
        assert_eq!(
            dat.releases[0].components[0].sha1.as_deref(),
            Some("4444444444444444444444444444444444444444")
        );

        // Multi-component release keeps both components and both roles' order.
        let multi = &dat.releases[2];
        assert_eq!(multi.components.len(), 2);
        assert!(multi.is_multifile());
        assert_eq!(multi.components[1].name, "Weird (Parens) disc 2.a26");
    }

    #[test]
    fn sniff_picks_the_right_parser() {
        let xml = load(PC_XML.as_bytes(), DatGroup::NoIntro).unwrap();
        assert_eq!(xml.set.group, DatGroup::NoIntro);
        let txt = load(CMPRO_TEXT.as_bytes(), DatGroup::Libretro).unwrap();
        assert_eq!(txt.set.group, DatGroup::Libretro);
    }

    #[test]
    fn sniff_picks_rdb() {
        // Built by rdb's own tests would be circular; a bare header with an
        // empty map entry is enough to prove the dispatch.
        let mut bytes = b"RARCHDB\0".to_vec();
        bytes.extend_from_slice(&[0; 8]);
        bytes.push(0x80); // empty map
        let dat = parse_rdb(&bytes, DatGroup::Libretro).unwrap();
        assert!(dat.releases.is_empty());
        assert_eq!(
            load(bytes.as_slice(), DatGroup::Libretro)
                .unwrap()
                .set
                .group,
            DatGroup::Libretro
        );
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        let err = load(
            b"this is not a dat at all\n".as_slice(),
            DatGroup::Custom("x".into()),
        )
        .unwrap_err();
        assert!(err.to_string().contains("unrecognized"), "{err}");
    }
}
