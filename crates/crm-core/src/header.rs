//! ROM header stripping (FR-DAT-7).
//!
//! Some DATs declare a `<header>` on a release: the file on disk
//! carries a fixed-size header (e.g. a 512-byte copier header) that
//! is not part of the ROM itself. A file matches when its
//! header-stripped bytes hash to the ROM's hashes, and the library
//! copy drops the header entirely.

use crate::dat::{Component, Header};

/// Strip `size` leading bytes from `bytes`, or return `None` when
/// the header is larger than the file.
pub fn strip_header(bytes: &[u8], size: u64) -> Option<&[u8]> {
    let size = usize::try_from(size).ok()?;
    bytes.get(size..)
}

/// The strip size for a component, when its DAT entry declares a
/// header with a positive size.
pub fn strip_size_for(component: &Component) -> Option<u64> {
    match &component.header {
        Some(Header {
            size: Some(size), ..
        }) if *size > 0 => Some(*size),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_drops_the_header() {
        let bytes = b"HEADERrom-bytes";
        assert_eq!(strip_header(bytes, 6), Some(&b"rom-bytes"[..]));
        assert_eq!(strip_header(bytes, 100), None);
    }

    #[test]
    fn strip_size_comes_from_the_component_header() {
        let mut component = Component {
            name: "game.sfc".into(),
            role: crate::dat::ComponentRole::Data,
            size: None,
            crc32: None,
            md5: None,
            sha1: None,
            header: Some(Header {
                name: Some("Copier Header".into()),
                size: Some(512),
                crc32: Some(0),
            }),
            merged: None,
        };
        assert_eq!(strip_size_for(&component), Some(512));
        component.header = Some(Header {
            name: None,
            size: Some(0),
            crc32: None,
        });
        assert_eq!(strip_size_for(&component), None);
    }
}
