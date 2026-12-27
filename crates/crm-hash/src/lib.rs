//! Hashing for the Identify stage (FR-SCAN-2): CRC32, SHA-1, MD5.
//!
//! One pass over the bytes, streaming, no allocation beyond the digest state —
//! this runs over multi-gigabyte collections and archive members, so it must
//! not materialize files.
//!
//! `crc32fast` is CRC-32 (IEEE, reflected, init/final `0xFFFFFFFF`), which is
//! what DATs call `crc`. If a DAT ever disagrees, that is the bug to find.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crm_core::Result;
use md5::Md5;
use sha1::{Digest, Sha1};

/// Lowercase-hex digest triple. `None` where the input did not provide it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hashes {
    pub crc32: Option<u32>,
    pub sha1: Option<String>,
    pub md5: Option<String>,
}

impl Hashes {
    /// Hashes for everything we care about, in one pass.
    pub fn digest<R: Read>(mut r: R) -> std::io::Result<Hashes> {
        let mut crc = crc32fast::Hasher::new();
        let mut sha = Sha1::new();
        let mut md5 = Md5::default();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            crc.update(&buf[..n]);
            sha.update(&buf[..n]);
            md5.update(&buf[..n]);
        }
        Ok(Hashes {
            crc32: Some(crc.finalize()),
            sha1: Some(hex(&sha.finalize())),
            md5: Some(hex(&md5.finalize())),
        })
    }
}

/// Hash a whole file from disk.
pub fn file(path: &Path) -> Result<Hashes> {
    let mut f = File::open(path).map_err(|e| crm_core::Error::io(path.display().to_string(), e))?;
    let len = f
        .metadata()
        .map_err(|e| crm_core::Error::io(path.display().to_string(), e))?
        .len();
    // Cheap pre-check: nothing DAT-matchable can be shorter than a 512-byte
    // sector, and empty files are extremely common junk.
    if len == 0 {
        return Ok(Hashes {
            crc32: Some(crc32fast::Hasher::new().finalize()),
            sha1: Some(hex(&sha1::Sha1::default().finalize())),
            md5: Some(hex(&Md5::default().finalize())),
        });
    }
    let h = Hashes::digest(&mut f).map_err(|e| crm_core::Error::io("hash", e))?;
    Ok(h)
}

/// Hash `len` bytes starting at `offset` of a seekable reader — used for
/// header-stripped variants once crm-identify decides one is warranted.
pub fn at<R: Read + Seek>(r: &mut R, offset: u64, len: u64) -> std::io::Result<Hashes> {
    r.seek(std::io::SeekFrom::Start(offset))?;
    Hashes::digest(r.take(len))
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from_digit((b >> 4) as u32, 16).unwrap());
        s.push(char::from_digit((b & 0xf) as u32, 16).unwrap());
    }
    s
}

/// Hash bytes already in memory — used by tests and by archive members once
/// extraction lands, where a file on disk never exists.
pub fn from_bytes(bytes: &[u8]) -> Result<Hashes> {
    Hashes::digest(bytes).map_err(|e| crm_core::Error::io("hash", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Known-answer tests: a wrong CRC variant or wrong byte order would show up
    // here rather than as mysterious match failures against real DATs.
    #[test]
    fn known_answers_for_abc() {
        let h = Hashes::digest(&b"abc"[..]).unwrap();
        assert_eq!(h.crc32, Some(0x3524_41c2));
        assert_eq!(
            h.sha1.as_deref(),
            Some("a9993e364706816aba3e25717850c26c9cd0d89d")
        );
        assert_eq!(h.md5.as_deref(), Some("900150983cd24fb0d6963f7d28e17f72"));
    }

    #[test]
    fn empty_input_has_the_documented_empty_digests() {
        let h = Hashes::digest(&[][..]).unwrap();
        assert_eq!(h.crc32, Some(0));
        assert_eq!(
            h.sha1.as_deref(),
            Some("da39a3ee5e6b4b0d3255bfef95601890afd80709")
        );
        assert_eq!(h.md5.as_deref(), Some("d41d8cd98f00b204e9800998ecf8427e"));
    }

    /// A reader that returns at most `n` bytes per `read` call.
    struct Chunked<R> {
        inner: R,
        n: usize,
    }

    impl<R: Read> Read for Chunked<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let want = buf.len().min(self.n);
            self.inner.read(&mut buf[..want])
        }
    }

    #[test]
    fn streaming_matches_one_shot_for_large_inputs() {
        // 1 MiB of patterned data digested through 7-byte reads: the digest must
        // not depend on read boundaries.
        let data: Vec<u8> = (0..(1 << 20)).map(|i| (i % 251) as u8).collect();
        let one = Hashes::digest(&data[..]).unwrap();
        let streamed = Hashes::digest(Chunked {
            inner: std::io::Cursor::new(data),
            n: 7,
        })
        .unwrap();
        assert_eq!(one, streamed);
    }

    #[test]
    fn sub_range_hashing_seeks() {
        let data = b"HEADERHEADERpayload".to_vec();
        let mut cursor = std::io::Cursor::new(data);
        // "payload" starts at byte 12 of "HEADERHEADERpayload".
        let h = at(&mut cursor, 12, 7).unwrap();
        assert_eq!(
            h.sha1.as_deref(),
            Hashes::digest(&b"payload"[..]).unwrap().sha1.as_deref()
        );
    }

    #[test]
    fn hashes_a_file_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.bin");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(file(&p).unwrap().crc32, Some(0x3524_41c2));

        let empty = dir.path().join("empty.bin");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(
            file(&empty).unwrap().md5.as_deref(),
            Some("d41d8cd98f00b204e9800998ecf8427e")
        );
    }
}
