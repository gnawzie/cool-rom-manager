//! DAT format sniffing.
//!
//! Reads the whole file into memory (a 62k-entry Redump DAT is ~50 MB of XML,
//! so this is affordable; streaming arrives with `crm-store`'s DAT cache if it
//! ever matters) and classifies by content, not by extension — DAT files in the
//! wild are named `.dat`, `.xml`, `.txt` or nothing at all.

use std::io::Read;

use crm_core::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    LogiqxXml,
    CmproText,
    /// libretro-database `.rdb` (binary, MessagePack entries).
    Rdb,
    Unknown,
}

impl Format {
    pub fn of(bytes: &[u8]) -> Format {
        // Binary format: magic first, no preamble.
        if bytes.starts_with(b"RARCHDB\0") {
            return Format::Rdb;
        }
        let head = skip_preamble(bytes);
        if head.starts_with(b"<") {
            return if contains(bytes, b"<datafile") {
                Format::LogiqxXml
            } else {
                Format::Unknown
            };
        }
        // CLRMamePro text: the header block is the first thing in the file.
        if contains(bytes, b"clrmamepro") || contains(bytes, b"game") {
            return Format::CmproText;
        }
        Format::Unknown
    }
}

/// Skip BOM, whitespace, XML prolog/DOCTYPE and comments.
fn skip_preamble(bytes: &[u8]) -> &[u8] {
    let mut i = 0;
    loop {
        while i < bytes.len()
            && (bytes[i].is_ascii_whitespace()
                || bytes[i] == 0xEF && bytes[i..].starts_with(&[0xEF, 0xBB, 0xBF]))
        {
            if bytes[i..].starts_with(&[0xEF, 0xBB, 0xBF]) {
                i += 3;
            } else {
                i += 1;
            }
        }
        if bytes[i..].starts_with(b"<?") {
            match find(bytes, i, b"?>") {
                Some(end) => i = end + 2,
                None => break,
            }
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            match find(bytes, i, b"-->") {
                Some(end) => i = end + 3,
                None => break,
            }
            continue;
        }
        break;
    }
    &bytes[i.min(bytes.len())..]
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    find(haystack, 0, needle).is_some()
}

fn find(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() || needle.len() > haystack.len() {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

/// Read a DAT into memory, wrapping I/O failures as [`Error::Dat`].
pub fn read_all<R: Read>(mut r: R) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    r.read_to_end(&mut buf).map_err(|e| Error::Dat {
        path: None,
        reason: format!("read failed: {e}"),
    })?;
    if buf.is_empty() {
        return Err(Error::Dat {
            path: None,
            reason: "file is empty".into(),
        });
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_by_content() {
        assert_eq!(
            Format::of(b"<?xml version=\"1.0\"?>\n<datafile></datafile>"),
            Format::LogiqxXml
        );
        assert_eq!(Format::of(b"\xEF\xBB\xBF<datafile/>"), Format::LogiqxXml);
        assert_eq!(
            Format::of(b"<!-- comment -->\n<datafile/>"),
            Format::LogiqxXml
        );
        assert_eq!(Format::of(b"game (\n\tname \"x\"\n)\n"), Format::CmproText);
        assert_eq!(
            Format::of(b"clrmamepro (\n name \"x\"\n)\n"),
            Format::CmproText
        );
        assert_eq!(Format::of(b"RARCHDB\0\0\0\0\0\0\0\0\x80"), Format::Rdb);
        assert_eq!(Format::of(b"hello world\n"), Format::Unknown);
        assert_eq!(Format::of(b"<html><body/></html>"), Format::Unknown);
        assert_eq!(Format::of(b""), Format::Unknown);
    }

    #[test]
    fn preamble_skipping_stops_at_content() {
        assert!(skip_preamble(b"  \n<?xml?>\n<!--c--><datafile").starts_with(b"<datafile"));
        assert!(skip_preamble(b"\xEF\xBB\xBF<datafile").starts_with(b"<datafile"));
        // Unterminated comment: bail out rather than eat the file.
        assert_eq!(skip_preamble(b"<!-- unterminated"), b"<!-- unterminated");
    }

    #[test]
    fn empty_input_is_an_error() {
        assert!(read_all(&[][..]).is_err());
        assert_eq!(read_all(&b"game ()"[..]).unwrap(), b"game ()");
    }
}
