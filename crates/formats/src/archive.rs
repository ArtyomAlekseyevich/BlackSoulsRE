//! RGSS3A (version 3) archive reader.
//!
//! Layout: `RGSSAD\0` magic, a version byte, a u32 seed, then a table of
//! entries (offset, size, per-file key, name length, name), all XORed with a
//! key derived from the seed. The table ends at an entry whose offset is 0.
//! File bodies are XORed four bytes at a time with a key that advances as
//! `key * 7 + 3`.

use crate::{err, Result};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

const MAGIC: &[u8; 7] = b"RGSSAD\0";
const MAX_NAME: u32 = 4096;

#[derive(Debug, Clone)]
pub struct Entry {
    /// Path inside the archive, with `/` separators.
    pub name: String,
    pub offset: u64,
    pub size: u32,
    key: u32,
}

pub struct Archive {
    file: Mutex<File>,
    entries: Vec<Entry>,
}

fn read_u32(r: &mut impl Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

pub(crate) fn crypt_body(buf: &mut [u8], mut key: u32) {
    for chunk in buf.chunks_mut(4) {
        for (b, k) in chunk.iter_mut().zip(key.to_le_bytes()) {
            *b ^= k;
        }
        key = key.wrapping_mul(7).wrapping_add(3);
    }
}

impl Archive {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let file = File::open(path.as_ref())?;
        let len = file.metadata()?.len();
        let mut r = BufReader::new(file);

        let mut head = [0u8; 8];
        r.read_exact(&mut head)?;
        if &head[..7] != MAGIC {
            return err("not an RGSS archive (bad magic)");
        }
        if head[7] != 3 {
            return err(format!("unsupported RGSS archive version {}", head[7]));
        }

        let key = read_u32(&mut r)?.wrapping_mul(9).wrapping_add(3);
        let key_bytes = key.to_le_bytes();
        let mut entries = Vec::new();
        loop {
            let offset = read_u32(&mut r)? ^ key;
            if offset == 0 {
                break;
            }
            let size = read_u32(&mut r)? ^ key;
            let file_key = read_u32(&mut r)? ^ key;
            let name_len = read_u32(&mut r)? ^ key;
            if name_len > MAX_NAME {
                return err("corrupt archive: entry name too long");
            }
            if offset as u64 + size as u64 > len {
                return err("corrupt archive: entry runs past end of file");
            }
            let mut name = vec![0u8; name_len as usize];
            r.read_exact(&mut name)?;
            for (i, b) in name.iter_mut().enumerate() {
                *b ^= key_bytes[i % 4];
            }
            let name = String::from_utf8_lossy(&name).replace('\\', "/");
            entries.push(Entry { name, offset: offset as u64, size, key: file_key });
        }

        Ok(Archive { file: Mutex::new(r.into_inner()), entries })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; entry.size as usize];
        {
            let mut f = self.file.lock().unwrap();
            f.seek(SeekFrom::Start(entry.offset))?;
            f.read_exact(&mut buf)?;
        }
        crypt_body(&mut buf, entry.key);
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an archive the same way the format describes, so the reader is
    /// checked against an independent writer.
    fn build(files: &[(&str, &[u8])], seed: u32) -> Vec<u8> {
        let key = seed.wrapping_mul(9).wrapping_add(3);
        let kb = key.to_le_bytes();
        let table: usize = files.iter().map(|(n, _)| 16 + n.len()).sum::<usize>() + 4;
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(3);
        out.extend_from_slice(&seed.to_le_bytes());
        let mut offset = (12 + table) as u32;
        let mut bodies = Vec::new();
        for (i, (name, data)) in files.iter().enumerate() {
            let fkey = 0x1234_5678u32.wrapping_add(i as u32 * 977);
            for v in [offset, data.len() as u32, fkey, name.len() as u32] {
                out.extend_from_slice(&(v ^ key).to_le_bytes());
            }
            out.extend(name.bytes().enumerate().map(|(j, b)| b ^ kb[j % 4]));
            let mut body = data.to_vec();
            crypt_body(&mut body, fkey);
            offset += body.len() as u32;
            bodies.push(body);
        }
        out.extend_from_slice(&key.to_le_bytes()); // offset 0 terminator
        for b in bodies {
            out.extend(b);
        }
        out
    }

    #[test]
    fn round_trip() {
        let files: [(&str, &[u8]); 2] =
            [("Data\\Thing.rvdata2", b"hello world!?"), ("Graphics\\A\\b.png", &[1, 2, 3])];
        let path = std::env::temp_dir().join(format!("rgx-arc-{}.rgss3a", std::process::id()));
        std::fs::write(&path, build(&files, 0xDEAD_BEEF)).unwrap();
        let arc = Archive::open(&path).unwrap();
        assert_eq!(arc.entries().len(), 2);
        assert_eq!(arc.entries()[0].name, "Data/Thing.rvdata2");
        assert_eq!(arc.read(&arc.entries()[0]).unwrap(), b"hello world!?");
        assert_eq!(arc.read(&arc.entries()[1]).unwrap(), [1, 2, 3]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_bad_magic() {
        let path = std::env::temp_dir().join(format!("rgx-bad-{}.rgss3a", std::process::id()));
        std::fs::write(&path, b"NOTANARCHIVE").unwrap();
        assert!(Archive::open(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
