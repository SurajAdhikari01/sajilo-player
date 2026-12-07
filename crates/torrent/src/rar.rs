//! Streaming a video out of a *stored* (uncompressed) multi-volume RAR set, as
//! scene releases ship them, without unpacking it (`C4`).
//!
//! A stored RAR keeps the file's bytes as they are: each volume holds a
//! header, then one slice of the file. Reading the headers of every volume
//! gives a map from the file's bytes to (volume, offset) slices, so `Range`
//! requests are answered straight from the volume files.
//!
//! Both formats are read: RAR 1.5–4 (`Rar!\x1A\x07\x00`) and RAR 5
//! (`Rar!\x1A\x07\x01\x00`). Compressed or encrypted archives can't be
//! streamed this way and are refused. Own MIT code: the `unrar` sources carry
//! a non-free license and aren't used.

use anyhow::{Context as _, bail, ensure};

const RAR4_SIGNATURE: &[u8] = b"Rar!\x1A\x07\x00";
const RAR5_SIGNATURE: &[u8] = b"Rar!\x1A\x07\x01\x00";

/// How many bytes of each volume to read to find its headers.
pub const HEAD_BYTES: u64 = 64 * 1024;

/// One file entry found in a volume's headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The file's name inside the archive.
    pub name: String,
    /// Where its data starts in this volume.
    pub data_offset: u64,
    /// How many of its bytes this volume holds.
    pub data_len: u64,
    /// Its full size once joined.
    pub unpacked_size: u64,
    /// Stored without compression.
    pub stored: bool,
    /// Password-protected.
    pub encrypted: bool,
}

/// One slice of the joined file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    /// Index of the volume in the set (0 = first).
    pub volume_idx: usize,
    /// Where the slice starts in that volume.
    pub volume_offset: u64,
    /// Where the slice starts in the joined file.
    pub virtual_start: u64,
    /// The slice's length.
    pub len: u64,
}

/// The joined file: its name, size and slices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The file's name inside the archive.
    pub name: String,
    /// Its size.
    pub len: u64,
    /// Its slices in order.
    pub segments: Vec<Segment>,
}

/// Reads the file entries in the start of a volume.
///
/// # Errors
/// Fails when the bytes aren't a RAR volume, or its headers are cut short
/// before any file entry.
pub fn parse_volume(head: &[u8]) -> anyhow::Result<Vec<Entry>> {
    if head.starts_with(RAR5_SIGNATURE) {
        parse_rar5(head)
    } else if head.starts_with(RAR4_SIGNATURE) {
        parse_rar4(head)
    } else {
        bail!("not a RAR volume")
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The name bytes before any NUL (RAR 4 appends a Unicode copy after one).
fn name_from(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).replace('\\', "/")
}

fn parse_rar4(head: &[u8]) -> anyhow::Result<Vec<Entry>> {
    const FILE: u8 = 0x74;
    const END: u8 = 0x7B;
    let mut entries = Vec::new();
    let mut at = RAR4_SIGNATURE.len();
    while let (Some(&kind), Some(flags), Some(size)) =
        (head.get(at + 2), u16_at(head, at + 3), u16_at(head, at + 5))
    {
        let size = usize::from(size);
        ensure!(size >= 7, "broken RAR header");
        if kind == END {
            break;
        }
        let mut data_len = if flags & 0x8000 != 0 || kind == FILE {
            u64::from(u32_at(head, at + 7).context("RAR header cut short")?)
        } else {
            0
        };
        if kind == FILE {
            let fixed = at + 7;
            let mut unpacked = u64::from(u32_at(head, fixed + 4).context("cut short")?);
            let method = *head.get(fixed + 18).context("cut short")?;
            let name_len = usize::from(u16_at(head, fixed + 19).context("cut short")?);
            let mut name_at = fixed + 25;
            if flags & 0x100 != 0 {
                let high_pack = u64::from(u32_at(head, fixed + 25).context("cut short")?);
                let high_unp = u64::from(u32_at(head, fixed + 29).context("cut short")?);
                data_len |= high_pack << 32;
                unpacked |= high_unp << 32;
                name_at += 8;
            }
            let name = head
                .get(name_at..name_at + name_len)
                .context("RAR file name cut short")?;
            entries.push(Entry {
                name: name_from(name),
                data_offset: (at + size) as u64,
                data_len,
                unpacked_size: unpacked,
                stored: method == 0x30,
                encrypted: flags & 0x04 != 0,
            });
        }
        let next = (at + size) as u64 + data_len;
        match usize::try_from(next) {
            Ok(next) if next < head.len() => at = next,
            // The rest is file data beyond what was read.
            _ => break,
        }
    }
    ensure!(!entries.is_empty(), "no file found in the RAR volume");
    Ok(entries)
}

/// A RAR 5 variable-length integer: 7 bits a byte, low first.
fn vint(b: &[u8], at: &mut usize) -> anyhow::Result<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*at).context("RAR header cut short")?;
        *at += 1;
        value |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    bail!("broken RAR number")
}

fn parse_rar5(head: &[u8]) -> anyhow::Result<Vec<Entry>> {
    const FILE: u64 = 2;
    const ENCRYPTION: u64 = 4;
    const END: u64 = 5;
    let mut entries = Vec::new();
    let mut at = RAR5_SIGNATURE.len();
    while at + 4 < head.len() {
        let mut p = at + 4; // after the header CRC
        let header_size = usize::try_from(vint(head, &mut p)?)?;
        let body_start = p;
        let header_end = body_start + header_size;
        let kind = vint(head, &mut p)?;
        let flags = vint(head, &mut p)?;
        if flags & 0x1 != 0 {
            vint(head, &mut p)?; // extra area size
        }
        let data_len = if flags & 0x2 != 0 {
            vint(head, &mut p)?
        } else {
            0
        };
        match kind {
            ENCRYPTION => bail!("this RAR is password-protected"),
            END => break,
            FILE => {
                let file_flags = vint(head, &mut p)?;
                let unpacked = vint(head, &mut p)?;
                vint(head, &mut p)?; // attributes
                if file_flags & 0x2 != 0 {
                    p += 4; // modification time
                }
                if file_flags & 0x4 != 0 {
                    p += 4; // data CRC
                }
                let compression = vint(head, &mut p)?;
                vint(head, &mut p)?; // host OS
                let name_len = usize::try_from(vint(head, &mut p)?)?;
                let name = head
                    .get(p..p + name_len)
                    .context("RAR file name cut short")?;
                entries.push(Entry {
                    name: name_from(name),
                    data_offset: header_end as u64,
                    data_len,
                    unpacked_size: unpacked,
                    stored: compression & 0x380 == 0,
                    // File encryption lives in the extra area; headers aren't
                    // read that far, so a stored-but-encrypted file shows up
                    // as garbage to the player rather than here.
                    encrypted: false,
                });
            }
            _ => {}
        }
        let next = header_end as u64 + data_len;
        match usize::try_from(next) {
            Ok(next) if next < head.len() => at = next,
            _ => break,
        }
    }
    ensure!(!entries.is_empty(), "no file found in the RAR volume");
    Ok(entries)
}

/// Joins the entries of each volume (in order) into the layout of the
/// largest file in the set.
///
/// # Errors
/// Fails when the file is compressed or encrypted, or the slices don't add up
/// to its size (a volume is missing).
pub fn layout(volumes: &[Vec<Entry>]) -> anyhow::Result<Layout> {
    let target = volumes
        .iter()
        .flatten()
        .max_by_key(|e| e.unpacked_size)
        .context("empty RAR set")?;
    ensure!(!target.encrypted, "this RAR is password-protected");
    ensure!(
        target.stored,
        "this RAR is compressed; only stored releases can be streamed"
    );
    let name = target.name.clone();
    let len = target.unpacked_size;
    let mut segments = Vec::new();
    let mut virtual_start = 0u64;
    for (volume_idx, entries) in volumes.iter().enumerate() {
        for entry in entries.iter().filter(|e| e.name == name) {
            if entry.data_len == 0 {
                continue;
            }
            segments.push(Segment {
                volume_idx,
                volume_offset: entry.data_offset,
                virtual_start,
                len: entry.data_len,
            });
            virtual_start += entry.data_len;
        }
    }
    ensure!(
        virtual_start == len,
        "the RAR set is incomplete ({virtual_start} of {len} bytes)"
    );
    Ok(Layout {
        name,
        len,
        segments,
    })
}

/// The slices covering `start..=end` of the joined file, as
/// `(volume_idx, volume_offset, len)`.
#[must_use]
pub fn slices(layout: &Layout, start: u64, end: u64) -> Vec<(usize, u64, u64)> {
    let mut out = Vec::new();
    for s in &layout.segments {
        let s_end = s.virtual_start + s.len; // exclusive
        if s_end <= start || s.virtual_start > end {
            continue;
        }
        let from = start.max(s.virtual_start);
        let to = (end + 1).min(s_end);
        out.push((
            s.volume_idx,
            s.volume_offset + (from - s.virtual_start),
            to - from,
        ));
    }
    out
}

/// A volume's place in its set: `None` when the name isn't a RAR volume.
/// `name.rar` and `name.part1.rar` come first, then `.r00`, `.r01`, … `.s00`.
fn volume_number(name: &str) -> Option<(String, u32)> {
    let lower = name.to_ascii_lowercase();
    if let Some(stem) = lower.strip_suffix(".rar") {
        if let Some((base, part)) = stem.rsplit_once(".part")
            && !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
        {
            return Some((base.to_owned(), part.parse::<u32>().ok()?.saturating_sub(1)));
        }
        return Some((stem.to_owned(), 0));
    }
    let (stem, ext) = lower.rsplit_once('.')?;
    let (letter, digits) = ext.split_at_checked(1)?;
    if digits.len() != 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = digits.parse().ok()?;
    let block = match letter {
        "r" => 0,
        "s" => 100,
        "t" => 200,
        _ => return None,
    };
    Some((stem.to_owned(), 1 + block + n))
}

/// Whether a path is the first volume of a RAR set (what the player opens).
#[must_use]
pub fn is_first_volume(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    volume_number(name).is_some_and(|(_, n)| n == 0)
}

/// The volumes of the set that `first` starts, in order, as indexes into
/// `paths`. Volumes must be in the same folder.
#[must_use]
pub fn volume_set(paths: &[&str], first: &str) -> Vec<usize> {
    let split = |p: &str| -> (String, String) {
        let (dir, name) = p.rsplit_once('/').unwrap_or(("", p));
        (dir.to_owned(), name.to_owned())
    };
    let (dir, first_name) = split(first);
    let Some((base, _)) = volume_number(&first_name) else {
        return Vec::new();
    };
    let mut found: Vec<(u32, usize)> = paths
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let (d, name) = split(p);
            let (b, n) = volume_number(&name)?;
            (d == dir && b == base).then_some((n, i))
        })
        .collect();
    found.sort_unstable();
    found.dedup_by_key(|(n, _)| *n);
    found.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A RAR 4 volume holding `chunk` of `name` (`total` bytes in all).
    fn rar4_volume(
        name: &str,
        chunk: &[u8],
        total: u32,
        split_before: bool,
        last: bool,
    ) -> Vec<u8> {
        let mut v = RAR4_SIGNATURE.to_vec();
        // Archive header: CRC, type 0x73, flags (volume), size 13, 6 reserved bytes.
        v.extend_from_slice(&[0, 0, 0x73, 0x01, 0x00, 13, 0, 0, 0, 0, 0, 0, 0]);
        let mut flags: u16 = 0x8000;
        if split_before {
            flags |= 0x01;
        }
        if !last {
            flags |= 0x02;
        }
        let name_len = u16::try_from(name.len()).unwrap_or_default();
        let size = 32 + name_len;
        v.extend_from_slice(&[0, 0, 0x74]);
        v.extend_from_slice(&flags.to_le_bytes());
        v.extend_from_slice(&size.to_le_bytes());
        v.extend_from_slice(&u32::try_from(chunk.len()).unwrap_or_default().to_le_bytes());
        v.extend_from_slice(&total.to_le_bytes());
        v.push(2); // host OS
        v.extend_from_slice(&[0; 4]); // CRC
        v.extend_from_slice(&[0; 4]); // time
        v.push(29); // version
        v.push(0x30); // stored
        v.extend_from_slice(&name_len.to_le_bytes());
        v.extend_from_slice(&[0; 4]); // attributes
        v.extend_from_slice(name.as_bytes());
        v.extend_from_slice(chunk);
        // End of archive.
        v.extend_from_slice(&[0, 0, 0x7B, 0, 0, 7, 0]);
        v
    }

    fn push_vint(out: &mut Vec<u8>, mut n: u64) {
        loop {
            let byte = u8::try_from(n & 0x7F).unwrap_or_default();
            n >>= 7;
            if n == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    /// A RAR 5 volume holding `chunk` of `name`.
    fn rar5_volume(name: &str, chunk: &[u8], total: u64, method: u64) -> Vec<u8> {
        let mut v = RAR5_SIGNATURE.to_vec();
        // Main header: type 1, flags 0, archive flags 1 (volume).
        let main = [1u8, 0, 1];
        v.extend_from_slice(&[0; 4]);
        push_vint(&mut v, main.len() as u64);
        v.extend_from_slice(&main);
        // File header.
        let mut body = Vec::new();
        push_vint(&mut body, 2); // type
        push_vint(&mut body, 0x2); // flags: data area
        push_vint(&mut body, chunk.len() as u64);
        push_vint(&mut body, 0); // file flags
        push_vint(&mut body, total);
        push_vint(&mut body, 0x20); // attributes
        push_vint(&mut body, method << 7); // compression info
        push_vint(&mut body, 0); // host OS
        push_vint(&mut body, name.len() as u64);
        body.extend_from_slice(name.as_bytes());
        v.extend_from_slice(&[0; 4]);
        push_vint(&mut v, body.len() as u64);
        v.extend_from_slice(&body);
        v.extend_from_slice(chunk);
        v
    }

    fn data(n: usize) -> Vec<u8> {
        (0..n)
            .map(|i| u8::try_from(i % 251).unwrap_or_default())
            .collect()
    }

    /// Reads `start..=end` of the joined file back through the slices.
    fn read_back(volumes: &[Vec<u8>], layout: &Layout, start: u64, end: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for (v, off, len) in slices(layout, start, end) {
            let off = usize::try_from(off).unwrap_or_default();
            let len = usize::try_from(len).unwrap_or_default();
            out.extend_from_slice(&volumes[v][off..off + len]);
        }
        out
    }

    #[test]
    fn joins_a_stored_rar4_set_and_serves_ranges() -> anyhow::Result<()> {
        let file = data(2500);
        let volumes = vec![
            rar4_volume("Show.S01E01.mkv", &file[..1000], 2500, false, false),
            rar4_volume("Show.S01E01.mkv", &file[1000..2000], 2500, true, false),
            rar4_volume("Show.S01E01.mkv", &file[2000..], 2500, true, true),
        ];
        let entries: Vec<Vec<Entry>> = volumes
            .iter()
            .map(|v| parse_volume(v))
            .collect::<anyhow::Result<_>>()?;
        let layout = layout(&entries)?;
        assert_eq!(layout.name, "Show.S01E01.mkv");
        assert_eq!(layout.len, 2500);
        assert_eq!(layout.segments.len(), 3);
        assert_eq!(layout.segments[1].virtual_start, 1000);
        assert_eq!(read_back(&volumes, &layout, 0, 2499), file);
        assert_eq!(read_back(&volumes, &layout, 990, 1010), file[990..=1010]);
        assert_eq!(read_back(&volumes, &layout, 2400, 2499), file[2400..]);
        Ok(())
    }

    #[test]
    fn joins_a_stored_rar5_set() -> anyhow::Result<()> {
        let file = data(300);
        let volumes = vec![
            rar5_volume("dir\\Film.mkv", &file[..200], 300, 0),
            rar5_volume("dir\\Film.mkv", &file[200..], 300, 0),
        ];
        let entries: Vec<Vec<Entry>> = volumes
            .iter()
            .map(|v| parse_volume(v))
            .collect::<anyhow::Result<_>>()?;
        let layout = layout(&entries)?;
        assert_eq!(layout.name, "dir/Film.mkv");
        assert_eq!(read_back(&volumes, &layout, 150, 250), file[150..=250]);
        Ok(())
    }

    #[test]
    fn refuses_compressed_and_incomplete_sets() -> anyhow::Result<()> {
        let file = data(100);
        let packed = parse_volume(&rar5_volume("a.mkv", &file, 100, 3))?;
        assert!(layout(&[packed]).is_err());
        let half = parse_volume(&rar4_volume("a.mkv", &file[..50], 100, false, false))?;
        assert!(layout(&[half]).is_err());
        assert!(parse_volume(b"PK\x03\x04 not a rar").is_err());
        Ok(())
    }

    #[test]
    fn parses_headers_without_the_data() -> anyhow::Result<()> {
        // Only the start of a volume is read; the data runs past it.
        let volume = rar4_volume("big.mkv", &data(5000), 5000, false, true);
        let entries = parse_volume(&volume[..200])?;
        assert_eq!(entries[0].data_len, 5000);
        Ok(())
    }

    #[test]
    fn orders_volumes_old_and_new_style() {
        let old = [
            "Rel/rel.r01",
            "Rel/rel.nfo",
            "Rel/rel.rar",
            "Rel/rel.r00",
            "Rel/Sample/rel-sample.mkv",
            "Other/rel.r00",
        ];
        assert_eq!(volume_set(&old, "Rel/rel.rar"), vec![2, 3, 0]);
        let new = ["x.part10.rar", "x.part2.rar", "x.part1.rar", "y.part1.rar"];
        assert_eq!(volume_set(&new, "x.part1.rar"), vec![2, 1, 0]);
        assert!(is_first_volume("Rel/rel.rar"));
        assert!(is_first_volume("x.part01.rar"));
        assert!(!is_first_volume("x.part02.rar"));
        assert!(!is_first_volume("rel.r00"));
        assert!(!is_first_volume("movie.mkv"));
    }
}
