//! Archive engine (docs/04 §6): reading ZIP and 7z archives.
//!
//! Milestone 4: ZIP and 7z, read-only. tar and the compressed single-file
//! formats arrive in follow-ups; writing/repacking is a later milestone.
//! The rules that shape this crate:
//!
//! * **Streaming, never extraction.** Members are hashed and staged from the
//!   decompressor's stream — no scratch extraction of a multi-gigabyte
//!   archive (docs/04 §6).
//! * **Zip-slip / symlink safety (SR-7).** A member is only addressable when
//!   its name stays inside the archive (ZIP: `enclosed_name()` accepts it;
//!   7z: no absolute paths, drive letters, or `..` components) and it is not
//!   a symlink (ZIP; 7z entry metadata does not expose symlink status, so a
//!   7z "symlink" would hash as its target-path text and only ever be
//!   imported if it matched a DAT — which real ROM bytes never do).
//!   Unsafe entries are excluded from [`list`], and both readers re-check
//!   the gate, so callers can never address them by accident.
//! * **Encrypted members are reported, never attempted.** [`list`] flags
//!   them where the format exposes it (ZIP directly; 7z via the AES coder in
//!   the member's folder); [`hash_member`] and [`copy_member`] refuse with a
//!   clear error and never try a password.
//!
//! Members are addressed by [`crm_core::plan::ArchiveMember`]
//! (`container!member`) throughout the pipeline; this crate is the only
//! place that opens the archive itself.

#![forbid(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;

/// Open a 7z archive with a buffered source. sevenz-rust's decoder
/// reads the input stream in tiny chunks; on a bare `File` that is
/// one syscall per byte (1.3 billion syscalls for a 1.7 GB folder).
fn open_sevenz(archive: &Path) -> Result<SevenZReader<BufReader<File>>> {
    let file = File::open(archive).map_err(|e| Error::io(archive.display().to_string(), e))?;
    let len = file
        .metadata()
        .map_err(|e| Error::io(archive.display().to_string(), e))?
        .len();
    SevenZReader::new(
        BufReader::with_capacity(1 << 18, file),
        len,
        Password::empty(),
    )
    .map_err(|e| sevenz_err(archive, e))
}
use std::path::Path;

use crm_core::plan::{ArchiveKind, ArchiveMember};
use crm_core::{Error, Result};
use sevenz_rust::{Password, SevenZMethod, SevenZReader};
use zip::read::ZipArchive;

/// Metadata for one regular file inside an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberInfo {
    /// Member path exactly as stored in the archive.
    pub name: String,
    /// Uncompressed size in bytes.
    pub size: u64,
    /// Compressed size in bytes.
    pub compressed_size: u64,
    /// Encrypted members are flagged here and refused by the readers.
    pub encrypted: bool,
}

/// List the safe regular files in `archive`, in archive order.
///
/// The format is sniffed from the magic bytes, not the extension.
/// Directory entries, symlinks, and entries whose names would escape the
/// archive root (absolute paths, `..`) are excluded — see the crate docs.
pub fn list(archive: &Path) -> Result<Vec<MemberInfo>> {
    match sniff(archive)? {
        ArchiveKind::SevenZip => list_sevenz(archive),
        ArchiveKind::Zip => list_zip(archive),
        ArchiveKind::TarXz => list_tarxz(archive),
    }
}

/// Which container format the first bytes of `path` say it is.
fn sniff(path: &Path) -> Result<ArchiveKind> {
    let mut file = File::open(path).map_err(|e| Error::io(path.display().to_string(), e))?;
    let mut magic = [0u8; 6];
    let n = file
        .read(&mut magic)
        .map_err(|e| Error::io(path.display().to_string(), e))?;
    if n >= 6 && magic == *b"7z\xBC\xAF\x27\x1C" {
        Ok(ArchiveKind::SevenZip)
    } else if n >= 6 && magic == *b"\xFD7zXZ\x00" {
        Ok(ArchiveKind::TarXz)
    } else if n >= 4 && matches!(&magic[..4], b"PK\x03\x04" | b"PK\x05\x06" | b"PK\x07\x08") {
        Ok(ArchiveKind::Zip)
    } else {
        Err(Error::refused(
            "archive",
            format!("{} is neither a ZIP, 7z nor tar.xz archive", path.display()),
        ))
    }
}

fn list_zip(archive: &Path) -> Result<Vec<MemberInfo>> {
    let mut zip = open(archive)?;
    let mut out = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        // Raw: `by_index` refuses encrypted entries outright, but listing
        // must be able to *see* them in order to flag and skip them.
        let entry = zip.by_index_raw(i).map_err(|e| zip_err(archive, e))?;
        if entry.is_dir() || entry.enclosed_name().is_none() || is_symlink(&entry) {
            continue;
        }
        out.push(MemberInfo {
            name: entry.name().to_string(),
            size: entry.size(),
            compressed_size: entry.compressed_size(),
            encrypted: entry.encrypted(),
        });
    }
    Ok(out)
}

/// Hash one member by streaming it through the decompressor.
pub fn hash_member(member: &ArchiveMember) -> Result<crm_hash::Hashes> {
    match member.kind {
        ArchiveKind::Zip => hash_zip_member(member),
        ArchiveKind::TarXz => hash_tarxz_member(member),
        ArchiveKind::SevenZip => with_sevenz_entry(member, |reader| {
            crm_hash::Hashes::digest(reader).map_err(|e| Error::io(member.display(), e))
        }),
    }
}

/// Hash every safe member of a 7z archive in one sequential pass,
/// in header order, returning `(name, hashes)` pairs.
///
/// Members in one solid folder decode only in order, so hashing each
/// member with [`hash_member`] re-decompresses all its predecessors:
/// O(n²) decompression for an n-member folder (a 233-member GoodTools
/// merged set cost ~27 GB of redundant decompression). Consuming each
/// entry exactly once keeps it linear.
///
/// Directory entries and unsafe names are skipped (the SR-7 gate);
/// skipped entries are still drained so the shared stream stays
/// aligned.
pub fn hash_sevenz_members(archive: &Path) -> Result<Vec<(String, crm_hash::Hashes)>> {
    let mut reader = open_sevenz(archive)?;
    let mut out = Vec::new();
    let mut first_err: Option<Error> = None;
    reader
        .for_each_entries(|entry, decompressed| {
            if first_err.is_some() {
                let _ = io::copy(decompressed, &mut io::sink());
                return Ok(true);
            }
            if entry.is_directory() || !is_safe_sevenz_name(entry.name()) {
                let _ = io::copy(decompressed, &mut io::sink());
                return Ok(true);
            }
            let name = entry.name().to_string();
            match crm_hash::Hashes::digest(decompressed) {
                Ok(hashes) => out.push((name, hashes)),
                Err(e) => first_err = Some(Error::io(format!("{}!{name}", archive.display()), e)),
            }
            Ok(true)
        })
        .map_err(|e| sevenz_err(archive, e))?;
    match first_err {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

/// Extract `wanted` members of a 7z archive in one sequential pass,
/// writing each to its destination path with `create_new` + `fsync`
/// (same staging contract as [`copy_member`]). One pass keeps solid
/// folders linear instead of O(n²) per member.
pub fn extract_sevenz_members(archive: &Path, wanted: &[(String, PathBuf)]) -> Result<()> {
    let mut reader = open_sevenz(archive)?;
    let mut first_err: Option<Error> = None;
    reader
        .for_each_entries(|entry, decompressed| {
            let name = entry.name().to_string();
            let Some((_, dest)) = wanted.iter().find(|(n, _)| *n == name) else {
                let _ = io::copy(decompressed, &mut io::sink());
                return Ok(true);
            };
            if first_err.is_some() {
                let _ = io::copy(decompressed, &mut io::sink());
                return Ok(true);
            }
            let result = (|| -> Result<()> {
                let mut out = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(dest)
                    .map_err(|e| Error::io(dest.display().to_string(), e))?;
                io::copy(decompressed, &mut out)
                    .map_err(|e| Error::io(dest.display().to_string(), e))?;
                out.sync_all()
                    .map_err(|e| Error::io(dest.display().to_string(), e))?;
                Ok(())
            })();
            if let Err(e) = result {
                first_err = Some(e);
            }
            Ok(true)
        })
        .map_err(|e| sevenz_err(archive, e))?;
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Stream one member's decompressed bytes into `out`.
///
/// Used by the executor to stage a member into a temp file without ever
/// materializing it elsewhere. Encrypted members are refused.
pub fn copy_member<W: Write>(member: &ArchiveMember, out: &mut W) -> Result<()> {
    match member.kind {
        ArchiveKind::Zip => copy_zip_member(member, out),
        ArchiveKind::TarXz => copy_tarxz_member(member, out),
        ArchiveKind::SevenZip => with_sevenz_entry(member, |reader| {
            io::copy(reader, out)
                .map(|_| ())
                .map_err(|e| Error::io(member.display(), e))
        }),
    }
}

fn open_tarxz(archive: &Path) -> Result<tar::Archive<xz2::read::XzDecoder<BufReader<File>>>> {
    let file = File::open(archive).map_err(|e| Error::io(archive.display().to_string(), e))?;
    let decoder = xz2::read::XzDecoder::new(BufReader::new(file));
    Ok(tar::Archive::new(decoder))
}

fn tar_entry_path<R: Read>(entry: &tar::Entry<R>) -> Option<String> {
    let path = entry.path().ok()?;
    let name = path.to_string_lossy().into_owned();
    if name.starts_with('/') || name.split('/').any(|part| part == "..") {
        return None;
    }
    Some(name)
}

fn list_tarxz(archive: &Path) -> Result<Vec<MemberInfo>> {
    let mut tar = open_tarxz(archive)?;
    let mut out = Vec::new();
    for entry in tar
        .entries()
        .map_err(|e| Error::io(archive.display().to_string(), e))?
    {
        let entry = entry.map_err(|e| Error::io(archive.display().to_string(), e))?;
        if entry.header().entry_type().is_file() {
            if let Some(name) = tar_entry_path(&entry) {
                out.push(MemberInfo {
                    name,
                    size: entry.size(),
                    compressed_size: 0,
                    encrypted: false,
                });
            }
        }
    }
    Ok(out)
}

fn with_tarxz_entry<R>(
    member: &ArchiveMember,
    f: impl FnOnce(&mut dyn Read) -> Result<R>,
) -> Result<R> {
    let mut tar = open_tarxz(&member.archive)?;
    for entry in tar.entries().map_err(|e| Error::io(member.display(), e))? {
        let mut entry = entry.map_err(|e| Error::io(member.display(), e))?;
        if entry.header().entry_type().is_file()
            && tar_entry_path(&entry).as_deref() == Some(member.name.as_str())
        {
            return f(&mut entry);
        }
    }
    Err(Error::refused(
        "archive member",
        format!("{} has no member {}", member.archive.display(), member.name),
    ))
}

fn hash_tarxz_member(member: &ArchiveMember) -> Result<crm_hash::Hashes> {
    with_tarxz_entry(member, |reader| {
        crm_hash::Hashes::digest(reader).map_err(|e| Error::io(member.display(), e))
    })
}

fn copy_tarxz_member<W: Write>(member: &ArchiveMember, out: &mut W) -> Result<()> {
    with_tarxz_entry(member, |reader| {
        io::copy(reader, out)
            .map(|_| ())
            .map_err(|e| Error::io(member.display(), e))
    })
}

/// Write `entries` (name, bytes) as an archive in `format`
/// (`zip`, `7z`, or `tar.xz`).
pub fn write_archive(path: &Path, format: &str, entries: &[(String, Vec<u8>)]) -> Result<()> {
    match format {
        "zip" => {
            let file = File::create(path).map_err(|e| Error::io(path.display().to_string(), e))?;
            let mut zip = zip::ZipWriter::new(file);
            for (name, bytes) in entries {
                zip.start_file(name.clone(), zip::write::SimpleFileOptions::default())
                    .map_err(|e| zip_err(path, e))?;
                zip.write_all(bytes)
                    .map_err(|e| Error::io(path.display().to_string(), e))?;
            }
            zip.finish().map_err(|e| zip_err(path, e))?;
            Ok(())
        }
        "7z" => {
            let scratch =
                tempfile::tempdir().map_err(|e| Error::io(path.display().to_string(), e))?;
            let mut writer =
                sevenz_rust::SevenZWriter::create(path).map_err(|e| sevenz_err(path, e))?;
            for (i, (name, bytes)) in entries.iter().enumerate() {
                let src = scratch.path().join(format!("src-{i}"));
                std::fs::write(&src, bytes)
                    .map_err(|e| Error::io(path.display().to_string(), e))?;
                writer
                    .push_archive_entry(
                        sevenz_rust::SevenZArchiveEntry::from_path(&src, name.clone()),
                        Some(
                            File::open(&src)
                                .map_err(|e| Error::io(path.display().to_string(), e))?,
                        ),
                    )
                    .map_err(|e| sevenz_err(path, e))?;
            }
            writer
                .finish()
                .map_err(|e| Error::io(path.display().to_string(), e))?;
            Ok(())
        }
        "tar.xz" => {
            let file = File::create(path).map_err(|e| Error::io(path.display().to_string(), e))?;
            let enc = xz2::write::XzEncoder::new(file, 6);
            let mut tar = tar::Builder::new(enc);
            for (name, bytes) in entries {
                let mut header = tar::Header::new_ustar();
                header
                    .set_path(name)
                    .map_err(|e| Error::io(path.display().to_string(), e))?;
                header.set_size(bytes.len() as u64);
                header.set_mode(0o644);
                header.set_entry_type(tar::EntryType::Regular);
                header.set_cksum();
                tar.append(&header, io::Cursor::new(bytes.clone()))
                    .map_err(|e| Error::io(path.display().to_string(), e))?;
            }
            tar.finish()
                .map_err(|e| Error::io(path.display().to_string(), e))?;
            Ok(())
        }
        other => Err(Error::refused(
            "archive format",
            format!("{other} (expected zip, 7z or tar.xz)"),
        )),
    }
}

fn hash_zip_member(member: &ArchiveMember) -> Result<crm_hash::Hashes> {
    let mut zip = open(&member.archive)?;
    let mut entry = entry(&mut zip, member)?;
    crm_hash::Hashes::digest(&mut entry).map_err(|e| Error::io(member.display(), e))
}

fn copy_zip_member<W: Write>(member: &ArchiveMember, out: &mut W) -> Result<()> {
    let mut zip = open(&member.archive)?;
    let mut entry = entry(&mut zip, member)?;
    io::copy(&mut entry, out).map_err(|e| Error::io(member.display(), e))?;
    Ok(())
}

fn open(path: &Path) -> Result<ZipArchive<File>> {
    let file = File::open(path).map_err(|e| Error::io(path.display().to_string(), e))?;
    ZipArchive::new(file).map_err(|e| zip_err(path, e))
}

fn entry<'a>(
    zip: &'a mut ZipArchive<File>,
    member: &ArchiveMember,
) -> Result<zip::read::ZipFile<'a, File>> {
    // Peek raw first: `by_name` rejects encrypted entries before we could
    // report them as such, and the message must say *why*.
    let index = zip
        .file_names()
        .position(|n| n == member.name)
        .ok_or_else(|| {
            Error::refused(
                "archive",
                format!(
                    "no such member {} in {}",
                    member.name,
                    member.archive.display()
                ),
            )
        })?;
    let raw = zip
        .by_index_raw(index)
        .map_err(|e| zip_err(&member.archive, e))?;
    if raw.encrypted() {
        return Err(Error::refused(
            "archive",
            format!("{} is encrypted; refusing to attempt it", member.display()),
        ));
    }
    // `list` already filters these, but `entry` is the gate for every
    // reader — re-check, so a directly addressed traversal or symlink
    // member is refused even if a caller skipped the listing.
    if raw.enclosed_name().is_none() || is_symlink(&raw) {
        return Err(Error::refused(
            "archive",
            format!(
                "{} is not an addressable file inside the archive",
                member.display()
            ),
        ));
    }
    drop(raw);
    zip.by_name(&member.name)
        .map_err(|e| zip_err(&member.archive, e))
}

/// Unix file-type bits that mark a symlink (S_IFLNK).
fn is_symlink(entry: &zip::read::ZipFile<'_, File>) -> bool {
    entry
        .unix_mode()
        .is_some_and(|mode| mode & 0o170_000 == 0o120_000)
}

fn zip_err(path: &Path, e: zip::result::ZipError) -> Error {
    match e {
        zip::result::ZipError::Io(io) => Error::io(path.display().to_string(), io),
        other => Error::refused("archive", format!("{}: {other}", path.display())),
    }
}

/// List the safe regular files in a 7z archive, in header order.
fn list_sevenz(archive: &Path) -> Result<Vec<MemberInfo>> {
    let reader =
        SevenZReader::open(archive, Password::empty()).map_err(|e| sevenz_err(archive, e))?;
    let arch = reader.archive();
    let mut out = Vec::with_capacity(arch.files.len());
    for (index, entry) in arch.files.iter().enumerate() {
        if entry.is_directory || entry.is_anti_item || !is_safe_sevenz_name(&entry.name) {
            continue;
        }
        out.push(MemberInfo {
            name: entry.name.clone(),
            size: entry.size,
            compressed_size: entry.compressed_size,
            encrypted: folder_is_encrypted(arch, index),
        });
    }
    Ok(out)
}

/// Whether the folder holding file `file_index` uses AES — the only way a
/// 7z member can be encrypted. Entry metadata carries no flag of its own,
/// so this walks file → folder → coders.
fn folder_is_encrypted(archive: &sevenz_rust::Archive, file_index: usize) -> bool {
    let Some(folder_index) = archive
        .stream_map
        .file_folder_index
        .get(file_index)
        .copied()
        .flatten()
    else {
        return false;
    };
    archive.folders.get(folder_index).is_some_and(|folder| {
        folder
            .coders
            .iter()
            .any(|coder| coder.decompression_method_id() == SevenZMethod::ID_AES256SHA256)
    })
}

/// 7z names use `/` (sometimes `\` in archives made on Windows). Reject
/// absolute paths, drive letters, `..`, and empty names; empty components
/// (double separators) are harmless and allowed.
fn is_safe_sevenz_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with(['/', '\\']) {
        return false;
    }
    if name.len() >= 2 && name.as_bytes()[1] == b':' && name.as_bytes()[0].is_ascii_alphabetic() {
        return false;
    }
    !name.split(['/', '\\']).any(|part| part == "..")
}

/// Stream one member's decompressed bytes through `f` and stop.
///
/// Refuses unsafe names up front (the same SR-7 gate as [`list_sevenz`]).
/// Encrypted members fail to decode under `Password::empty()` in
/// sevenz-rust, surfacing as a refused error — never an attempt with a
/// guessed password.
fn with_sevenz_entry<R>(
    member: &ArchiveMember,
    f: impl FnOnce(&mut dyn Read) -> Result<R>,
) -> Result<R> {
    if !is_safe_sevenz_name(&member.name) {
        return Err(Error::refused(
            "archive",
            format!(
                "member {}!{} is not a safe archive path",
                member.archive.display(),
                member.name
            ),
        ));
    }
    let mut reader = open_sevenz(&member.archive)?;
    let mut f = Some(f);
    let mut outcome: Option<Result<R>> = None;
    reader
        .for_each_entries(|entry, decompressed| {
            if entry.name() == member.name {
                if let Some(f) = f.take() {
                    outcome = Some(f(decompressed));
                }
                Ok(false)
            } else {
                // Solid folders decode sequentially: an unconsumed entry
                // leaves the shared stream misaligned, so the next entry
                // would decode garbage. Drain skipped entries first.
                let _ = io::copy(decompressed, &mut io::sink());
                Ok(true)
            }
        })
        .map_err(|e| sevenz_err(&member.archive, e))?;
    match outcome {
        Some(result) => result,
        None => Err(Error::refused(
            "archive",
            format!(
                "{} has no member named {}",
                member.archive.display(),
                member.name
            ),
        )),
    }
}

fn sevenz_err(path: &Path, e: sevenz_rust::Error) -> Error {
    Error::refused("archive", format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sevenz_rust::{SevenZArchiveEntry, SevenZWriter};
    use std::io::Write;
    use std::path::PathBuf;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn make_zip(path: &Path, entries: &[(&str, &[u8], CompressionMethod)]) {
        let file = File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        for (name, data, method) in entries {
            let options = SimpleFileOptions::default().compression_method(*method);
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn lists_store_and_deflate_members_with_sizes() {
        let d = dir();
        let zip = d.path().join("pack.zip");
        make_zip(
            &zip,
            &[
                ("a.sfc", b"abc", CompressionMethod::Stored),
                ("sub/b.sfc", b"hello", CompressionMethod::Deflated),
                ("empty.bin", b"", CompressionMethod::Deflated),
            ],
        );

        let members = list(&zip).unwrap();
        assert_eq!(
            members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["a.sfc", "sub/b.sfc", "empty.bin"]
        );
        assert_eq!(members[0].size, 3);
        assert_eq!(members[1].size, 5);
        assert!(!members[0].encrypted);
    }

    #[test]
    fn hash_member_matches_the_known_answer() {
        let d = dir();
        let zip = d.path().join("pack.zip");
        make_zip(&zip, &[("game.sfc", b"abc", CompressionMethod::Deflated)]);

        let hashes = hash_member(&ArchiveMember {
            archive: zip.clone(),
            kind: ArchiveKind::Zip,
            name: "game.sfc".into(),
        })
        .unwrap();
        assert_eq!(hashes.crc32, Some(0x3524_41c2));
        assert_eq!(
            hashes.sha1.as_deref(),
            Some("a9993e364706816aba3e25717850c26c9cd0d89d")
        );
        assert_eq!(
            hashes.md5.as_deref(),
            Some("900150983cd24fb0d6963f7d28e17f72")
        );
    }

    #[test]
    fn copy_member_streams_the_decompressed_bytes() {
        let d = dir();
        let zip = d.path().join("pack.zip");
        let data: Vec<u8> = (0..10_000).map(|i| (i % 251) as u8).collect();
        make_zip(&zip, &[("big.bin", &data, CompressionMethod::Deflated)]);

        let mut out = Vec::new();
        copy_member(
            &ArchiveMember {
                archive: zip,
                kind: ArchiveKind::Zip,
                name: "big.bin".into(),
            },
            &mut out,
        )
        .unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn directory_entries_and_traversal_are_not_listed() {
        let d = dir();
        let zip = d.path().join("pack.zip");
        let file = File::create(&zip).unwrap();
        let mut writer = ZipWriter::new(file);
        writer
            .start_file(
                "folder/",
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
        for name in ["../evil.sfc", "/absolute.sfc", "good.sfc"] {
            writer
                .start_file(
                    name,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
                )
                .unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();

        let members = list(&zip).unwrap();
        assert_eq!(
            members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["good.sfc"],
            "SR-7: traversal, absolute paths and directory entries stay unaddressable"
        );
    }

    /// A zip whose first entry is marked as a symlink in the central
    /// directory (the writer masks file-type bits off unix_permissions,
    /// so S_IFLNK is set by hand in the external attributes — offset 38 of
    /// the 46-byte fixed header, which precedes the member name).
    fn symlink_zip() -> (tempfile::TempDir, PathBuf) {
        let d = dir();
        let zip = d.path().join("pack.zip");
        make_zip(
            &zip,
            &[
                ("link.sfc", b"/etc/passwd", CompressionMethod::Stored),
                ("real.sfc", b"rom", CompressionMethod::Stored),
            ],
        );
        let mut bytes = std::fs::read(&zip).unwrap();
        // First central-directory header (link.sfc was written first).
        let cd = bytes
            .windows(4)
            .position(|w| w == b"PK\x01\x02")
            .expect("central directory");
        assert_eq!(&bytes[cd + 46..cd + 54], b"link.sfc");
        bytes[cd + 38..cd + 42].copy_from_slice(&(0o120_777u32 << 16).to_le_bytes());
        std::fs::write(&zip, bytes).unwrap();
        (d, zip)
    }

    #[test]
    fn symlink_members_are_not_listed() {
        let (_d, zip) = symlink_zip();
        let members = list(&zip).unwrap();
        assert_eq!(
            members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["real.sfc"]
        );
    }

    #[test]
    fn a_symlink_member_is_refused_even_when_addressed_directly() {
        let (_d, zip) = symlink_zip();
        let member = ArchiveMember {
            archive: zip,
            kind: ArchiveKind::Zip,
            name: "link.sfc".to_string(),
        };
        // Bypassing `list` must not bypass SR-7: the readers re-check.
        assert!(hash_member(&member).is_err());
        assert!(copy_member(&member, &mut Vec::new()).is_err());
    }

    #[test]
    fn encrypted_members_are_flagged_and_refused() {
        let d = dir();
        let zip = d.path().join("pack.zip");
        let file = File::create(&zip).unwrap();
        let mut writer = ZipWriter::new(file);
        writer
            .start_file(
                "secret.sfc",
                SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Deflated)
                    .with_aes_encryption(zip::AesMode::Aes256, "hunter2"),
            )
            .unwrap();
        writer.write_all(b"classified").unwrap();
        writer
            .start_file(
                "open.sfc",
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
        writer.write_all(b"open").unwrap();
        writer.finish().unwrap();

        let members = list(&zip).unwrap();
        assert_eq!(members.len(), 2);
        assert!(members[0].encrypted, "encrypted flag must be reported");
        assert!(!members[1].encrypted);

        let err = hash_member(&ArchiveMember {
            archive: zip,
            kind: ArchiveKind::Zip,
            name: "secret.sfc".into(),
        })
        .unwrap_err();
        assert!(err.to_string().contains("encrypted"), "{err}");
    }

    #[test]
    fn a_missing_member_is_an_error_not_a_panic() {
        let d = dir();
        let zip = d.path().join("pack.zip");
        make_zip(&zip, &[("a.sfc", b"a", CompressionMethod::Stored)]);
        assert!(hash_member(&ArchiveMember {
            archive: zip,
            kind: ArchiveKind::Zip,
            name: "nope.sfc".into(),
        })
        .is_err());
        assert!(list(&d.path().join("absent.zip")).is_err());
    }

    #[test]
    fn a_file_that_is_not_a_zip_is_refused() {
        let d = dir();
        let fake = d.path().join("fake.zip");
        std::fs::write(&fake, b"PK\x03\x04not really a zip").unwrap();
        assert!(list(&fake).is_err());
    }

    /// Write a 7z archive from (entry name, bytes) pairs, plus optional
    /// directory entries. The writer streams from real files, so payloads
    /// go through a scratch dir first.
    fn make_sevenz(path: &Path, entries: &[(&str, &[u8])], dirs: &[&str]) {
        let scratch = dir();
        let mut writer = SevenZWriter::create(path).unwrap();
        for (i, entry_name) in entries.iter().map(|(n, _)| n).enumerate() {
            let src = scratch.path().join(format!("src-{i}"));
            std::fs::write(&src, entries[i].1).unwrap();
            writer
                .push_archive_entry(
                    SevenZArchiveEntry::from_path(&src, (*entry_name).to_string()),
                    Some(File::open(&src).unwrap()),
                )
                .unwrap();
        }
        for dir_name in dirs {
            let src = scratch.path().join(format!("dir-{dir_name}"));
            std::fs::create_dir(&src).unwrap();
            writer
                .push_archive_entry(
                    SevenZArchiveEntry::from_path(&src, (*dir_name).to_string()),
                    None::<File>,
                )
                .unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn lists_hashes_and_copies_7z_members() {
        let d = dir();
        let sevenz = d.path().join("pack.7z");
        make_sevenz(
            &sevenz,
            &[
                ("game.sfc", b"abc"),
                ("sub/hello.bin", b"hello"),
                ("empty.bin", b""),
            ],
            &[],
        );

        let members = list(&sevenz).unwrap();
        assert_eq!(
            members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["game.sfc", "sub/hello.bin", "empty.bin"]
        );
        assert_eq!(members[0].size, 3);
        assert!(members.iter().all(|m| !m.encrypted));

        let hashes = hash_member(&ArchiveMember {
            archive: sevenz.clone(),
            kind: ArchiveKind::SevenZip,
            name: "game.sfc".into(),
        })
        .unwrap();
        assert_eq!(hashes.crc32, Some(0x3524_41c2));
        assert_eq!(
            hashes.sha1.as_deref(),
            Some("a9993e364706816aba3e25717850c26c9cd0d89d")
        );

        let mut out = Vec::new();
        copy_member(
            &ArchiveMember {
                archive: sevenz,
                kind: ArchiveKind::SevenZip,
                name: "sub/hello.bin".into(),
            },
            &mut out,
        )
        .unwrap();
        assert_eq!(out, b"hello");
    }

    /// Regression: members after the first live in the same solid
    /// folder, so hashing them only works if skipped entries are
    /// drained before the target entry decodes.
    #[test]
    fn hashes_and_copies_later_members_of_a_solid_7z() {
        let d = dir();
        let sevenz = d.path().join("pack.7z");
        make_sevenz(
            &sevenz,
            &[
                ("first.sfc", b"first"),
                ("middle.sfc", b"middle"),
                ("last.sfc", b"hello world"),
            ],
            &[],
        );

        let hashes = hash_member(&ArchiveMember {
            archive: sevenz.clone(),
            kind: ArchiveKind::SevenZip,
            name: "last.sfc".into(),
        })
        .unwrap();
        assert_eq!(
            hashes.sha1.as_deref(),
            Some("2aae6c35c94fcfb415dbe95f408b9ce91ee846ed"),
            "last member must hash to its own bytes"
        );
        let mut out = Vec::new();
        copy_member(
            &ArchiveMember {
                archive: sevenz,
                kind: ArchiveKind::SevenZip,
                name: "middle.sfc".into(),
            },
            &mut out,
        )
        .unwrap();
        assert_eq!(out, b"middle");
    }

    #[test]
    fn write_archive_round_trips_in_all_formats() {
        for (format, ext) in [("zip", "zip"), ("7z", "7z"), ("tar.xz", "tar.xz")] {
            let d = dir();
            let path = d.path().join(format!("pack.{ext}"));
            write_archive(&path, format, &[("game.sfc".into(), b"hello".to_vec())]).unwrap();
            let members = list(&path).unwrap();
            assert_eq!(members.len(), 1, "{format}");
            assert_eq!(members[0].name, "game.sfc");
            assert_eq!(members[0].size, 5);
            let kind = match format {
                "zip" => ArchiveKind::Zip,
                "7z" => ArchiveKind::SevenZip,
                _ => ArchiveKind::TarXz,
            };
            let mut out = Vec::new();
            copy_member(
                &ArchiveMember {
                    archive: path,
                    kind,
                    name: "game.sfc".into(),
                },
                &mut out,
            )
            .unwrap();
            assert_eq!(out, b"hello", "{format}");
        }
    }

    #[test]
    fn sevenz_traversal_and_directories_are_not_listed() {
        let d = dir();
        let sevenz = d.path().join("pack.7z");
        make_sevenz(
            &sevenz,
            &[
                ("../evil.sfc", b"x"),
                ("/absolute.sfc", b"x"),
                ("good.sfc", b"ok"),
            ],
            &["folder/"],
        );

        let members = list(&sevenz).unwrap();
        assert_eq!(
            members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["good.sfc"],
            "SR-7: traversal, absolute paths and directory entries stay unaddressable"
        );
    }

    #[test]
    fn a_traversal_7z_member_is_refused_even_when_addressed_directly() {
        let d = dir();
        let sevenz = d.path().join("pack.7z");
        make_sevenz(&sevenz, &[("../evil.sfc", b"x")], &[]);
        let member = ArchiveMember {
            archive: sevenz,
            kind: ArchiveKind::SevenZip,
            name: "../evil.sfc".to_string(),
        };
        assert!(hash_member(&member).is_err());
        assert!(copy_member(&member, &mut Vec::new()).is_err());
    }

    #[test]
    fn sniffing_ignores_the_extension() {
        let d = dir();
        let sevenz_in_zip_name = d.path().join("pack.zip");
        make_sevenz(&sevenz_in_zip_name, &[("a.sfc", b"a")], &[]);
        assert_eq!(list(&sevenz_in_zip_name).unwrap()[0].name, "a.sfc");

        let zip_in_sevenz_name = d.path().join("pack.7z");
        make_zip(
            &zip_in_sevenz_name,
            &[("b.sfc", b"b", CompressionMethod::Stored)],
        );
        assert_eq!(list(&zip_in_sevenz_name).unwrap()[0].name, "b.sfc");
    }

    #[test]
    fn a_missing_7z_member_is_an_error_not_a_panic() {
        let d = dir();
        let sevenz = d.path().join("pack.7z");
        make_sevenz(&sevenz, &[("a.sfc", b"a")], &[]);
        assert!(hash_member(&ArchiveMember {
            archive: sevenz,
            kind: ArchiveKind::SevenZip,
            name: "nope.sfc".into(),
        })
        .is_err());
    }

    #[test]
    fn sevenz_name_safety_rejects_drives_and_backslash_traversal() {
        assert!(is_safe_sevenz_name("sub/game.sfc"));
        assert!(!is_safe_sevenz_name("C:\\\\evil.sfc"));
        assert!(!is_safe_sevenz_name("a\\..\\b.sfc"));
        assert!(!is_safe_sevenz_name(""));
    }
}
