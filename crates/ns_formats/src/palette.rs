//! 256-colour palettes.
//!
//! * `.col` (inside the archive): 8-byte header `08 03 00 00 23 b1 00 00`
//!   followed by 256 RGB triples (the original loader accepts 0x308 bytes,
//!   or 0x400 bytes of BGRX; see `ns_screen_init_palette`).
//! * GIF global colour tables. The game palette is `d/gifcloud.col` (the
//!   `battlePal`/`fortPal`/`chalPal` of `setup.cfg`); the per-theme names the
//!   executable keeps (`sunny.col`, `rainy.col`, ...) are not on the CD, and
//!   the older sky images (`d/sunny.gif`, `d/cloudy.gif`) carry the palette
//!   the sprites were drawn with before the switch to `gifcloud`.

use crate::FormatError;

#[derive(Clone, PartialEq, Eq)]
pub struct Palette(pub [[u8; 3]; 256]);

impl std::fmt::Debug for Palette {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Palette({:?}..)", &self.0[..4])
    }
}

impl Palette {
    pub fn rgb(&self, i: u8) -> [u8; 3] {
        self.0[i as usize]
    }

    pub fn from_col(d: &[u8]) -> Result<Self, FormatError> {
        let mut p = [[0u8; 3]; 256];
        match d.len() {
            0x308 => {
                for (i, c) in p.iter_mut().enumerate() {
                    c.copy_from_slice(&d[8 + i * 3..11 + i * 3]);
                }
            }
            0x400 => {
                for (i, c) in p.iter_mut().enumerate() {
                    *c = [d[i * 4 + 2], d[i * 4 + 1], d[i * 4]];
                }
            }
            n => return Err(FormatError::new("palette", format!("unexpected .col size {n:#x}"))),
        }
        Ok(Self(p))
    }

    pub fn from_gif(d: &[u8]) -> Result<Self, FormatError> {
        if d.len() < 13 || !(d.starts_with(b"GIF87a") || d.starts_with(b"GIF89a")) {
            return Err(FormatError::new("palette", "not a GIF"));
        }
        let flags = d[10];
        if flags & 0x80 == 0 {
            return Err(FormatError::new("palette", "GIF has no global colour table"));
        }
        let n = 2usize << (flags & 7);
        let table = d
            .get(13..13 + n * 3)
            .ok_or_else(|| FormatError::new("palette", "truncated colour table"))?;
        let mut p = [[0u8; 3]; 256];
        for (i, c) in table.chunks_exact(3).enumerate().take(256) {
            p[i].copy_from_slice(c);
        }
        Ok(Self(p))
    }

    pub fn grayscale() -> Self {
        let mut p = [[0u8; 3]; 256];
        for (i, c) in p.iter_mut().enumerate() {
            *c = [i as u8; 3];
        }
        Self(p)
    }
}

/// A decoded GIF image as palette indices plus its own palette.
#[derive(Debug, Clone)]
pub struct IndexedImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub palette: Palette,
}

impl IndexedImage {
    pub fn decode_gif(d: &[u8]) -> Result<Self, FormatError> {
        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::Indexed);
        let mut dec = opts
            .read_info(std::io::Cursor::new(d))
            .map_err(|e| FormatError::new("gif", e.to_string()))?;
        let global = dec.global_palette().map(|p| p.to_vec());
        let (w, h) = (dec.width() as u32, dec.height() as u32);
        let frame = dec
            .read_next_frame()
            .map_err(|e| FormatError::new("gif", e.to_string()))?
            .ok_or_else(|| FormatError::new("gif", "no frames"))?;
        let table = frame.palette.clone().or(global).unwrap_or_default();
        let mut pal = [[0u8; 3]; 256];
        for (i, c) in table.chunks_exact(3).enumerate().take(256) {
            pal[i].copy_from_slice(c);
        }
        let mut pixels = vec![0u8; (w * h) as usize];
        // Frames may be smaller than the logical screen.
        for y in 0..frame.height as u32 {
            for x in 0..frame.width as u32 {
                let (dx, dy) = (x + frame.left as u32, y + frame.top as u32);
                if dx < w && dy < h {
                    pixels[(dy * w + dx) as usize] = frame.buffer[(y * frame.width as u32 + x) as usize];
                }
            }
        }
        Ok(Self { width: w, height: h, pixels, palette: Palette(pal) })
    }

    pub fn to_rgba(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|&p| {
                let [r, g, b] = self.palette.rgb(p);
                [r, g, b, 255]
            })
            .collect()
    }
}
