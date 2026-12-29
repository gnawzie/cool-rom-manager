//! libretro-database `.rdb` parser.
//!
//! `.rdb` files are the binary form of the libretro-database (the format
//! RetroArch loads natively). Layout, reverse-engineered from the installed
//! files and confirmed against several systems:
//!
//! ```text
//! file   := "RARCHDB\0" <8 header bytes> entry* [nil]
//! entry  := MessagePack map with string keys
//! ```
//!
//! Entries are consecutive MessagePack objects starting at offset 16; a
//! single trailing `0xc0` (nil) terminator is tolerated. The fields we
//! consume are `name`, `rom_name`, `size`, and the hashes `crc` / `md5` /
//! `sha1` — the latter three as **raw bytes** (4 / 16 / 20), not hex.
//! Everything else (developer, publisher, region, genre, …) is metadata we
//! deliberately drop: it is display data, not identity. Unknown fields and
//! unknown MessagePack types are skipped, never fatal (FR-DAT-4).

use crm_core::dat::{Component, ComponentRole, Dat, DatGroup, DatSet, Release, ReleaseId};
use crm_core::{Error, Result};

const MAGIC: &[u8] = b"RARCHDB\0";
const HEADER_LEN: usize = 16;

/// Parse a `.rdb` DAT into the canonical [`Dat`] model.
pub fn parse_rdb(bytes: &[u8], group: DatGroup) -> Result<Dat> {
    if !bytes.starts_with(MAGIC) {
        return Err(Error::Dat {
            path: None,
            reason: "not an .rdb file (missing RARCHDB magic)".into(),
        });
    }
    let set = DatSet::unknown(group);
    let mut releases = Vec::new();
    let mut pos = HEADER_LEN.min(bytes.len());
    while pos < bytes.len() {
        // A nil separates the last entry from the trailing `count` footer
        // map (and terminates some files); skip bare nils, never entries.
        if bytes[pos] == 0xC0 {
            pos += 1;
            continue;
        }
        let (value, next) = decode(bytes, pos)?;
        pos = next;
        if let Value::Map(fields) = value {
            if let Some(release) = entry_to_release(&fields, releases.len() as u32) {
                releases.push(release);
            }
        } else {
            return Err(Error::Dat {
                path: None,
                reason: format!("rdb entry at offset {pos} is not a map"),
            });
        }
    }
    if releases.is_empty() && pos < bytes.len() {
        return Err(Error::Dat {
            path: None,
            reason: "rdb file contains no entries".into(),
        });
    }
    Ok(Dat { set, releases })
}

fn entry_to_release(fields: &[(String, Value)], id: u32) -> Option<Release> {
    let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    let name = match get("name") {
        Some(Value::Str(s)) if !s.is_empty() => s.clone(),
        _ => return None,
    };
    let rom_name = match get("rom_name") {
        Some(Value::Str(s)) if !s.is_empty() => s.clone(),
        _ => name.clone(),
    };
    let role = if rom_name.to_ascii_lowercase().ends_with(".cue") {
        ComponentRole::Cue
    } else if rom_name.to_ascii_lowercase().ends_with(".gdi") {
        ComponentRole::Gdi
    } else {
        ComponentRole::Data
    };
    let size = match get("size") {
        Some(Value::Uint(n)) => Some(*n),
        Some(Value::Int(n)) if *n >= 0 => Some(*n as u64),
        _ => None,
    };
    let component = Component {
        name: rom_name,
        role,
        size,
        crc32: hash_bytes(get("crc"))
            .and_then(|b| (b.len() == 4).then(|| u32::from_le_bytes(b.try_into().unwrap()))),
        md5: hex_hash(get("md5"), 16),
        sha1: hex_hash(get("sha1"), 20),
        header: None,
        merged: None,
    };
    Some(Release {
        id: ReleaseId(id),
        name,
        parsed: None,
        components: vec![component],
        parent_name: None,
        comment: None,
    })
}

/// Raw-byte hash value, or a hex string if a generator wrote one instead.
fn hash_bytes(value: Option<&Value>) -> Option<Vec<u8>> {
    match value {
        Some(Value::Bytes(b)) => Some(b.clone()),
        Some(Value::Str(s)) => hex_decode(s),
        _ => None,
    }
}

/// Lowercase fixed-width hex for md5/sha1, `None` unless the digest has the
/// expected length — a short or odd hash is absent, not a key.
fn hex_hash(value: Option<&Value>, len: usize) -> Option<String> {
    hash_bytes(value).filter(|b| b.len() == len).map(|b| {
        let mut out = String::with_capacity(len * 2);
        for byte in b {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    })
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok())
        .collect()
}

// ---------------------------------------------------------------------------
// Minimal MessagePack decoder. Only the types `.rdb` files actually use are
// materialised; everything else decodes to `Value::Other` after skipping its
// payload, so a new metadata type added by libretro-database never breaks us.
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum Value {
    Str(String),
    Bytes(Vec<u8>),
    Uint(u64),
    Int(i64),
    Map(Vec<(String, Value)>),
    Other,
}

fn decode(bytes: &[u8], pos: usize) -> Result<(Value, usize)> {
    let &b = bytes.get(pos).ok_or_else(|| Error::Dat {
        path: None,
        reason: format!("unexpected end of rdb at offset {pos}"),
    })?;
    match b {
        0x00..=0x7F => Ok((Value::Uint(u64::from(b)), pos + 1)),
        0xE0..=0xFF => Ok((Value::Int(i64::from(b as i8)), pos + 1)),
        0xA0..=0xBF => {
            let len = usize::from(b & 0x1F);
            Ok((Value::Str(take_str(bytes, pos + 1, len)?), pos + 1 + len))
        }
        0xD9 => {
            let len = usize::from(*bytes.get(pos + 1).ok_or_truncated(pos)?);
            Ok((Value::Str(take_str(bytes, pos + 2, len)?), pos + 2 + len))
        }
        0xDA => {
            let len = take_u16(bytes, pos + 1)? as usize;
            Ok((Value::Str(take_str(bytes, pos + 3, len)?), pos + 3 + len))
        }
        0xDB => {
            let len = take_u32(bytes, pos + 1)? as usize;
            Ok((Value::Str(take_str(bytes, pos + 5, len)?), pos + 5 + len))
        }
        0x90..=0x9F => decode_seq(bytes, pos + 1, usize::from(b & 0x0F), false),
        0xDC => {
            let len = take_u16(bytes, pos + 1)? as usize;
            decode_seq(bytes, pos + 3, len, false)
        }
        0xDD => {
            let len = take_u32(bytes, pos + 1)? as usize;
            decode_seq(bytes, pos + 5, len, false)
        }
        0x80..=0x8F => decode_seq(bytes, pos + 1, usize::from(b & 0x0F), true),
        0xDE => {
            let len = take_u16(bytes, pos + 1)? as usize;
            decode_seq(bytes, pos + 3, len, true)
        }
        0xDF => {
            let len = take_u32(bytes, pos + 1)? as usize;
            decode_seq(bytes, pos + 5, len, true)
        }
        0xCC => Ok((
            Value::Uint(u64::from(*bytes.get(pos + 1).ok_or_truncated(pos)?)),
            pos + 2,
        )),
        0xCD => Ok((Value::Uint(u64::from(take_u16(bytes, pos + 1)?)), pos + 3)),
        0xCE => Ok((Value::Uint(u64::from(take_u32(bytes, pos + 1)?)), pos + 5)),
        0xCF => Ok((Value::Uint(take_u64(bytes, pos + 1)?), pos + 9)),
        0xD0 => Ok((
            Value::Int(i64::from(*bytes.get(pos + 1).ok_or_truncated(pos)? as i8)),
            pos + 2,
        )),
        0xD1 => Ok((Value::Int(i64::from(take_i16(bytes, pos + 1)?)), pos + 3)),
        0xD2 => Ok((Value::Int(i64::from(take_i32(bytes, pos + 1)?)), pos + 5)),
        0xD3 => Ok((Value::Int(take_i64(bytes, pos + 1)?), pos + 9)),
        0xCA | 0xCB => Ok((Value::Other, pos + if b == 0xCA { 5 } else { 9 })),
        0xC4 => {
            let len = usize::from(*bytes.get(pos + 1).ok_or_truncated(pos)?);
            Ok((
                Value::Bytes(take_bytes(bytes, pos + 2, len)?),
                pos + 2 + len,
            ))
        }
        0xC5 => {
            let len = take_u16(bytes, pos + 1)? as usize;
            Ok((
                Value::Bytes(take_bytes(bytes, pos + 3, len)?),
                pos + 3 + len,
            ))
        }
        0xC6 => {
            let len = take_u32(bytes, pos + 1)? as usize;
            Ok((
                Value::Bytes(take_bytes(bytes, pos + 5, len)?),
                pos + 5 + len,
            ))
        }
        0xC0 | 0xC2 | 0xC3 => Ok((Value::Other, pos + 1)),
        0xD4 => Ok((Value::Other, pos + 3)), // fixext 1: header + type + payload
        0xD5 => Ok((Value::Other, pos + 4)), // fixext 2
        0xD6 => Ok((Value::Other, pos + 6)), // fixext 4
        0xD7 => Ok((Value::Other, pos + 10)), // fixext 8
        0xD8 => Ok((Value::Other, pos + 18)), // fixext 16
        0xC7 => {
            let len = usize::from(*bytes.get(pos + 1).ok_or_truncated(pos)?);
            Ok((Value::Other, pos + 2 + len))
        }
        0xC8 => {
            let len = take_u16(bytes, pos + 1)? as usize;
            Ok((Value::Other, pos + 3 + len))
        }
        0xC9 => {
            let len = take_u32(bytes, pos + 1)? as usize;
            Ok((Value::Other, pos + 5 + len))
        }
        _ => Err(Error::Dat {
            path: None,
            reason: format!("invalid MessagePack byte {b:#04x} at offset {pos}"),
        }),
    }
}

/// Decode `len` items starting at `pos`; maps keep their (string) keys,
/// arrays and non-string-keyed maps collapse to `Other` — we only ever
/// consume top-level maps with string keys.
fn decode_seq(bytes: &[u8], mut pos: usize, len: usize, is_map: bool) -> Result<(Value, usize)> {
    if is_map {
        let mut fields = Vec::with_capacity(len);
        for _ in 0..len {
            let (key, next) = decode(bytes, pos)?;
            pos = next;
            let key = match key {
                Value::Str(s) => s,
                _ => {
                    return Err(Error::Dat {
                        path: None,
                        reason: "rdb map key is not a string".into(),
                    });
                }
            };
            let (value, next) = decode(bytes, pos)?;
            pos = next;
            fields.push((key, value));
        }
        Ok((Value::Map(fields), pos))
    } else {
        for _ in 0..len {
            let (_, next) = decode(bytes, pos)?;
            pos = next;
        }
        Ok((Value::Other, pos))
    }
}

fn take_str(bytes: &[u8], pos: usize, len: usize) -> Result<String> {
    String::from_utf8(take_bytes(bytes, pos, len)?).map_err(|e| Error::Dat {
        path: None,
        reason: format!("invalid UTF-8 in rdb string: {e}"),
    })
}

fn take_bytes(bytes: &[u8], pos: usize, len: usize) -> Result<Vec<u8>> {
    bytes
        .get(pos..pos + len)
        .map(Vec::from)
        .ok_or_else(|| Error::Dat {
            path: None,
            reason: format!("rdb value of {len} bytes overruns end at offset {pos}"),
        })
}

fn take_u16(bytes: &[u8], pos: usize) -> Result<u16> {
    bytes
        .get(pos..pos + 2)
        .map(|b| u16::from_be_bytes(b.try_into().unwrap()))
        .ok_or_else(|| truncated(pos))
}
fn take_u32(bytes: &[u8], pos: usize) -> Result<u32> {
    bytes
        .get(pos..pos + 4)
        .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
        .ok_or_else(|| truncated(pos))
}
fn take_u64(bytes: &[u8], pos: usize) -> Result<u64> {
    bytes
        .get(pos..pos + 8)
        .map(|b| u64::from_be_bytes(b.try_into().unwrap()))
        .ok_or_else(|| truncated(pos))
}
fn take_i16(bytes: &[u8], pos: usize) -> Result<i16> {
    bytes
        .get(pos..pos + 2)
        .map(|b| i16::from_be_bytes(b.try_into().unwrap()))
        .ok_or_else(|| truncated(pos))
}
fn take_i32(bytes: &[u8], pos: usize) -> Result<i32> {
    bytes
        .get(pos..pos + 4)
        .map(|b| i32::from_be_bytes(b.try_into().unwrap()))
        .ok_or_else(|| truncated(pos))
}
fn take_i64(bytes: &[u8], pos: usize) -> Result<i64> {
    bytes
        .get(pos..pos + 8)
        .map(|b| i64::from_be_bytes(b.try_into().unwrap()))
        .ok_or_else(|| truncated(pos))
}

fn truncated(pos: usize) -> Error {
    Error::Dat {
        path: None,
        reason: format!("unexpected end of rdb at offset {pos}"),
    }
}

trait Truncated<T> {
    fn ok_or_truncated(self, pos: usize) -> Result<T>;
}
impl<T> Truncated<T> for Option<T> {
    fn ok_or_truncated(self, pos: usize) -> Result<T> {
        self.ok_or_else(|| truncated(pos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crm_core::dat::DatGroup;

    // Tiny MessagePack encoder for fixtures: strings (fixstr/str8), raw
    // bytes (bin8), uints (fixint/uint16/uint32), and maps.
    fn enc_str(out: &mut Vec<u8>, s: &str) {
        let b = s.as_bytes();
        if b.len() < 32 {
            out.push(0xA0 | b.len() as u8);
        } else {
            out.push(0xD9);
            out.push(b.len() as u8);
        }
        out.extend_from_slice(b);
    }
    fn enc_bin(out: &mut Vec<u8>, b: &[u8]) {
        out.push(0xC4);
        out.push(b.len() as u8);
        out.extend_from_slice(b);
    }
    fn enc_uint(out: &mut Vec<u8>, n: u64) {
        if n < 0x80 {
            out.push(n as u8);
        } else if n <= u16::MAX as u64 {
            out.push(0xCD);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            out.push(0xCE);
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
    }
    fn enc_map(out: &mut Vec<u8>, fields: &[(&str, &[u8])]) {
        out.push(0x80 | fields.len() as u8);
        for (k, v) in fields {
            enc_str(out, k);
            out.extend_from_slice(v);
        }
    }
    fn str_val(s: &str) -> Vec<u8> {
        let mut v = Vec::new();
        enc_str(&mut v, s);
        v
    }
    fn bin_val(b: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        enc_bin(&mut v, b);
        v
    }
    fn uint_val(n: u64) -> Vec<u8> {
        let mut v = Vec::new();
        enc_uint(&mut v, n);
        v
    }

    fn fixture() -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&[0; 8]); // header padding (ignored)
                                        // Entry 1: full hash set as raw bytes + metadata we drop.
        let mut e1 = Vec::new();
        enc_map(
            &mut e1,
            &[
                ("name", &str_val("Adventure (USA)")),
                ("rom_name", &str_val("Adventure (USA).a26")),
                ("size", &uint_val(4096)),
                ("crc", &bin_val(&0x1234_5678u32.to_le_bytes())),
                ("md5", &bin_val(&[0xAA; 16])),
                ("sha1", &bin_val(&[0x11; 20])),
                ("region", &str_val("USA")),
                ("developer", &str_val("Atari")),
            ],
        );
        out.extend_from_slice(&e1);
        // Entry 2: no hashes at all, still reported.
        let mut e2 = Vec::new();
        enc_map(
            &mut e2,
            &[
                ("name", &str_val("Unreleased")),
                ("rom_name", &str_val("Unreleased.a26")),
            ],
        );
        out.extend_from_slice(&e2);
        out.push(0xC0); // trailing nil terminator
        out
    }

    #[test]
    fn parses_entries_and_raw_byte_hashes() {
        let dat = parse_rdb(&fixture(), DatGroup::Libretro).unwrap();
        assert_eq!(dat.releases.len(), 2);
        let first = &dat.releases[0];
        assert_eq!(first.name, "Adventure (USA)");
        let comp = &first.components[0];
        assert_eq!(comp.name, "Adventure (USA).a26");
        assert_eq!(comp.size, Some(4096));
        assert_eq!(comp.crc32, Some(0x1234_5678));
        assert_eq!(
            comp.md5.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(
            comp.sha1.as_deref(),
            Some("1111111111111111111111111111111111111111")
        );
        assert!(first.components[0].is_matchable());
        assert_eq!(dat.releases[1].components[0].crc32, None);
        assert_eq!(dat.unhashable_count(), 1);
    }

    #[test]
    fn rejects_non_rdb_and_truncated_input() {
        assert!(parse_rdb(b"clrmamepro (\n)", DatGroup::Libretro).is_err());
        let mut truncated = fixture();
        truncated.truncate(40);
        assert!(parse_rdb(&truncated, DatGroup::Libretro).is_err());
        let mut bad = fixture();
        bad[16] = 0xFF; // invalid MessagePack byte
        assert!(parse_rdb(&bad, DatGroup::Libretro).is_err());
    }

    #[test]
    fn wrong_length_hashes_are_absent_not_keys() {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&[0; 8]);
        let mut e = Vec::new();
        enc_map(
            &mut e,
            &[
                ("name", &str_val("Bad")),
                ("rom_name", &str_val("Bad.a26")),
                ("md5", &bin_val(&[1, 2, 3])),
            ],
        );
        out.extend_from_slice(&e);
        let dat = parse_rdb(&out, DatGroup::Libretro).unwrap();
        assert_eq!(dat.releases[0].components[0].md5, None);
    }
}
