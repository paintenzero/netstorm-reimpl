//! Windows Help files (`help/*.HLP`), the original's Technical Help.
//!
//! The Help menu's "Technical Help" runs `techHelpExe` with `techHelpFile`
//! (`setup.cfg`: `\help\help.exe \help\readme.hlp`):
//! the Windows 95 help viewer on `README.HLP`, which jumps into `HELP.HLP`,
//! `VENDOR.HLP` and `VOCAB.HLP`. Modern Windows has no such viewer, so the
//! port reads the files itself.
//!
//! The layout is WinHelp 4's (`|SYSTEM` minor 33), as documented by
//! Manfred Winterhoff's `helpdeco` notes: an internal file system indexed
//! by a B-tree; `|TOPIC` in 4 KB blocks, each LZ77-compressed to 16 KB of
//! topic links; text compressed with the `|Phrases` table; `|CONTEXT`
//! mapping context-name hashes to topic offsets and `|TTLBTREE` naming the
//! topics; `|FONT` descriptors; and `|bmN` pictures (SHG, RLE and LZ77).

use std::collections::BTreeMap;

use crate::FormatError;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Font {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub half_points: u8,
    pub color: [u8; 3],
    /// The face name (`Arial`, `Wingdings`).
    pub face: String,
}

/// A jump or popup to a topic: in this file, or in `file`.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub file: Option<String>,
    pub hash: i32,
    pub popup: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    pub font: u16,
    pub link: Option<Link>,
}

/// One line of a topic: text, or a picture (`|bmN`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub spans: Vec<Span>,
    pub picture: Option<u16>,
}

#[derive(Debug, Clone, Default)]
pub struct Topic {
    pub title: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Top row first.
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct HelpFile {
    /// `|SYSTEM` record 1.
    pub title: String,
    pub topics: Vec<Topic>,
    pub fonts: Vec<Font>,
    pub pictures: BTreeMap<u16, Picture>,
    contexts: BTreeMap<i32, u32>,
    /// Each topic's offset, in topic order (`|TTLBTREE`).
    offsets: Vec<u32>,
}

fn err(m: impl Into<String>) -> FormatError {
    FormatError::new("hlp", m)
}

/// WinHelp's hash of a context name (`Minimum_System_Requirements`):
/// `h = h * 43 + table[c]`, case-insensitive.
pub fn context_hash(name: &str) -> i32 {
    let mut h: u32 = 0;
    for &c in name.as_bytes() {
        let v: i32 = match c {
            b'0' => 10,
            b'!' => 0x0B,
            b'.' => 0x0C,
            b'_' => 0x0D,
            b'a'..=b'z' => c as i32 - 0x50,
            _ => (c.wrapping_sub(0x30)) as i8 as i32,
        };
        h = h.wrapping_mul(43).wrapping_add(v as u32);
    }
    h as i32
}

struct Rd<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Rd<'a> {
    fn new(b: &'a [u8]) -> Self {
        Rd { b, i: 0 }
    }
    fn more(&self) -> bool {
        self.i < self.b.len()
    }
    fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.i)?;
        self.i += 1;
        Some(v)
    }
    fn u16(&mut self) -> Option<u16> {
        let s = self.b.get(self.i..self.i + 2)?;
        self.i += 2;
        Some(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        let s = self.b.get(self.i..self.i + 4)?;
        self.i += 4;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.i..self.i + n)?;
        self.i += n;
        Some(s)
    }
    /// Compressed unsigned short: one byte (even) or two, halved.
    fn cw(&mut self) -> Option<u32> {
        if self.b.get(self.i)? & 1 != 0 {
            Some(self.u16()? as u32 >> 1)
        } else {
            Some(self.u8()? as u32 >> 1)
        }
    }
    /// Compressed signed short.
    fn cs(&mut self) -> Option<i32> {
        if self.b.get(self.i)? & 1 != 0 {
            Some((self.u16()? as i32 >> 1) - 0x4000)
        } else {
            Some((self.u8()? as i32 >> 1) - 0x40)
        }
    }
    /// Compressed signed long (helpdeco's `scanlong`).
    fn cls(&mut self) -> Option<i64> {
        if self.b.get(self.i)? & 1 != 0 {
            Some((self.u32()? >> 1) as i64 - 0x4000_0000)
        } else {
            Some((self.u16()? >> 1) as i64 - 0x4000)
        }
    }
    /// Compressed long: two bytes (even) or four, halved.
    fn cl(&mut self) -> Option<u32> {
        if self.b.get(self.i)? & 1 != 0 {
            Some(self.u32()? >> 1)
        } else {
            Some(self.u16()? as u32 >> 1)
        }
    }
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// The LZ77 of WinHelp: a flag byte, then 8 items, literal bytes or
/// 12-bit back-references with a 4-bit length (+3).
pub fn lz77(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() * 2);
    let mut i = 0;
    while i < src.len() {
        let flags = src[i];
        i += 1;
        for b in 0..8 {
            if i >= src.len() {
                break;
            }
            if flags & (1 << b) != 0 {
                let Some(w) = u16_at(src, i) else { return out };
                i += 2;
                let len = (w >> 12) as usize + 3;
                let back = (w & 0xfff) as usize + 1;
                if back > out.len() {
                    return out;
                }
                let from = out.len() - back;
                for k in 0..len {
                    out.push(out[from + k]);
                }
            } else {
                out.push(src[i]);
                i += 1;
            }
        }
    }
    out
}

/// Run lengths: `n & 0x80` copies the next `n & 0x7f` bytes, otherwise the
/// next byte repeats `n` times.
fn runlen(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let n = src[i] as usize;
        i += 1;
        if n & 0x80 != 0 {
            let end = (i + (n & 0x7f)).min(src.len());
            out.extend_from_slice(&src[i..end]);
            i = end;
        } else if let Some(&v) = src.get(i) {
            out.extend(std::iter::repeat_n(v, n));
            i += 1;
        }
    }
    out
}

/// The leaf pages of a B-tree file: (data, first entry, entry count).
fn leaves(data: &[u8]) -> Vec<(usize, u16)> {
    let mut out = Vec::new();
    let (Some(page_size), Some(root), Some(levels)) = (u16_at(data, 4), u16_at(data, 26), u16_at(data, 32)) else { return out };
    let (page_size, pages) = (page_size as usize, 38);
    let mut page = root;
    for _ in 1..levels {
        match u16_at(data, pages + page as usize * page_size + 4) {
            Some(p) => page = p,
            None => return out,
        }
    }
    let mut seen = 0;
    while page != 0xffff && seen < 4096 {
        seen += 1;
        let p = pages + page as usize * page_size;
        let (Some(n), Some(next)) = (u16_at(data, p + 2), u16_at(data, p + 6)) else { break };
        out.push((p + 8, n));
        page = next;
    }
    out
}

fn cstr(b: &[u8], i: usize) -> (String, usize) {
    let end = b[i.min(b.len())..].iter().position(|&c| c == 0).map_or(b.len(), |n| i + n);
    (decode(&b[i.min(end)..end]), end + 1)
}

/// Windows-1252 text (the help files use its quotes and dashes).
fn decode(b: &[u8]) -> String {
    b.iter()
        .map(|&c| match c {
            0x91 | 0x92 => '\'',
            0x93 | 0x94 => '"',
            0x96 | 0x97 => '-',
            0x85 => '…',
            0x95 => '•',
            0x99 => '™',
            c => c as char,
        })
        .collect()
}

impl HelpFile {
    pub fn parse(d: &[u8]) -> Result<Self, FormatError> {
        if u32_at(d, 0) != Some(0x0003_5F3F) {
            return Err(err("not a Windows Help file"));
        }
        let dir = u32_at(d, 4).ok_or_else(|| err("short header"))? as usize;
        let file = |off: usize| -> Option<&[u8]> {
            let used = u32_at(d, off + 4)? as usize;
            d.get(off + 9..off + 9 + used)
        };
        let dir_data = file(dir).ok_or_else(|| err("bad directory"))?;
        let mut files: BTreeMap<String, &[u8]> = BTreeMap::new();
        for (mut q, n) in leaves(dir_data) {
            for _ in 0..n {
                let (name, e) = cstr(dir_data, q);
                let Some(off) = u32_at(dir_data, e) else { break };
                q = e + 4;
                if let Some(f) = file(off as usize) {
                    files.insert(name, f);
                }
            }
        }
        let get = |n: &str| files.get(n).copied().ok_or_else(|| err(format!("no {n}")));

        let sys = get("|SYSTEM")?;
        let minor = u16_at(sys, 2).unwrap_or(0);
        let flags = u16_at(sys, 10).unwrap_or(0);
        let mut help = HelpFile::default();
        let mut q = 12;
        while minor > 16 && q + 4 <= sys.len() {
            let (kind, size) = (u16_at(sys, q).unwrap_or(0), u16_at(sys, q + 2).unwrap_or(0) as usize);
            if kind == 1 {
                help.title = cstr(sys, q + 4).0;
            }
            q += 4 + size;
        }

        // Phrases.
        let mut phrases: Vec<Vec<u8>> = Vec::new();
        if let Ok(ph) = get("|Phrases") {
            let n = u16_at(ph, 0).unwrap_or(0) as usize;
            let head = if minor > 16 { 8 } else { 4 };
            let offs: Vec<usize> = (0..=n).filter_map(|i| u16_at(ph, head + 2 * i).map(|v| v as usize)).collect();
            let start = head + 2 * (n + 1);
            let body = if minor > 16 { lz77(ph.get(start..).unwrap_or_default()) } else { ph.get(start..).unwrap_or_default().to_vec() };
            let base = offs.first().copied().unwrap_or(0);
            for w in offs.windows(2) {
                phrases.push(body.get(w[0] - base..w[1] - base).unwrap_or_default().to_vec());
            }
        } else if files.contains_key("|PhrIndex") {
            return Err(err("Hall-compressed phrases are not supported"));
        }
        let unphrase = |s: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(s.len() * 2);
            let mut i = 0;
            while i < s.len() {
                let c = s[i];
                i += 1;
                if (1..0x10).contains(&c) && i < s.len() {
                    let idx = 256 * (c as usize - 1) + s[i] as usize;
                    i += 1;
                    if let Some(p) = phrases.get(idx / 2) {
                        out.extend_from_slice(p);
                    }
                    if idx & 1 != 0 {
                        out.push(b' ');
                    }
                } else {
                    out.push(c);
                }
            }
            out
        };

        // Fonts.
        if let Ok(f) = get("|FONT") {
            let faces = u16_at(f, 0).unwrap_or(0) as usize;
            let n = u16_at(f, 2).unwrap_or(0) as usize;
            let face_at = u16_at(f, 4).unwrap_or(0) as usize;
            let at = u16_at(f, 6).unwrap_or(0) as usize;
            let face_len = if faces > 0 { (at.saturating_sub(face_at) / faces).max(1) } else { 32 };
            for i in 0..n {
                let Some(b) = f.get(at + 11 * i..at + 11 * i + 11) else { break };
                let fi = u16_at(b, 3).unwrap_or(0) as usize;
                let face = f.get(face_at + fi * face_len..face_at + (fi + 1) * face_len).map(|s| cstr(s, 0).0).unwrap_or_default();
                help.fonts.push(Font { bold: b[0] & 1 != 0, italic: b[0] & 2 != 0, underline: b[0] & 4 != 0, half_points: b[1], color: [b[5], b[6], b[7]], face });
            }
        }

        // Topic offsets and context hashes.
        if let Ok(t) = get("|TTLBTREE") {
            for (mut q, n) in leaves(t) {
                for _ in 0..n {
                    let Some(off) = u32_at(t, q) else { break };
                    help.offsets.push(off);
                    q = cstr(t, q + 4).1;
                }
            }
        }
        if let Ok(c) = get("|CONTEXT") {
            for (q, n) in leaves(c) {
                for k in 0..n as usize {
                    if let (Some(h), Some(o)) = (u32_at(c, q + 8 * k), u32_at(c, q + 8 * k + 4)) {
                        help.contexts.insert(h as i32, o);
                    }
                }
            }
        }

        // Topic links.
        let top = get("|TOPIC")?;
        let compressed = flags == 4 || flags == 8;
        let block = if flags == 8 { 2048 } else { 4096 };
        let span = if compressed { 0x4000 } else { block };
        let dec = span - 12;
        let mut buf = Vec::new();
        for raw in top.chunks(block) {
            let body = raw.get(12..).unwrap_or_default();
            let mut b = if compressed { lz77(body) } else { body.to_vec() };
            b.resize(dec, 0);
            buf.extend_from_slice(&b);
        }
        let at = |pos: u32| -> usize { (pos as usize / span) * dec + (pos as usize % span).saturating_sub(12) };
        let mut pos = u32_at(top, 4).ok_or_else(|| err("empty |TOPIC"))?;
        let mut guard = 0;
        while pos != u32::MAX && at(pos) + 21 <= buf.len() && guard < 100_000 {
            guard += 1;
            let o = at(pos);
            let (size, len2, next, len1) = (u32_at(&buf, o).unwrap_or(0) as usize, u32_at(&buf, o + 4).unwrap_or(0) as usize, u32_at(&buf, o + 12).unwrap_or(u32::MAX), u32_at(&buf, o + 16).unwrap_or(0) as usize);
            let kind = buf[o + 20];
            let ld1 = buf.get(o + 21..o + len1).unwrap_or_default();
            let raw2 = buf.get(o + len1..o + size).unwrap_or_default();
            let ld2 = if len2 > raw2.len() { unphrase(raw2) } else { raw2.to_vec() };
            match kind {
                2 => help.topics.push(Topic { title: cstr(&ld2, 0).0, lines: Vec::new() }),
                0x20 | 0x23 => {
                    if let Some(t) = help.topics.last_mut() {
                        display(kind, ld1, &ld2, &mut t.lines);
                    }
                }
                _ => {}
            }
            if next == u32::MAX || next <= pos {
                break;
            }
            pos = next;
        }

        // Pictures.
        for (name, data) in &files {
            if let Some(n) = name.strip_prefix("|bm").and_then(|n| n.parse::<u16>().ok()) {
                if let Some(p) = picture(data) {
                    help.pictures.insert(n, p);
                }
            }
        }
        Ok(help)
    }

    /// The topic a context hash (or a topic offset within it) leads to.
    pub fn topic(&self, hash: i32) -> Option<usize> {
        let off = *self.contexts.get(&hash)?;
        let i = self.offsets.partition_point(|&o| o <= off);
        (i > 0 && i - 1 < self.topics.len()).then(|| i - 1)
    }

    /// A context hash that leads to the start of topic `i`.
    pub fn topic_hash(&self, i: usize) -> Option<i32> {
        let off = *self.offsets.get(i)?;
        self.contexts.iter().find(|(_, &o)| o == off).map(|(&h, _)| h)
    }

    pub fn topic_by_context(&self, name: &str) -> Option<usize> {
        self.topic(context_hash(name))
    }
}

/// A display or table record: paragraphs of text and pictures, the text
/// split at NULs in `ld2`, one formatting command per split.
fn display(kind: u8, ld1: &[u8], ld2: &[u8], lines: &mut Vec<Line>) -> Option<()> {
    let mut r = Rd::new(ld1);
    r.cl()?;
    if kind == 0x20 {
        r.cw()?;
    } else {
        let cols = r.u8()? as usize;
        let ty = r.u8()?;
        if ty == 0 || ty == 2 {
            r.u16()?;
        }
        r.bytes(4 * cols)?;
    }
    let texts: Vec<&[u8]> = ld2.split(|&c| c == 0).collect();
    let mut ti = 0;
    let mut font = 0u16;
    let mut link: Option<Link> = None;
    let mut cur = Line::default();
    while r.more() {
        if kind == 0x23 {
            let col = r.u16()? as i16;
            if col == -1 {
                break;
            }
            r.bytes(4)?;
        }
        r.bytes(4)?; // unknown, biased, id
        let bits = r.u16()?;
        if bits & 1 != 0 {
            r.cl()?;
        }
        for f in [2, 4, 8, 0x10, 0x20, 0x40] {
            if bits & f != 0 {
                r.cs()?;
            }
        }
        if bits & 0x100 != 0 {
            r.bytes(3)?;
        }
        if bits & 0x200 != 0 {
            for _ in 0..r.cs()?.max(0) {
                if r.cw()? & 0x4000 != 0 {
                    r.cw()?;
                }
            }
        }
        loop {
            if let Some(t) = texts.get(ti).filter(|t| !t.is_empty()) {
                cur.spans.push(Span { text: decode(t), font, link: link.clone() });
            }
            ti += 1;
            let c = r.u8()?;
            match c {
                0xff => break,
                0x20 => {
                    r.u32()?;
                }
                0x21 => {
                    r.u16()?;
                }
                0x80 => font = r.u16()?,
                0x81 | 0x82 => lines.push(std::mem::take(&mut cur)),
                0x83 => cur.spans.push(Span { text: " ".into(), font, link: None }),
                0x86..=0x88 => {
                    let ty = r.u8()?;
                    let size = r.cls()?.max(0) as usize;
                    if ty == 0x22 {
                        r.cw()?;
                    }
                    let data = r.bytes(size)?;
                    // By reference: a short 0 and the `|bmN` number.
                    if ty == 0x03 || ty == 0x22 {
                        if let Some(n) = u16_at(data, 2) {
                            if !cur.spans.is_empty() {
                                lines.push(std::mem::take(&mut cur));
                            }
                            lines.push(Line { spans: Vec::new(), picture: Some(n) });
                        }
                    }
                }
                0x89 => link = None,
                0x8b => cur.spans.push(Span { text: "\u{a0}".into(), font, link: link.clone() }),
                0x8c => cur.spans.push(Span { text: "-".into(), font, link: link.clone() }),
                0xc8 | 0xcc => {
                    let n = r.u16()? as usize;
                    r.bytes(n)?;
                }
                0xe0..=0xe7 => {
                    let h = r.u32()? as i32;
                    link = Some(Link { file: None, hash: h, popup: matches!(c, 0xe2 | 0xe6 | 0xe0) });
                }
                0xea..=0xef => {
                    let n = r.u16()? as usize;
                    let body = r.bytes(n)?;
                    let ty = body.first().copied().unwrap_or(0);
                    let h = u32_at(body, 1).unwrap_or(0) as i32;
                    // Type 4: the file name follows; 1: a window number; 6:
                    // a window name, then the file.
                    let file = match ty {
                        4 => Some(cstr(body, 5).0),
                        6 => {
                            let (_, e) = cstr(body, 5);
                            Some(cstr(body, e).0)
                        }
                        _ => None,
                    };
                    link = Some(Link { file: file.filter(|f| !f.is_empty()), hash: h, popup: c & 1 == 0 });
                }
                _ => return None,
            }
        }
        if kind == 0x20 {
            break;
        }
    }
    if !cur.spans.is_empty() {
        lines.push(cur);
    }
    Some(())
}

/// The first picture of an SHG or MRB file: a DIB or DDB, packed with
/// run lengths, LZ77 or both.
fn picture(d: &[u8]) -> Option<Picture> {
    let magic = u16_at(d, 0)?;
    if magic != 0x506C && magic != 0x706C {
        return None;
    }
    let start = u32_at(d, 4)? as usize;
    let mut r = Rd { b: d, i: start };
    let ty = r.u8()?;
    let pack = r.u8()?;
    if ty != 5 && ty != 6 {
        return None;
    }
    r.cl()?;
    r.cl()?;
    r.cw()?;
    let bits = r.cw()? as usize;
    let (w, h) = (r.cl()? as usize, r.cl()? as usize);
    let used = r.cl()? as usize;
    r.cl()?;
    let csize = r.cl()? as usize;
    r.cl()?;
    let coff = r.u32()? as usize;
    r.u32()?;
    let ncol = if used > 0 { used } else if bits <= 8 { 1 << bits } else { 0 };
    let mut pal: Vec<[u8; 3]> = Vec::new();
    if ty == 6 {
        for _ in 0..ncol {
            let c = r.bytes(4)?;
            pal.push([c[2], c[1], c[0]]);
        }
    } else if bits == 1 {
        pal = vec![[0, 0, 0], [255, 255, 255]];
    }
    let raw = d.get(start + coff..start + coff + csize)?;
    let data = match pack {
        1 => runlen(raw),
        2 => lz77(raw),
        3 => runlen(&lz77(raw)),
        _ => raw.to_vec(),
    };
    let stride = if ty == 6 { (w * bits).div_ceil(32) * 4 } else { (w * bits).div_ceil(16) * 2 };
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        let src_row = if ty == 6 { h - 1 - y } else { y };
        let row = data.get(src_row * stride..(src_row + 1) * stride).unwrap_or_default();
        for x in 0..w {
            let c = match bits {
                24 => row.get(3 * x..3 * x + 3).map(|p| [p[2], p[1], p[0]]),
                8 => row.get(x).and_then(|&v| pal.get(v as usize).copied()),
                4 => row.get(x / 2).and_then(|&v| pal.get(((v >> (4 * (1 - x % 2))) & 15) as usize).copied()),
                1 => row.get(x / 8).and_then(|&v| pal.get(((v >> (7 - x % 8)) & 1) as usize).copied()),
                _ => None,
            }
            .unwrap_or([0, 0, 0]);
            rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    Some(Picture { width: w as u32, height: h as u32, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_lz77() {
        // Two names that differ only in case hash alike.
        assert_eq!(context_hash("For_Best_Reading"), context_hash("for_best_reading"));
        assert_eq!(context_hash(""), 0);
        assert_eq!(context_hash("A"), 0x11);
        assert_eq!(context_hash("AB"), 0x11 * 43 + 0x12);
        // A literal "ab", then a back-reference of 4 bytes, 2 back.
        assert_eq!(lz77(&[0b100, b'a', b'b', 0x01, 0x10]), b"ababab".to_vec());
        assert_eq!(runlen(&[3, b'x', 0x82, b'y', b'z']), b"xxxyz".to_vec());
    }
}

/// Prints the topics of a help file (`cargo test -p ns_formats dump_hlp -- --ignored --nocapture`
/// with `NS_HLP=path`).
#[cfg(test)]
#[test]
#[ignore]
fn dump_hlp() {
    let Some(path) = std::env::var_os("NS_HLP") else { return };
    let h = HelpFile::parse(&std::fs::read(path).unwrap()).unwrap();
    println!("{}: {} topics, {} fonts, pictures {:?}", h.title, h.topics.len(), h.fonts.len(), h.pictures.keys().collect::<Vec<_>>());
    for t in &h.topics {
        println!("== {}", t.title);
        for l in &t.lines {
            let s: String = l.spans.iter().map(|s| if s.link.is_some() { format!("[{}]", s.text) } else { s.text.clone() }).collect();
            println!("  {}{}", l.picture.map(|p| format!("<bm{p}>")).unwrap_or_default(), s);
        }
    }
}

/// Every jump of the four Technical Help files reaches a topic
/// (`NS_HELP_DIR=game/help`).
#[cfg(test)]
#[test]
#[ignore]
fn help_links_resolve() {
    let Some(dir) = std::env::var_os("NS_HELP_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    let load = |n: &str| HelpFile::parse(&std::fs::read(dir.join(n)).unwrap()).unwrap();
    let files: BTreeMap<String, HelpFile> = ["README.HLP", "HELP.HLP", "VENDOR.HLP", "VOCAB.HLP"].iter().map(|n| (n.to_ascii_lowercase(), load(n))).collect();
    let (mut ok, mut bad) = (0, 0);
    for (name, h) in &files {
        let lines: usize = h.topics.iter().map(|t| t.lines.len()).sum();
        println!("{name}: {} topics, {lines} lines, pictures {:?}", h.topics.len(), h.pictures.keys().collect::<Vec<_>>());
        for t in &h.topics {
            for l in &t.lines {
                for s in &l.spans {
                    let Some(k) = &s.link else { continue };
                    let target = k.file.as_deref().map_or(name.clone(), |f| f.to_ascii_lowercase());
                    if files.get(&target).and_then(|f| f.topic(k.hash)).is_some() {
                        ok += 1;
                    } else {
                        bad += 1;
                        println!("  unresolved in {name} / {}: {:?} {:?}", t.title, s.text, k);
                    }
                }
            }
        }
    }
    println!("links: {ok} resolve, {bad} do not");
}
