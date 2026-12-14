//! Reading RPG Maker loop points (`LOOPSTART` / `LOOPLENGTH` Vorbis comments) from Ogg files.
//!
//! Only the Ogg page framing and the Vorbis comment header are parsed here; audio decoding is
//! left to the decoder backend.

/// Loop region in sample frames at the file's own sample rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopPoints {
    /// First frame of the loop region.
    pub start: u64,
    /// Length of the loop region; `None` loops from the end of the file.
    pub length: Option<u64>,
}

/// Extracts the loop points from an Ogg Vorbis file, if it carries a `LOOPSTART` comment.
pub fn ogg_loop_points(bytes: &[u8]) -> Option<LoopPoints> {
    let packet = ogg_packet(bytes, 1)?;
    let comments = parse_vorbis_comments(&packet)?;
    loop_points_from_comments(&comments)
}

/// Interprets `LOOPSTART` / `LOOPLENGTH` (case-insensitive keys, decimal values).
pub fn loop_points_from_comments(comments: &[(String, String)]) -> Option<LoopPoints> {
    let find = |name: &str| {
        comments
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .and_then(|(_, v)| v.trim().parse::<u64>().ok())
    };
    let start = find("LOOPSTART")?;
    let length = find("LOOPLENGTH").filter(|&l| l > 0);
    Some(LoopPoints { start, length })
}

/// Parses a Vorbis comment header packet (`\x03vorbis` + vendor + user comments).
/// Returns `(KEY, value)` pairs; entries without `=` are skipped.
pub fn parse_vorbis_comments(packet: &[u8]) -> Option<Vec<(String, String)>> {
    let mut r = packet.strip_prefix(b"\x03vorbis")?;
    let vendor_len = read_u32(&mut r)? as usize;
    r = r.get(vendor_len..)?;
    let count = read_u32(&mut r)?;
    let mut out = Vec::new();
    for _ in 0..count {
        let len = read_u32(&mut r)? as usize;
        let entry = r.get(..len)?;
        r = &r[len..];
        let text = String::from_utf8_lossy(entry);
        if let Some((k, v)) = text.split_once('=') {
            out.push((k.to_string(), v.to_string()));
        }
    }
    Some(out)
}

fn read_u32(r: &mut &[u8]) -> Option<u32> {
    let b = r.get(..4)?;
    let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    *r = &r[4..];
    Some(v)
}

/// Returns packet number `index` (0-based) of the first logical bitstream in an Ogg file.
pub fn ogg_packet(bytes: &[u8], index: usize) -> Option<Vec<u8>> {
    let mut off = 0usize;
    let mut serial: Option<u32> = None;
    let mut current = Vec::new();
    let mut n = 0usize;
    while off + 27 <= bytes.len() {
        if &bytes[off..off + 4] != b"OggS" {
            return None;
        }
        let page_serial = u32::from_le_bytes(bytes[off + 14..off + 18].try_into().ok()?);
        let nsegs = bytes[off + 26] as usize;
        let table = bytes.get(off + 27..off + 27 + nsegs)?;
        let mut data = off + 27 + nsegs;
        let ours = *serial.get_or_insert(page_serial) == page_serial;
        for &lace in table {
            let seg = bytes.get(data..data + lace as usize)?;
            data += lace as usize;
            if !ours {
                continue;
            }
            if n == index {
                current.extend_from_slice(seg);
            }
            if lace < 255 {
                if n == index {
                    return Some(current);
                }
                n += 1;
            }
        }
        off = data;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment_packet(entries: &[&str]) -> Vec<u8> {
        let mut p = b"\x03vorbis".to_vec();
        let vendor = b"test vendor";
        p.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        p.extend_from_slice(vendor);
        p.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for e in entries {
            p.extend_from_slice(&(e.len() as u32).to_le_bytes());
            p.extend_from_slice(e.as_bytes());
        }
        p.push(1); // framing bit
        p
    }

    /// Builds an Ogg page containing the given packets (each must fit the page).
    fn page(serial: u32, seq: u32, packets: &[&[u8]]) -> Vec<u8> {
        let mut table = Vec::new();
        let mut body = Vec::new();
        for p in packets {
            let mut left = p.len();
            while left >= 255 {
                table.push(255u8);
                left -= 255;
            }
            table.push(left as u8);
            body.extend_from_slice(p);
        }
        let mut out = b"OggS".to_vec();
        out.push(0);
        out.push(0);
        out.extend_from_slice(&0u64.to_le_bytes());
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // crc (not checked)
        out.push(table.len() as u8);
        out.extend_from_slice(&table);
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn parses_comments() {
        let p = comment_packet(&["TITLE=x", "LoopStart=1234", "LOOPLENGTH=5678", "junk"]);
        let c = parse_vorbis_comments(&p).unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(
            loop_points_from_comments(&c),
            Some(LoopPoints { start: 1234, length: Some(5678) })
        );
    }

    #[test]
    fn start_without_length() {
        let c = vec![("LOOPSTART".to_string(), " 42 ".to_string())];
        assert_eq!(loop_points_from_comments(&c), Some(LoopPoints { start: 42, length: None }));
        let c = vec![("LOOPLENGTH".to_string(), "42".to_string())];
        assert_eq!(loop_points_from_comments(&c), None);
    }

    #[test]
    fn truncated_packet_is_none() {
        let p = comment_packet(&["LOOPSTART=1"]);
        assert!(parse_vorbis_comments(&p[..p.len() - 6]).is_none());
        assert!(parse_vorbis_comments(b"garbage").is_none());
    }

    #[test]
    fn finds_packet_across_pages() {
        let ident = vec![1u8; 30];
        // Big comment packet spanning more than 255 bytes and split over two pages.
        let filler = "X".repeat(800);
        let filler_entry = format!("PAD={filler}");
        let comments = comment_packet(&["LOOPSTART=100", &filler_entry, "LOOPLENGTH=900"]);
        let mut bytes = page(7, 0, &[&ident]);
        // Split the comment packet: first 255*2 bytes on one page (no terminating lace).
        let (a, b) = comments.split_at(510);
        let mut p2 = b"OggS".to_vec();
        p2.extend_from_slice(&[0, 0]);
        p2.extend_from_slice(&0u64.to_le_bytes());
        p2.extend_from_slice(&7u32.to_le_bytes());
        p2.extend_from_slice(&1u32.to_le_bytes());
        p2.extend_from_slice(&0u32.to_le_bytes());
        p2.push(2);
        p2.extend_from_slice(&[255, 255]);
        p2.extend_from_slice(a);
        bytes.extend_from_slice(&p2);
        bytes.extend_from_slice(&page(7, 2, &[b]));
        assert_eq!(ogg_packet(&bytes, 1).unwrap(), comments);
        assert_eq!(
            ogg_loop_points(&bytes),
            Some(LoopPoints { start: 100, length: Some(900) })
        );
        assert!(ogg_loop_points(b"RIFF....").is_none());
    }
}
