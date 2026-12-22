//! Reading the zip archives tool downloads come in: members with stored or
//! deflated payloads, found through the central directory. Only a member that
//! is asked for by name is extracted, and its bytes are returned rather than
//! written to a path, so an archive cannot place a file anywhere by itself.

use std::io::Read;

use flate2::read::DeflateDecoder;

const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
const END: u32 = 0x0605_4b50;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Member {
    pub name: String,
    method: u16,
    compressed: u64,
    size: u64,
    offset: u64,
}

fn u16le(archive: &[u8], at: usize) -> Result<u16, String> {
    archive
        .get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "The archive is truncated.".into())
}

fn u32le(archive: &[u8], at: usize) -> Result<u32, String> {
    archive
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "The archive is truncated.".into())
}

/// Every member of the archive, as the central directory lists them.
pub(crate) fn members(archive: &[u8]) -> Result<Vec<Member>, String> {
    let (count, mut at) = end_of_directory(archive)?;
    let mut found = Vec::new();
    for _ in 0..count {
        if u32le(archive, at)? != CENTRAL {
            return Err("The archive's member list is damaged.".into());
        }
        let (name_len, extra_len, comment_len) = (
            u16le(archive, at + 28)? as usize,
            u16le(archive, at + 30)? as usize,
            u16le(archive, at + 32)? as usize,
        );
        let name = archive
            .get(at + 46..at + 46 + name_len)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or("A member has a name that is not text.")?
            .to_owned();
        found.push(Member {
            name,
            method: u16le(archive, at + 10)?,
            compressed: u32le(archive, at + 20)? as u64,
            size: u32le(archive, at + 24)? as u64,
            offset: u32le(archive, at + 42)? as u64,
        });
        at += 46 + name_len + extra_len + comment_len;
    }
    Ok(found)
}

/// Find the end-of-central-directory record, which sits at the end with at
/// most 64 kB of comment after it.
fn end_of_directory(archive: &[u8]) -> Result<(u16, usize), String> {
    let back = archive.len().min(66_000);
    for at in 22..=back {
        let start = archive.len() - at;
        if u32le(archive, start).is_ok_and(|sig| sig == END) {
            let count = u16le(archive, start + 10)?;
            let list = u32le(archive, start + 16)? as usize;
            return Ok((count, list));
        }
    }
    Err("This is not a zip archive.".into())
}

/// A member's bytes, decompressed. A member is picked by its exact name or by
/// the file name it ends with, such as `bin/clangd`.
pub(crate) fn extract(archive: &[u8], member: &Member) -> Result<Vec<u8>, String> {
    let local = member.offset as usize;
    if u32le(archive, local)? != LOCAL {
        return Err("A member is not where the archive says it is.".into());
    }
    let (name_len, extra_len) = (
        u16le(archive, local + 26)? as usize,
        u16le(archive, local + 28)? as usize,
    );
    let start = local + 30 + name_len + extra_len;
    let data = archive
        .get(start..start + member.compressed as usize)
        .ok_or("The archive is shorter than its contents.")?;
    let plain = match member.method {
        0 => data.to_vec(),
        8 => {
            let mut plain = Vec::with_capacity(member.size as usize);
            DeflateDecoder::new(data)
                .take(member.size)
                .read_to_end(&mut plain)
                .map_err(|error| format!("A member cannot be unpacked: {error}"))?;
            plain
        }
        other => {
            return Err(format!(
                "The archive uses compression {other}, which is not supported."
            ))
        }
    };
    if plain.len() as u64 != member.size {
        return Err("A member did not unpack to its announced size.".into());
    }
    Ok(plain)
}

/// The member whose path ends in `name`, such as `clangd` in
/// `clangd-macos-20.1.8/bin/clangd`.
pub(crate) fn find<'a>(members: &'a [Member], name: &str) -> Option<&'a Member> {
    let suffix = std::path::Path::new(name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_owned());
    members
        .iter()
        .find(|member| member.name == name)
        .or_else(|| {
            members.iter().find(|member| {
                std::path::Path::new(&member.name)
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy() == suffix)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::Write;

    /// A zip with one member, named and compressed as asked, built by hand.
    fn archive(name: &str, contents: &[u8], deflate: bool) -> Vec<u8> {
        let payload = if deflate {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(contents).unwrap();
            enc.finish().unwrap()
        } else {
            contents.to_vec()
        };
        let mut zip = Vec::new();
        let local_offset = 0usize;
        // Local file header.
        zip.extend_from_slice(&LOCAL.to_le_bytes());
        zip.extend_from_slice(&[20, 0]); // version
        zip.extend_from_slice(&[0, 0]); // flags
        zip.extend_from_slice(&(if deflate { 8u16 } else { 0 }).to_le_bytes());
        zip.extend_from_slice(&[0, 0]); // time
        zip.extend_from_slice(&[0, 0]); // date
        zip.extend_from_slice(&0u32.to_le_bytes()); // crc, unchecked here
        zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(contents.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // extra len
        zip.extend_from_slice(name.as_bytes());
        zip.extend_from_slice(&payload);
        let central_offset = zip.len();
        // Central directory header.
        zip.extend_from_slice(&CENTRAL.to_le_bytes());
        zip.extend_from_slice(&[20, 0, 20, 0]); // versions
        zip.extend_from_slice(&[0, 0]); // flags
        zip.extend_from_slice(&(if deflate { 8u16 } else { 0 }).to_le_bytes());
        zip.extend_from_slice(&[0, 0, 0, 0]); // time and date
        zip.extend_from_slice(&0u32.to_le_bytes()); // crc
        zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(contents.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // extra
        zip.extend_from_slice(&0u16.to_le_bytes()); // comment
        zip.extend_from_slice(&0u16.to_le_bytes()); // disk
        zip.extend_from_slice(&0u16.to_le_bytes()); // attributes
        zip.extend_from_slice(&0u32.to_le_bytes()); // attributes
        zip.extend_from_slice(&(local_offset as u32).to_le_bytes());
        zip.extend_from_slice(name.as_bytes());
        let central_size = zip.len() - central_offset;
        // End of central directory.
        zip.extend_from_slice(&END.to_le_bytes());
        zip.extend_from_slice(&[0, 0, 0, 0]); // disks
        zip.extend_from_slice(&1u16.to_le_bytes()); // one member here
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&(central_size as u32).to_le_bytes());
        zip.extend_from_slice(&(central_offset as u32).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // comment
        zip
    }

    #[test]
    fn stored_and_deflated_members_round_trip() {
        for deflate in [false, true] {
            let zip = archive("clangd-20.1.8/bin/clangd", b"binary bytes", deflate);
            let members = members(&zip).unwrap();
            assert_eq!(members[0].name, "clangd-20.1.8/bin/clangd");
            let found = find(&members, "clangd").unwrap();
            assert_eq!(extract(&zip, found).unwrap(), b"binary bytes");
        }
    }

    #[test]
    fn the_last_end_record_wins_over_an_earlier_signature() {
        let zip = archive("a", b"b", false);
        let split = zip.len() - 22;
        let mut decoy = zip[..split].to_vec();
        decoy.extend_from_slice(&END.to_le_bytes());
        decoy.extend_from_slice(&[0; 18]);
        decoy.extend_from_slice(&zip[split..]);

        let members = members(&decoy).unwrap();
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].name, "a");
    }

    #[test]
    fn a_damaged_archive_is_refused() {
        assert!(members(b"not a zip at all").is_err());
        let zip = archive("a", b"b", false);
        assert!(members(&zip[..zip.len() - 40]).is_err());
    }

    /// A real release archive, when one is at `KILN_ZIP_SAMPLE`. Skipped
    /// everywhere else, so the test suite needs no network.
    #[test]
    fn a_real_release_archive_round_trips() {
        let Ok(sample) = std::env::var("KILN_ZIP_SAMPLE") else {
            return;
        };
        let archive = std::fs::read(sample).unwrap();
        let members = members(&archive).unwrap();
        assert!(members.len() > 10);
        let found = find(&members, "clangd.exe").unwrap();
        let binary = extract(&archive, found).unwrap();
        // The real clangd binary is tens of megabytes and a Windows program.
        assert!(binary.len() > 10_000_000);
        assert!(binary.starts_with(b"MZ"));
    }
}
