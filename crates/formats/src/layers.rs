//! Extra tile layers kept beside a map: `Data/MapNNN.layers`.
//!
//! RPG Maker maps can only use the tiles of their one tileset. A layers file
//! adds tile layers that each use a tileset of their own, drawn above the
//! map's own layers. It lives next to the map (normally in a mod) so the map
//! file itself stays in the original format.
//!
//! # Format, version 1
//!
//! All numbers are little-endian.
//!
//! | size      | field                                                    |
//! |-----------|----------------------------------------------------------|
//! | 8 bytes   | magic `RGXLAYER`                                         |
//! | u32       | version, 1                                               |
//! | u32       | map width in tiles                                       |
//! | u32       | map height in tiles                                      |
//! | u32       | layer count                                              |
//!
//! then for each layer, bottom to top:
//!
//! | size      | field                                                    |
//! |-----------|----------------------------------------------------------|
//! | u32       | tileset id (index into `Data/Tilesets.rvdata2`)          |
//! | u32       | name length in bytes                                     |
//! | bytes     | name, UTF-8 (an editor label; the game ignores it)       |
//! | i16 × w·h·3 | tile ids at index `x + w * (y + h * z)`: z 0 and 1 are lower layers, z 2 the upper layer, as in the map's own `@data` without its shadow/region layer |
//!
//! Nothing may follow the last layer. Tile id 0 means "no tile" on these
//! layers. Readers reject other magics, other versions, and truncated or
//! oversized files; a later version changes the version number.

pub const MAGIC: &[u8; 8] = b"RGXLAYER";
pub const VERSION: u32 = 1;
/// Limits that keep a damaged file from asking for absurd allocations.
pub const MAX_LAYERS: usize = 256;
pub const MAX_NAME: usize = 4096;
pub const MAX_SIDE: usize = 10_000;

/// One extra layer: a tileset and its own three tile layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub tileset_id: u32,
    pub name: String,
    /// `width * height * 3` tile ids, `x + width * (y + height * z)`.
    pub tiles: Vec<i16>,
}

/// The contents of a layers file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LayerFile {
    pub width: usize,
    pub height: usize,
    pub layers: Vec<Layer>,
}

impl LayerFile {
    pub fn to_bytes(&self) -> Vec<u8> {
        let cells = self.width * self.height * 3;
        let mut b = Vec::with_capacity(24 + self.layers.len() * (8 + cells * 2));
        b.extend_from_slice(MAGIC);
        for v in [VERSION, self.width as u32, self.height as u32, self.layers.len() as u32] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for l in &self.layers {
            b.extend_from_slice(&l.tileset_id.to_le_bytes());
            b.extend_from_slice(&(l.name.len() as u32).to_le_bytes());
            b.extend_from_slice(l.name.as_bytes());
            for i in 0..cells {
                b.extend_from_slice(&l.tiles.get(i).copied().unwrap_or(0).to_le_bytes());
            }
        }
        b
    }

    pub fn parse(bytes: &[u8]) -> Result<LayerFile, String> {
        let mut r = Reader { b: bytes, at: 0 };
        if r.take(8)? != MAGIC {
            return Err("not a layers file (bad magic)".into());
        }
        let version = r.u32()?;
        if version != VERSION {
            return Err(format!("unsupported layers file version {version} (this build reads {VERSION})"));
        }
        let (width, height, count) = (r.u32()? as usize, r.u32()? as usize, r.u32()? as usize);
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(format!("bad map size {width}x{height}"));
        }
        if count > MAX_LAYERS {
            return Err(format!("too many layers ({count})"));
        }
        let cells = width * height * 3;
        let mut layers = Vec::with_capacity(count);
        for i in 0..count {
            let tileset_id = r.u32()?;
            let len = r.u32()? as usize;
            if len > MAX_NAME {
                return Err(format!("layer {i}: name too long ({len} bytes)"));
            }
            let name = String::from_utf8(r.take(len)?.to_vec()).map_err(|_| format!("layer {i}: name is not UTF-8"))?;
            let raw = r.take(cells * 2).map_err(|_| format!("layer {i}: tile data is cut short"))?;
            let tiles = raw.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            layers.push(Layer { tileset_id, name, tiles });
        }
        if r.at != bytes.len() {
            return Err(format!("{} unexpected bytes after the last layer", bytes.len() - r.at));
        }
        Ok(LayerFile { width, height, layers })
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len()).ok_or("file is cut short")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
}

/// Copies `tiles` of a `w` x `h` layer into a `nw` x `nh` one, cropping or
/// padding with empty tiles (for a map resized since the file was written).
pub fn fit(tiles: &[i16], w: usize, h: usize, nw: usize, nh: usize) -> Vec<i16> {
    let mut out = vec![0i16; nw * nh * 3];
    for z in 0..3 {
        for y in 0..h.min(nh) {
            for x in 0..w.min(nw) {
                out[x + nw * (y + nh * z)] = tiles.get(x + w * (y + h * z)).copied().unwrap_or(0);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> LayerFile {
        let (w, h) = (3, 2);
        let mut a = vec![0i16; w * h * 3];
        a[0] = 2816;
        a[5] = -1;
        a[w * h * 2 + 1] = 300;
        LayerFile {
            width: w,
            height: h,
            layers: vec![
                Layer { tileset_id: 4, name: "Forest – 森".into(), tiles: a },
                Layer { tileset_id: 9, name: String::new(), tiles: vec![7; w * h * 3] },
            ],
        }
    }

    #[test]
    fn round_trip() {
        let f = sample();
        let b = f.to_bytes();
        assert_eq!(&b[..8], MAGIC);
        assert_eq!(b.len(), 24 + (8 + "Forest – 森".len() + 36) + (8 + 36));
        assert_eq!(LayerFile::parse(&b).unwrap(), f);
        let empty = LayerFile { width: 5, height: 5, layers: vec![] };
        assert_eq!(LayerFile::parse(&empty.to_bytes()).unwrap(), empty);
    }

    #[test]
    fn rejects_bad_files() {
        let good = sample().to_bytes();
        assert!(LayerFile::parse(b"").is_err());
        assert!(LayerFile::parse(b"RGXLAYEX\x01\0\0\0").unwrap_err().contains("magic"));
        let mut v2 = good.clone();
        v2[8] = 2;
        assert!(LayerFile::parse(&v2).unwrap_err().contains("version 2"));
        for cut in [9, 23, 24, 30, good.len() - 1] {
            assert!(LayerFile::parse(&good[..cut]).is_err(), "cut at {cut}");
        }
        let mut long = good.clone();
        long.push(0);
        assert!(LayerFile::parse(&long).unwrap_err().contains("unexpected"));
        let mut many = good.clone();
        many[20..24].copy_from_slice(&100_000u32.to_le_bytes());
        assert!(LayerFile::parse(&many).is_err());
        let mut huge = good.clone();
        huge[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(LayerFile::parse(&huge).is_err());
        let mut name = good;
        name[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(LayerFile::parse(&name).is_err());
        // Random garbage never panics.
        let mut seed = 12345u32;
        for n in 0..200 {
            let mut g: Vec<u8> = MAGIC.to_vec();
            g.extend_from_slice(&1u32.to_le_bytes());
            for _ in 0..n {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                g.push((seed >> 16) as u8);
            }
            let _ = LayerFile::parse(&g);
        }
    }

    #[test]
    fn fit_crops_and_pads() {
        // 2x2 layer, values encode (x, y, z).
        let t: Vec<i16> = (0..12).map(|i| i as i16 + 1).collect();
        let big = fit(&t, 2, 2, 3, 1);
        assert_eq!(big.len(), 9);
        assert_eq!(&big[0..3], &[1, 2, 0]);
        assert_eq!(&big[3..6], &[5, 6, 0]);
        assert_eq!(&big[6..9], &[9, 10, 0]);
    }
}
