//! `d/_shapes.shp`: every sprite of the game, pre-encoded per type.
//!
//! The file starts with 101 back-to-back bank directories, one per entry of
//! the original's type-name table ([`SHAPE_BANK_TYPES`]). The type parser
//! (RiftType.cpp) hands each loaded type the next 4-byte-aligned
//! `"1.10"` bank, so the order of that table is the mapping.
//!
//! ```text
//! bank:  "1.10"  u32 count  { u32 offset_from_bank_start, u32 0 } * count
//! frame: u16 dy, u16 dx, u16 hot_y, u16 hot_x,
//!        i32 x0, i32 y0, i32 x1, i32 y1     // bounds relative to the hotspot
//!        rows y0..=y1 of opcodes:
//!          00        end of row
//!          01 n      skip n transparent pixels
//!          2n (even) run: n copies of the next byte
//!          2n+1      literal: the next n bytes
//! ```
//!
//! The opcode semantics come from the original palette-remap pass
//! and encoder. A fully transparent frame keeps
//! the encoder's `0x7FFFFFFF` min/max sentinels and decodes as empty.
//! Banks with twice as many entries as frame lines store the primary images
//! first and the secondary (shadow / alternate) images second.

use crate::FormatError;

/// Type names in `_shapes.shp` bank order (as in NetStorm 10.37).
pub const SHAPE_BANK_TYPES: [&str; 101] = [
    "dude", "sunArcher", "sunAviary", "sunFlyer", "banner", "windBattery", "rainBattery",
    "thunderBattery", "sunBlocker", "thunderBlocker", "blankMissile", "bolt", "bridge", "sunDisc",
    "emptyGeyser", "sunFactory", "windFactory", "rainFactory", "thunderFactory", "residence",
    "fencemark", "flag", "fortGump", "icon", "island", "islandStalag", "playerBanner", "isle",
    "isleBig", "geyserBrightener", "treeTwo", "treeThree", "fringe", "mana", "range", "manabolt",
    "flare", "puzzlePiece", "playerIsland", "battleIsland", "particlePlaceHolder", "sunBalloon",
    "buried", "bombExplodeSmall", "bombExplodeMedium", "bombExplodeLarge", "bombHeal",
    "bombInvisible", "bombParalyze", "bombHardener", "bombTreason", "edgeFarm", "geyser",
    "windVortex", "rainVortex", "thunderVortex", "outpost", "mcloud", "sunCannon", "rainCannon",
    "rainCannonMissile", "thunderCannon", "thunderCannonMissile", "sunWalker", "teleportEffect",
    "bulf", "sunFence", "windWalker", "windFlyer", "windAviary", "windArcher", "windBalloon",
    "windBlocker", "rainAviary", "rainFlyer", "rainFence", "rainBalloon", "rainBlocker",
    "thunderArcher", "thunderFence", "growingRainBlocker", "platform", "player", "mog", "nugget",
    "bridgeConnector", "rainWalker", "noIsland", "priest", "lightning", "anim", "challengeIsland",
    "fakeThreeByThreeSurface", "sunFlyerBomb", "altar", "dais", "rune", "forceField",
    "bombSpecialOne", "daisExtraFrames", "fenceShield",
];

/// A decoded 8-bit sprite. `pixels` holds palette indices; `mask` marks
/// opaque pixels (index 0 is a real colour, so transparency is separate).
#[derive(Debug, Clone, Default)]
pub struct Frame {
    /// Left/top of the bitmap relative to the anchor (hotspot) point.
    pub x0: i32,
    pub y0: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub mask: Vec<bool>,
    /// The canvas the frame was cut from, as the header gives it: its last
    /// column and row (`dx`, `dy`) and the hotspot inside it. The bitmap
    /// covers canvas columns `hot_x + x0 ..` and rows `hot_y + y0 ..`. The
    /// gumps that show a type at a reduced size (`CanonGump`) fit and
    /// centre this canvas, not the bitmap.
    pub canvas_x1: u16,
    pub canvas_y1: u16,
    pub hot_x: u16,
    pub hot_y: u16,
    /// A point the game places things by, in pixels from the frame's
    /// object: the last two words of the 36-byte record before each frame
    /// in `_shapes.shp` (read as `frame - 4` and `frame - 2` by
    /// `DaisType::getRunePos` and `getWalkPos`, for where a rune stands and the Priest chants).
    pub point: (i16, i16),
}

impl Frame {
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub fn get(&self, x: u32, y: u32) -> Option<u8> {
        let i = (y * self.width + x) as usize;
        self.mask[i].then_some(self.pixels[i])
    }

    /// RGBA8 conversion with a 256-colour palette.
    pub fn to_rgba(&self, palette: &crate::palette::Palette) -> Vec<u8> {
        let mut out = vec![0u8; self.pixels.len() * 4];
        for (i, (&p, &m)) in self.pixels.iter().zip(&self.mask).enumerate() {
            if m {
                let [r, g, b] = palette.rgb(p);
                out[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct ShapeBank {
    pub type_name: String,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone)]
pub struct ShapeFile {
    pub banks: Vec<ShapeBank>,
}

fn rd_u32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn rd_i32(d: &[u8], at: usize) -> Option<i32> {
    rd_u32(d, at).map(|v| v as i32)
}

/// Decodes one frame at `at`.
pub fn decode_frame(d: &[u8], at: usize) -> Result<Frame, FormatError> {
    let bad = |m: &str| FormatError::new("shape", format!("frame at {at:#x}: {m}"));
    let rd16 = |o: usize| d.get(at + o..at + o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let (canvas_y1, canvas_x1, hot_y, hot_x) = match (rd16(0), rd16(2), rd16(4), rd16(6)) {
        (Some(a), Some(b), Some(c), Some(e)) => (a, b, c, e),
        _ => return Err(bad("truncated header")),
    };
    let x0 = rd_i32(d, at + 8).ok_or_else(|| bad("truncated header"))?;
    let y0 = rd_i32(d, at + 12).ok_or_else(|| bad("truncated header"))?;
    let x1 = rd_i32(d, at + 16).ok_or_else(|| bad("truncated header"))?;
    let y1 = rd_i32(d, at + 20).ok_or_else(|| bad("truncated header"))?;
    let w = x1 as i64 - x0 as i64 + 1;
    let h = y1 as i64 - y0 as i64 + 1;
    // Sentinel bounds (0x7FFFFFFF..-0x7FFFFFFF) mean "no opaque pixels".
    if w <= 0 || h <= 0 || w > 4096 || h > 4096 || x0.abs() > 0x4000_0000 || y0.abs() > 0x4000_0000 {
        return Ok(Frame::default());
    }
    let (w, h) = (w as usize, h as usize);
    let mut pixels = vec![0u8; w * h];
    let mut mask = vec![false; w * h];
    let mut i = at + 24;
    let byte = |i: usize| d.get(i).copied().ok_or_else(|| bad("truncated pixel data"));
    for y in 0..h {
        let mut x = 0usize;
        loop {
            let op = byte(i)?;
            i += 1;
            if op == 0 {
                break;
            }
            if op == 1 {
                x += byte(i)? as usize;
                i += 1;
                continue;
            }
            let n = (op >> 1) as usize;
            if x + n > w {
                return Err(bad("row overflow"));
            }
            let row = y * w + x;
            if op & 1 == 1 {
                let src = d.get(i..i + n).ok_or_else(|| bad("truncated literal"))?;
                pixels[row..row + n].copy_from_slice(src);
                i += n;
            } else {
                let c = byte(i)?;
                i += 1;
                pixels[row..row + n].fill(c);
            }
            mask[row..row + n].fill(true);
            x += n;
        }
    }
    Ok(Frame { x0, y0, width: w as u32, height: h as u32, pixels, mask, canvas_x1, canvas_y1, hot_x, hot_y, point: (0, 0) })
}

impl ShapeFile {
    pub fn parse(d: &[u8]) -> Result<Self, FormatError> {
        let mut banks = Vec::new();
        let mut p = 0usize;
        while d.get(p..p + 4) == Some(b"1.10") {
            let n = rd_u32(d, p + 4).ok_or_else(|| FormatError::new("shape", "truncated bank"))? as usize;
            if n > 100_000 {
                return Err(FormatError::new("shape", "implausible bank size"));
            }
            let mut frames = Vec::with_capacity(n);
            for k in 0..n {
                let off = rd_u32(d, p + 8 + k * 8).ok_or_else(|| FormatError::new("shape", "truncated bank table"))?;
                let at = p + off as usize;
                let mut f = decode_frame(d, at)?;
                if let Some(b) = at.checked_sub(4).and_then(|a| d.get(a..at)) {
                    f.point = (i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]]));
                }
                frames.push(f);
            }
            let type_name = SHAPE_BANK_TYPES.get(banks.len()).copied().unwrap_or("unknown").to_string();
            banks.push(ShapeBank { type_name, frames });
            p += 8 + n * 8;
        }
        if banks.is_empty() {
            return Err(FormatError::new("shape", "no \"1.10\" banks found"));
        }
        Ok(Self { banks })
    }

    pub fn bank(&self, type_name: &str) -> Option<&ShapeBank> {
        self.banks.iter().find(|b| b.type_name.eq_ignore_ascii_case(type_name))
    }
}

impl ShapeBank {
    /// Primary image of frame line `line`, given how many lines the type has.
    pub fn primary(&self, line: usize) -> Option<&Frame> {
        self.frames.get(line)
    }
    /// Secondary (shadow) image of frame line `line`, when the bank has one.
    pub fn secondary(&self, line: usize, lines: usize) -> Option<&Frame> {
        if self.frames.len() >= lines * 2 {
            self.frames.get(lines + line)
        } else {
            None
        }
    }
}

/// Encodes a frame back into the original opcode stream (used by mod tools
/// to add new sprites). Produces data `decode_frame` reads identically.
pub fn encode_frame(f: &Frame) -> Vec<u8> {
    let mut out = Vec::new();
    let (x1, y1) = (f.x0 + f.width as i32 - 1, f.y0 + f.height as i32 - 1);
    // A frame read from the game keeps its canvas; a new one gets the
    // smallest canvas that holds the bitmap and its hotspot.
    let canvas = if f.canvas_x1 | f.canvas_y1 | f.hot_x | f.hot_y != 0 {
        [f.canvas_y1, f.canvas_x1, f.hot_y, f.hot_x]
    } else {
        [(f.height.saturating_sub(1)) as u16, (f.width.saturating_sub(1)) as u16, (-f.y0).max(0) as u16, (-f.x0).max(0) as u16]
    };
    for v in canvas {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in [f.x0, f.y0, x1, y1] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let w = f.width as usize;
    for y in 0..f.height as usize {
        let row = &f.pixels[y * w..y * w + w];
        let m = &f.mask[y * w..y * w + w];
        let mut x = 0;
        while x < w {
            if !m[x] {
                let s = x;
                while x < w && !m[x] && x - s < 255 {
                    x += 1;
                }
                out.extend_from_slice(&[1, (x - s) as u8]);
                continue;
            }
            // run if >= 3 equal pixels
            let c = row[x];
            let mut r = x;
            while r < w && m[r] && row[r] == c && r - x < 127 {
                r += 1;
            }
            if r - x >= 3 {
                out.extend_from_slice(&[((r - x) << 1) as u8, c]);
                x = r;
                continue;
            }
            let s = x;
            while x < w && m[x] && x - s < 127 {
                let c = row[x];
                let run = (x..w).take_while(|&k| m[k] && row[k] == c).count();
                if run >= 3 && x > s {
                    break;
                }
                x += 1;
            }
            out.push((((x - s) << 1) | 1) as u8);
            out.extend_from_slice(&row[s..x]);
        }
        out.push(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_frame() {
        let w = 9;
        let h = 3;
        let mut pixels = vec![0u8; w * h];
        let mut mask = vec![false; w * h];
        for (i, p) in pixels.iter_mut().enumerate() {
            *p = if i % 7 < 4 { 5 } else { i as u8 };
            mask[i] = i % 5 != 0;
        }
        let f = Frame { x0: -4, y0: -2, width: w as u32, height: h as u32, pixels, mask, ..Default::default() };
        let enc = encode_frame(&f);
        let g = decode_frame(&enc, 0).unwrap();
        assert_eq!((g.x0, g.y0, g.width, g.height), (f.x0, f.y0, f.width, f.height));
        assert_eq!(g.mask, f.mask);
        for i in 0..w * h {
            if f.mask[i] {
                assert_eq!(g.pixels[i], f.pixels[i]);
            }
        }
    }

    #[test]
    fn decodes_original_sample() {
        // First row of a 15-row frame from bank "dude": skip 2, run 2 x 0x18.
        let mut d = Vec::new();
        for v in [15u16, 9, 14, 4] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for v in [-3i32, 0, 2, 0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&[1, 2, 4, 0x18, 0]);
        let f = decode_frame(&d, 0).unwrap();
        assert_eq!((f.width, f.height), (6, 1));
        assert_eq!(f.get(1, 0), None);
        assert_eq!(f.get(2, 0), Some(0x18));
        assert_eq!(f.get(3, 0), Some(0x18));
        assert_eq!(f.get(4, 0), None);
    }
}
