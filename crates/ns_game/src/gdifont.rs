//! Interface text drawn the way the original drew it: GDI bitmaps.
//!
//! NetStorm creates its fonts with `CreateFontA` (`initFonts`): a positive height, which GDI takes as the
//! cell height (ascent + descent), weight 400 or 700, `OUT_TT_ONLY_PRECIS`
//! and default quality, which on the Windows of 1997 meant no
//! antialiasing. Each glyph is drawn once with GDI and cached as a
//! one-colour bitmap (`.chfnt`, `makeWindowsFontData`):
//! the glyph is drawn at x = -A into a cell B + 1 wide, so its ink starts
//! at the cell's left edge, and the width table becomes B + C. Strings are
//! drawn glyph by glyph (`drawCachedFontString`): each cell at
//! the pen, which then moves on by B + C. A glyph's A is thus dropped: a
//! bold `t` or `y` (A = -1) sits a pixel further right than GDI would put
//! it, and a bold 20-pixel `1` (A = 1) a pixel further left. GDI hints
//! TrueType outlines to whole pixels per em and rounds the widths, so its
//! glyphs differ from an unhinted rasteriser's by a pixel here and there
//! and its strings are narrower: "Host greets the battle" in 14-pixel
//! Arial is 107 pixels wide this way and 117 unhinted.
//!
//! On Windows this module asks GDI for the same fonts (non-antialiased
//! quality, so the result does not depend on the ClearType setting) and
//! renders each text element to an image. Elsewhere [`render`] returns
//! `None` and the interface falls back to Bevy's text.

use crate::gump::{Align, Face};

/// A rendered text block, RGBA8, top-down.
pub struct Bitmap {
    pub w: u32,
    pub h: u32,
    /// Rows from the top to the first line's baseline (`tmAscent`).
    pub ascent: u32,
    /// The text's width as the original measured it: the widest line's
    /// width (the sum of its glyphs' B + C), plus one column for the shadow.
    /// The bitmap is wider by the overhang padding.
    pub advance: u32,
    pub rgba: Vec<u8>,
}

/// What a text element is drawn with.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Style {
    pub face: Face,
    /// GDI cell height in pixels.
    pub cell: i32,
    pub bold: bool,
}

impl Style {
    /// The cell height of a face drawn at em size `size`: the em is 2048 font
    /// units and the cell is usWinAscent + usWinDescent (Arial 2288, Times
    /// New Roman 2268, Courier New 2320).
    pub fn from_em(face: Face, size: f32, bold: bool) -> Self {
        let units = match face {
            Face::Sans => 2288.0,
            Face::Serif => 2268.0,
            Face::Mono => 2320.0,
        };
        Style { face, cell: (size * units / 2048.0).round() as i32, bold }
    }
}

/// Renders `spans` in `style`, wrapped at `wrap` pixels when given, each
/// line aligned within the block, with an optional one-pixel drop shadow
/// (the `TC` shadow flag, offset 1,1).
pub fn render(spans: &[(String, [u8; 4])], style: &Style, wrap: Option<u32>, align: Align, shadow: Option<[u8; 4]>) -> Option<Bitmap> {
    imp::render(spans, style, wrap, align, shadow)
}

/// The size `render` would give `spans` (the widest line as the original
/// measures it, and the lines' total height), without drawing; cached.
pub fn measure(spans: &[(String, [u8; 4])], style: &Style, wrap: Option<u32>) -> Option<(u32, u32)> {
    imp::measure(spans, style, wrap)
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn render(_: &[(String, [u8; 4])], _: &Style, _: Option<u32>, _: Align, _: Option<[u8; 4]>) -> Option<Bitmap> {
        None
    }
    pub fn measure(_: &[(String, [u8; 4])], _: &Style, _: Option<u32>) -> Option<(u32, u32)> {
        None
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::Mutex;

    type Hdc = *mut c_void;
    type Hgdi = *mut c_void;

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_ppm: i32,
        y_ppm: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[repr(C)]
    struct Size {
        cx: i32,
        cy: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct TextMetricW {
        height: i32,
        ascent: i32,
        descent: i32,
        internal_leading: i32,
        external_leading: i32,
        ave_char_width: i32,
        max_char_width: i32,
        weight: i32,
        overhang: i32,
        digitized_aspect_x: i32,
        digitized_aspect_y: i32,
        first_char: u16,
        last_char: u16,
        default_char: u16,
        break_char: u16,
        italic: u8,
        underlined: u8,
        struck_out: u8,
        pitch_and_family: u8,
        char_set: u8,
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
        fn DeleteDC(hdc: Hdc) -> i32;
        fn CreateDIBSection(hdc: Hdc, info: *const BitmapInfoHeader, usage: u32, bits: *mut *mut c_void, section: *mut c_void, offset: u32) -> Hgdi;
        fn SelectObject(hdc: Hdc, obj: Hgdi) -> Hgdi;
        fn DeleteObject(obj: Hgdi) -> i32;
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strike_out: u32,
            char_set: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_and_family: u32,
            face: *const u16,
        ) -> Hgdi;
        fn SetBkMode(hdc: Hdc, mode: i32) -> i32;
        fn SetTextColor(hdc: Hdc, color: u32) -> u32;
        fn TextOutW(hdc: Hdc, x: i32, y: i32, s: *const u16, n: i32) -> i32;
        fn GetTextExtentPoint32W(hdc: Hdc, s: *const u16, n: i32, size: *mut Size) -> i32;
        fn GetTextMetricsW(hdc: Hdc, tm: *mut TextMetricW) -> i32;
        fn GdiFlush() -> i32;
        fn GetCharABCWidthsW(hdc: Hdc, first: u32, last: u32, abc: *mut [i32; 3]) -> i32;
    }

    const OUT_TT_ONLY_PRECIS: u32 = 7;
    const NONANTIALIASED_QUALITY: u32 = 3;
    const TRANSPARENT: i32 = 1;

    /// Font handles by style, created once (GDI objects are process-wide).
    static FONTS: Mutex<Option<HashMap<Style, usize>>> = Mutex::new(None);

    fn font(style: &Style) -> Hgdi {
        let mut g = FONTS.lock().unwrap_or_else(|e| e.into_inner());
        let map = g.get_or_insert_with(HashMap::new);
        let h = *map.entry(style.clone()).or_insert_with(|| {
            let face = match style.face {
                Face::Sans => "Arial",
                Face::Serif => "Times New Roman",
                Face::Mono => "Courier New",
            };
            let wide: Vec<u16> = face.encode_utf16().chain(Some(0)).collect();
            let weight = if style.bold { 700 } else { 400 };
            // SAFETY: plain GDI call with a NUL-terminated face name.
            unsafe { CreateFontW(style.cell, 0, 0, 0, weight, 0, 0, 0, 0, OUT_TT_ONLY_PRECIS, 0, NONANTIALIASED_QUALITY, 0, wide.as_ptr()) as usize }
        });
        h as Hgdi
    }

    /// A memory DC with the style's font selected.
    struct Dc {
        dc: Hdc,
    }

    impl Dc {
        fn new(style: &Style) -> Option<Self> {
            // SAFETY: creating a memory DC compatible with the screen.
            let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
            if dc.is_null() {
                return None;
            }
            let f = font(style);
            if f.is_null() {
                // SAFETY: `dc` was created above.
                unsafe { DeleteDC(dc) };
                return None;
            }
            // SAFETY: both handles are valid.
            unsafe { SelectObject(dc, f) };
            Some(Dc { dc })
        }
        /// A glyph's ABC widths (`GetCharABCWidths`), or its plain
        /// advance as B for a glyph the font cannot give them for.
        fn abc(&self, c: u16) -> [i32; 3] {
            let mut abc = [0i32; 3];
            // SAFETY: `abc` is an ABC struct (three ints) for one glyph.
            if unsafe { GetCharABCWidthsW(self.dc, c as u32, c as u32, &mut abc) } == 0 {
                let mut sz = Size { cx: 0, cy: 0 };
                // SAFETY: one UTF-16 unit.
                unsafe { GetTextExtentPoint32W(self.dc, &c, 1, &mut sz) };
                abc = [0, sz.cx, 0];
            }
            abc
        }
        /// A string's width as the original's glyph cache measures it: the
        /// sum of each glyph's B + C (`makeWindowsFontData` replaces the
        /// `GetCharWidth` table with B + C).
        fn width(&self, s: &[u16]) -> i32 {
            s.iter().map(|&c| { let [_, b, c] = self.abc(c); b + c }).sum()
        }
        fn metrics(&self) -> TextMetricW {
            let mut tm = TextMetricW::default();
            // SAFETY: `tm` is a properly sized TEXTMETRICW.
            unsafe { GetTextMetricsW(self.dc, &mut tm) };
            tm
        }
    }

    impl Drop for Dc {
        fn drop(&mut self) {
            // SAFETY: the DC was created by `Dc::new`; the font stays cached.
            unsafe { DeleteDC(self.dc) };
        }
    }

    /// A piece of a line: text in one colour.
    struct Run {
        text: Vec<u16>,
        color: [u8; 4],
        width: i32,
    }

    /// Words (each with its trailing spaces) and line breaks, filled into
    /// lines greedily; each line's width without its trailing spaces.
    fn layout(dc: &Dc, spans: &[(String, [u8; 4])], wrap: Option<u32>) -> (Vec<Vec<Run>>, Vec<i32>) {
        let mut lines: Vec<Vec<Run>> = vec![Vec::new()];
        let mut line_w = 0;
        for (text, color) in spans {
            let mut word = String::new();
            let flush = |word: &mut String, lines: &mut Vec<Vec<Run>>, line_w: &mut i32| {
                if word.is_empty() {
                    return;
                }
                let u: Vec<u16> = word.encode_utf16().collect();
                let w = dc.width(&u);
                let trimmed = dc.width(&word.trim_end().encode_utf16().collect::<Vec<_>>());
                if let Some(max) = wrap {
                    if *line_w > 0 && *line_w + trimmed > max as i32 {
                        lines.push(Vec::new());
                        *line_w = 0;
                    }
                }
                lines.last_mut().unwrap().push(Run { text: u, color: *color, width: w });
                *line_w += w;
                word.clear();
            };
            for ch in text.chars() {
                match ch {
                    '\n' => {
                        flush(&mut word, &mut lines, &mut line_w);
                        lines.push(Vec::new());
                        line_w = 0;
                    }
                    ' ' => word.push(' '),
                    c => {
                        if word.ends_with(' ') {
                            flush(&mut word, &mut lines, &mut line_w);
                        }
                        word.push(c);
                    }
                }
            }
            flush(&mut word, &mut lines, &mut line_w);
        }
        // Trailing spaces do not count towards a line's width.
        let widths: Vec<i32> = lines
            .iter()
            .map(|l| {
                let full: i32 = l.iter().map(|r| r.width).sum();
                match l.last() {
                    Some(r) => {
                        let s = String::from_utf16_lossy(&r.text);
                        full - r.width + dc.width(&s.trim_end().encode_utf16().collect::<Vec<_>>())
                    }
                    None => 0,
                }
            })
            .collect();
        (lines, widths)
    }

    /// Measured sizes by text, style and wrap.
    static MEASURED: Mutex<Option<HashMap<(Vec<(String, [u8; 4])>, Style, Option<u32>), Option<(u32, u32)>>>> = Mutex::new(None);

    pub fn measure(spans: &[(String, [u8; 4])], style: &Style, wrap: Option<u32>) -> Option<(u32, u32)> {
        let key = (spans.to_vec(), style.clone(), wrap);
        if let Some(hit) = MEASURED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&key)) {
            return *hit;
        }
        let made = Dc::new(style).map(|dc| {
            let line_h = dc.metrics().height.max(1);
            let (lines, widths) = layout(&dc, spans, wrap);
            (widths.iter().copied().max().unwrap_or(0).max(0) as u32, (line_h * lines.len() as i32) as u32)
        });
        let mut g = MEASURED.lock().unwrap_or_else(|e| e.into_inner());
        let map = g.get_or_insert_with(HashMap::new);
        if map.len() > 8192 {
            map.clear();
        }
        map.insert(key, made);
        made
    }

    pub fn render(spans: &[(String, [u8; 4])], style: &Style, wrap: Option<u32>, align: Align, shadow: Option<[u8; 4]>) -> Option<Bitmap> {
        let dc = Dc::new(style)?;
        let tm = dc.metrics();
        let line_h = tm.height.max(1);

        let (lines, widths) = layout(&dc, spans, wrap);
        let block_w = widths.iter().copied().max().unwrap_or(0).max(1);
        // Italic and some bold glyphs overhang their advance a little.
        let pad = tm.overhang.max(0) + 2;
        let (w, h) = (block_w + pad, line_h * lines.len() as i32);
        if h <= 0 {
            return None;
        }

        // Draw every run in a colour that identifies it: GDI's
        // non-antialiased output only ever writes that exact colour.
        let info = BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: w,
            height: -h,
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: a top-down 32-bit DIB section of w x h pixels.
        let bmp = unsafe { CreateDIBSection(dc.dc, &info, 0, &mut bits, std::ptr::null_mut(), 0) };
        if bmp.is_null() || bits.is_null() {
            return None;
        }
        // SAFETY: selecting the DIB into our DC; it is zeroed (black).
        let old = unsafe { SelectObject(dc.dc, bmp) };
        unsafe { SetBkMode(dc.dc, TRANSPARENT) };
        let mut colors: Vec<[u8; 4]> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let mut x = match align {
                Align::Left => 0,
                Align::Center | Align::Button => (block_w - widths[i]) / 2,
                Align::Right => block_w - widths[i],
            };
            for run in line {
                colors.push(run.color);
                let id = colors.len() as u32;
                // SAFETY: setting the DC's text colour.
                unsafe { SetTextColor(dc.dc, id) };
                // Glyph by glyph, as `drawCachedFontString` draws the cache:
                // each glyph's ink starts at the pen (it was cached drawn at
                // -A) and the pen moves on by B + C.
                for &c in &run.text {
                    let [a, b, cc] = dc.abc(c);
                    // SAFETY: drawing one UTF-16 unit into our DIB.
                    unsafe { TextOutW(dc.dc, x - a, i as i32 * line_h, &c, 1) };
                    x += b + cc;
                }
            }
        }
        unsafe { GdiFlush() };
        // SAFETY: the DIB holds w*h BGRA pixels until it is deleted below.
        let px = unsafe { std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize) };
        let id_at = |x: i32, y: i32| -> Option<usize> {
            if x < 0 || y < 0 || x >= w || y >= h {
                return None;
            }
            let i = ((y * w + x) * 4) as usize;
            // COLORREF 0x00BBGGRR lands as B, G, R in memory.
            let id = px[i + 2] as usize | (px[i + 1] as usize) << 8 | (px[i] as usize) << 16;
            (id > 0 && id <= colors.len()).then(|| id - 1)
        };
        let (ow, oh) = if shadow.is_some() { (w + 1, h + 1) } else { (w, h) };
        let mut rgba = vec![0u8; (ow * oh * 4) as usize];
        for y in 0..oh {
            for x in 0..ow {
                let o = ((y * ow + x) * 4) as usize;
                if let Some(id) = id_at(x, y) {
                    rgba[o..o + 4].copy_from_slice(&colors[id]);
                } else if let (Some(s), Some(_)) = (shadow, id_at(x - 1, y - 1)) {
                    rgba[o..o + 4].copy_from_slice(&s);
                }
            }
        }
        // SAFETY: restoring the DC's bitmap and freeing ours.
        unsafe {
            SelectObject(dc.dc, old);
            DeleteObject(bmp);
        }
        let advance = (block_w + i32::from(shadow.is_some())).max(0) as u32;
        Some(Bitmap { w: ow as u32, h: oh as u32, ascent: tm.ascent.max(0) as u32, advance, rgba })
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// The ink of a rendered string: (width, height) of its bounding box.
    fn ink(b: &Bitmap) -> (u32, u32) {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..b.h {
            for x in 0..b.w {
                if b.rgba[((y * b.w + x) * 4 + 3) as usize] > 0 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        (x1 + 1 - x0, y1 + 1 - y0)
    }

    #[test]
    fn gdi_matches_the_original_font_slots() {
        let white = [255, 255, 255, 255];
        // Font slot 3: 20-pixel cell, bold. Digits are 12 pixels tall.
        let s = Style { face: Face::Sans, cell: 20, bold: true };
        let b = render(&[("1460".into(), white)], &s, None, Align::Left, None).expect("GDI");
        assert_eq!(ink(&b), (34, 12));
        // "11500" as the retail bar shows it (a 1997 screenshot): each `1`
        // has A = 1, which the glyph cache drops, so the ones are 8 pixels
        // apart instead of GDI's 9 and the ink is 42 pixels wide, not 43.
        let b = render(&[("11500".into(), white)], &s, None, Align::Left, None).expect("GDI");
        assert_eq!(ink(&b), (42, 12));
        let col = |b: &Bitmap, x: u32| (0..b.h).any(|y| b.rgba[((y * b.w + x) * 4 + 3) as usize] > 0);
        let starts: Vec<u32> = (0..b.w).filter(|&x| col(&b, x) && (x == 0 || !col(&b, x - 1))).collect();
        assert_eq!(starts, [0, 8, 16, 25, 34]);
        // Font slot 5: 14-pixel cell, regular, as in the Chat Window.
        let s = Style::from_em(Face::Sans, 12.5, false);
        assert_eq!(s.cell, 14);
        let b = render(&[("Host greets the battle".into(), white)], &s, None, Align::Left, None).expect("GDI");
        // Five `t`s with A = -1, each a pixel wider than GDI draws them.
        assert_eq!(ink(&b), (107, 10));
        // Bold 14: "Multiplayer" (with `t` and `y`, A = -1) is 63 pixels
        // wide, two more than GDI's own 61, which centres it on its title
        // button as the retail capture shows it.
        let s = Style::from_em(Face::Sans, 12.5, true);
        let b = render(&[("Multiplayer".into(), white)], &s, None, Align::Left, None).expect("GDI");
        assert_eq!(b.advance, 63);
    }
}
