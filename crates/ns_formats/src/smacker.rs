//! Smacker video (`.smk`), the format of the CD's intro movie
//! (`movie/englishintro2x.smk`: `SMK2`, 640x320, 1890 frames at 15 per
//! second, 22050 Hz 16-bit stereo sound).
//!
//! The original plays it through RAD's `SMACKW32.DLL` (`MovieGump.cpp`,
//! `SmackerMovieGump`). This is a reader for the published format:
//!
//! * a 104-byte header, the frame sizes (the low two bits are flags), one
//!   type byte per frame (bit 0: a palette chunk; bit 1 + n: sound for
//!   track n), and the four Huffman trees the video is coded with;
//! * per frame, an optional palette chunk, a chunk per sound track, then
//!   the video: 4x4 blocks coded as runs of mono (two colours and a
//!   bitmap), full (sixteen colours), skip (unchanged) or solid fill;
//! * sound coded as differences, each sample's low and high bytes from
//!   their own Huffman tree.
//!
//! The bit stream is read least significant bit first.

use crate::FormatError;

fn err(m: impl Into<String>) -> FormatError {
    FormatError::new("smk", m)
}

/// Least-significant-bit-first bit reader.
struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Self {
        Bits { d, pos: 0 }
    }
    fn bit(&mut self) -> u32 {
        let b = self.d.get(self.pos >> 3).map_or(0, |&b| (b >> (self.pos & 7)) & 1);
        self.pos += 1;
        b as u32
    }
    fn bits(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |v, i| v | self.bit() << i)
    }
    fn overrun(&self) -> bool {
        self.pos > self.d.len() * 8
    }
}

/// An 8-bit Huffman tree: nodes as `(left, right)` indices, leaves as
/// values. Bit 0 goes left.
#[derive(Clone, Default)]
struct ByteTree {
    nodes: Vec<Node>,
}

#[derive(Clone, Copy)]
enum Node {
    Leaf(u32),
    Branch(u32, u32),
}

impl ByteTree {
    /// A tree as the stream stores it: a presence bit; then branches (1)
    /// and leaves (0 and 8 value bits) depth first, and a closing 0 bit.
    fn read(b: &mut Bits) -> Result<Self, FormatError> {
        let mut t = ByteTree::default();
        if b.bit() == 1 {
            t.node(b, 0)?;
            b.bit();
        } else {
            t.nodes.push(Node::Leaf(0));
        }
        Ok(t)
    }
    fn node(&mut self, b: &mut Bits, depth: u32) -> Result<u32, FormatError> {
        if depth > 32 || b.overrun() {
            return Err(err("byte tree too deep"));
        }
        let i = self.nodes.len() as u32;
        if b.bit() == 1 {
            self.nodes.push(Node::Branch(0, 0));
            let l = self.node(b, depth + 1)?;
            let r = self.node(b, depth + 1)?;
            self.nodes[i as usize] = Node::Branch(l, r);
        } else {
            self.nodes.push(Node::Leaf(b.bits(8)));
        }
        Ok(i)
    }
    fn get(&self, b: &mut Bits) -> u32 {
        let mut i = 0;
        loop {
            match self.nodes[i] {
                Node::Leaf(v) => return v,
                Node::Branch(l, r) => i = if b.bit() == 0 { l } else { r } as usize,
            }
        }
    }
}

/// A 16-bit tree whose leaves are coded with two byte trees, with three
/// escape values that stand for "the last three values decoded".
#[derive(Clone)]
struct BigTree {
    nodes: Vec<Node>,
    /// Leaf indices holding the three most recent values.
    last: [usize; 3],
}

impl BigTree {
    fn read(b: &mut Bits) -> Result<Self, FormatError> {
        if b.bit() == 0 {
            // No tree: every value is 0, and reading takes no bits.
            return Ok(BigTree { nodes: vec![Node::Leaf(0), Node::Leaf(0)], last: [1, 1, 1] });
        }
        let lo = ByteTree::read(b)?;
        let hi = ByteTree::read(b)?;
        let escapes = [b.bits(16), b.bits(16), b.bits(16)];
        let mut t = BigTree { nodes: Vec::new(), last: [usize::MAX; 3] };
        t.node(b, &lo, &hi, &escapes, 0)?;
        b.bit();
        for l in &mut t.last {
            if *l == usize::MAX {
                *l = t.nodes.len();
                t.nodes.push(Node::Leaf(0));
            }
        }
        Ok(t)
    }
    fn node(&mut self, b: &mut Bits, lo: &ByteTree, hi: &ByteTree, esc: &[u32; 3], depth: u32) -> Result<u32, FormatError> {
        if depth > 64 || b.overrun() {
            return Err(err("tree too deep"));
        }
        let i = self.nodes.len() as u32;
        if b.bit() == 1 {
            self.nodes.push(Node::Branch(0, 0));
            let l = self.node(b, lo, hi, esc, depth + 1)?;
            let r = self.node(b, lo, hi, esc, depth + 1)?;
            self.nodes[i as usize] = Node::Branch(l, r);
        } else {
            let mut v = lo.get(b) | hi.get(b) << 8;
            if let Some(k) = esc.iter().position(|&e| e == v) {
                self.last[k] = i as usize;
                v = 0;
            }
            self.nodes.push(Node::Leaf(v));
        }
        Ok(i)
    }
    /// Zeroes the three recent values (at the start of every frame).
    fn reset(&mut self) {
        for k in self.last {
            self.nodes[k] = Node::Leaf(0);
        }
    }
    fn value(&self, i: usize) -> u32 {
        match self.nodes[i] {
            Node::Leaf(v) => v,
            Node::Branch(..) => 0,
        }
    }
    fn get(&mut self, b: &mut Bits) -> u32 {
        let mut i = 0;
        let v = loop {
            match self.nodes[i] {
                Node::Leaf(v) => break v,
                Node::Branch(l, r) => i = if b.bit() == 0 { l } else { r } as usize,
            }
        };
        if v != self.value(self.last[0]) {
            self.nodes[self.last[2]] = Node::Leaf(self.value(self.last[1]));
            self.nodes[self.last[1]] = Node::Leaf(self.value(self.last[0]));
            self.nodes[self.last[0]] = Node::Leaf(v);
        }
        v
    }
}

/// A sound track's format, from the header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioFormat {
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    pub compressed: bool,
}

/// A six-bit palette level as eight bits, the top bits repeated below.
fn level(v: u8) -> u8 {
    let v = v & 0x3F;
    v << 2 | v >> 4
}

/// Lengths of a block run, by the six bits of its type code.
fn run_length(i: u32) -> usize {
    match i {
        0..=58 => i as usize + 1,
        n => 128 << (n - 59),
    }
}

/// An open movie.
pub struct Smacker {
    data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub frames: usize,
    /// Seconds per frame.
    pub frame_time: f64,
    pub audio: [Option<AudioFormat>; 7],
    /// Byte range of each frame.
    spans: Vec<(usize, usize)>,
    types: Vec<u8>,
    trees: [BigTree; 4],
}

impl Smacker {
    pub fn parse(data: Vec<u8>) -> Result<Self, FormatError> {
        let u32_at = |o: usize| -> Result<u32, FormatError> {
            data.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| err("short header"))
        };
        let sig = data.get(0..4).ok_or_else(|| err("empty"))?;
        if sig != b"SMK2" && sig != b"SMK4" {
            return Err(err("not a Smacker file"));
        }
        let (width, height, frames) = (u32_at(4)?, u32_at(8)?, u32_at(12)? as usize);
        let rate = u32_at(16)? as i32;
        let flags = u32_at(20)?;
        if flags & 6 != 0 {
            return Err(err("interlaced or doubled movies are not supported"));
        }
        if width == 0 || height == 0 || width % 4 != 0 || height % 4 != 0 || width > 4096 || height > 4096 {
            return Err(err(format!("bad size {width}x{height}")));
        }
        let frame_time = match rate {
            r if r > 0 => r as f64 / 1000.0,
            r if r < 0 => -r as f64 / 100_000.0,
            _ => 0.1,
        };
        let tree_size = u32_at(52)? as usize;
        let mut audio = [None; 7];
        for (i, a) in audio.iter_mut().enumerate() {
            let r = u32_at(72 + i * 4)?;
            if r & 0x4000_0000 != 0 {
                *a = Some(AudioFormat {
                    rate: r & 0xFF_FFFF,
                    channels: if r & 0x1000_0000 != 0 { 2 } else { 1 },
                    bits: if r & 0x2000_0000 != 0 { 16 } else { 8 },
                    compressed: r & 0x8000_0000 != 0,
                });
            }
        }
        let count = frames + usize::from(flags & 1 != 0);
        let mut o = 104;
        let mut sizes = Vec::with_capacity(count);
        for _ in 0..count {
            sizes.push(u32_at(o)? as usize & !3);
            o += 4;
        }
        let types = data.get(o..o + count).ok_or_else(|| err("short frame types"))?.to_vec();
        o += count;
        let tree_data = data.get(o..o + tree_size).ok_or_else(|| err("short trees"))?;
        let mut b = Bits::new(tree_data);
        let trees = [BigTree::read(&mut b)?, BigTree::read(&mut b)?, BigTree::read(&mut b)?, BigTree::read(&mut b)?];
        o += tree_size;
        let mut spans = Vec::with_capacity(count);
        for s in sizes {
            if o + s > data.len() {
                return Err(err("truncated frames"));
            }
            spans.push((o, o + s));
            o += s;
        }
        Ok(Smacker { data, width, height, frames, frame_time, audio, spans, types, trees })
    }

    /// The chunks of frame `i`: palette, sound per track, video.
    fn chunks(&self, i: usize) -> (Option<&[u8]>, [Option<&[u8]>; 7], &[u8]) {
        let (s, e) = self.spans[i];
        let d = &self.data[s..e];
        let t = self.types[i];
        let mut o = 0;
        let mut pal = None;
        if t & 1 != 0 && !d.is_empty() {
            let n = (d[0] as usize * 4).clamp(1, d.len());
            pal = Some(&d[1..n]);
            o = n;
        }
        let mut sound = [None; 7];
        for (k, snd) in sound.iter_mut().enumerate() {
            if t & (2 << k) != 0 && o + 4 <= d.len() {
                let n = (u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as usize).clamp(4, d.len() - o);
                *snd = Some(&d[o + 4..o + n]);
                o += n;
            }
        }
        (pal, sound, &d[o..])
    }

    /// A decoder for the frames, from the first.
    pub fn frames(&self) -> FrameDecoder {
        FrameDecoder {
            next: 0,
            trees: self.trees.clone(),
            palette: [[0; 3]; 256],
            pixels: vec![0; (self.width * self.height) as usize],
        }
    }

    /// Sound track `track`, decoded whole: interleaved 16-bit samples.
    pub fn audio(&self, track: usize) -> Option<(AudioFormat, Vec<i16>)> {
        let fmt = self.audio.get(track).copied().flatten()?;
        let mut out = Vec::new();
        for i in 0..self.frames {
            if let Some(chunk) = self.chunks(i).1[track] {
                if fmt.compressed {
                    decode_audio(chunk, fmt, &mut out);
                } else if fmt.bits == 16 {
                    out.extend(chunk.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])));
                } else {
                    out.extend(chunk.iter().map(|&b| (b as i16 - 128) << 8));
                }
            }
        }
        Some((fmt, out))
    }
}

/// 16-bit samples as a RIFF WAVE file.
pub fn wav(fmt: AudioFormat, samples: &[i16]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let ch = fmt.channels as u32;
    let mut w = Vec::with_capacity(44 + bytes as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + bytes).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 1 | ch << 16, fmt.rate, fmt.rate * ch * 2, (ch * 2) | 16 << 16] {
        w.extend_from_slice(&v.to_le_bytes());
    }
    w.extend_from_slice(b"data");
    w.extend_from_slice(&bytes.to_le_bytes());
    w.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    w
}

/// One compressed sound chunk: an unpacked size, flags, a Huffman tree per
/// byte (low and high per channel for 16 bits), the first sample of each
/// channel, then differences.
fn decode_audio(d: &[u8], fmt: AudioFormat, out: &mut Vec<i16>) {
    if d.len() < 4 {
        return;
    }
    let unpacked = u32::from_le_bytes(d[0..4].try_into().unwrap()) as usize;
    let mut b = Bits::new(&d[4..]);
    if b.bit() == 0 {
        return;
    }
    let stereo = b.bit() as usize;
    let wide = b.bit() as usize;
    if stereo + 1 != fmt.channels as usize || (wide == 1) != (fmt.bits == 16) {
        return;
    }
    let mut trees = Vec::new();
    for _ in 0..1 << (wide + stereo) {
        match ByteTree::read(&mut b) {
            Ok(t) => trees.push(t),
            Err(_) => return,
        }
    }
    let channels = stereo + 1;
    if wide == 1 {
        let mut pred = [0i16; 2];
        for c in (0..channels).rev() {
            let v = b.bits(16) as u16;
            pred[c] = v.swap_bytes() as i16;
        }
        out.extend_from_slice(&pred[..channels]);
        for i in channels..unpacked / 2 {
            let c = i & stereo;
            let lo = trees[c * 2].get(&mut b);
            let hi = trees[c * 2 + 1].get(&mut b);
            pred[c] = pred[c].wrapping_add((lo | hi << 8) as u16 as i16);
            out.push(pred[c]);
            if b.overrun() {
                return;
            }
        }
    } else {
        let mut pred = [0u8; 2];
        for c in (0..channels).rev() {
            pred[c] = b.bits(8) as u8;
        }
        out.extend(pred[..channels].iter().map(|&p| (p as i16 - 128) << 8));
        for i in channels..unpacked {
            let c = i & stereo;
            pred[c] = pred[c].wrapping_add(trees[c].get(&mut b) as u8);
            out.push((pred[c] as i16 - 128) << 8);
            if b.overrun() {
                return;
            }
        }
    }
}

/// Decodes a movie's frames in order into an indexed picture and its
/// palette.
pub struct FrameDecoder {
    next: usize,
    trees: [BigTree; 4],
    pub palette: [[u8; 3]; 256],
    /// `width * height` palette indices, rows top to bottom.
    pub pixels: Vec<u8>,
}

impl FrameDecoder {
    /// The number of the frame [`advance`](Self::advance) decodes next.
    pub fn position(&self) -> usize {
        self.next
    }

    /// Decodes the next frame of `smk` (the movie this decoder was made
    /// for); false after the last.
    pub fn advance(&mut self, smk: &Smacker) -> bool {
        if self.next >= smk.frames {
            return false;
        }
        let (pal, _, video) = smk.chunks(self.next);
        self.next += 1;
        if let Some(p) = pal {
            self.palette(p);
        }
        self.video(smk, video);
        true
    }

    /// The picture as RGBA8.
    pub fn rgba(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|&p| {
            let [r, g, b] = self.palette[p as usize];
            [r, g, b, 255]
        }).collect()
    }

    /// A palette chunk: runs that keep entries, copy them from elsewhere in
    /// the previous palette, or set them from six-bit levels.
    fn palette(&mut self, d: &[u8]) {
        let old = self.palette;
        let (mut i, mut o) = (0usize, 0usize);
        while i < 256 && o < d.len() {
            let t = d[o];
            o += 1;
            if t & 0x80 != 0 {
                i += (t & 0x7F) as usize + 1;
            } else if t & 0x40 != 0 {
                let Some(&from) = d.get(o) else { break };
                o += 1;
                let n = (t & 0x3F) as usize + 1;
                for k in 0..n {
                    if i >= 256 || from as usize + k >= 256 {
                        break;
                    }
                    self.palette[i] = old[from as usize + k];
                    i += 1;
                }
            } else {
                let (Some(&g), Some(&b)) = (d.get(o), d.get(o + 1)) else { break };
                o += 2;
                self.palette[i] = [level(t), level(g), level(b)];
                i += 1;
            }
        }
    }

    fn video(&mut self, smk: &Smacker, d: &[u8]) {
        let [mmap, mclr, full, types] = &mut self.trees;
        for t in [&mut *mmap, &mut *mclr, &mut *full, &mut *types] {
            t.reset();
        }
        let w = smk.width as usize;
        let bw = w / 4;
        let blocks = bw * (smk.height as usize / 4);
        let v4 = &smk.data[0..4] == b"SMK4";
        let mut b = Bits::new(d);
        let mut blk = 0;
        while blk < blocks && !b.overrun() {
            let t = types.get(&mut b);
            let mut run = run_length((t >> 2) & 0x3F);
            let origin = |blk: usize| (blk / bw) * w * 4 + (blk % bw) * 4;
            match t & 3 {
                0 => {
                    while run > 0 && blk < blocks {
                        let clr = mclr.get(&mut b);
                        let mut map = mmap.get(&mut b);
                        let (hi, lo) = ((clr >> 8) as u8, clr as u8);
                        let o = origin(blk);
                        for row in 0..4 {
                            for x in 0..4 {
                                self.pixels[o + row * w + x] = if map & (1 << x) != 0 { hi } else { lo };
                            }
                            map >>= 4;
                        }
                        blk += 1;
                        run -= 1;
                    }
                }
                1 => {
                    let mode = if v4 {
                        if b.bit() == 1 {
                            1
                        } else if b.bit() == 1 {
                            2
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    while run > 0 && blk < blocks {
                        let o = origin(blk);
                        let px = &mut self.pixels;
                        match mode {
                            0 => {
                                for row in 0..4 {
                                    let r = o + row * w;
                                    let p = full.get(&mut b);
                                    px[r + 2] = p as u8;
                                    px[r + 3] = (p >> 8) as u8;
                                    let p = full.get(&mut b);
                                    px[r] = p as u8;
                                    px[r + 1] = (p >> 8) as u8;
                                }
                            }
                            1 => {
                                // Double-size pixels.
                                for pair in 0..2 {
                                    let r = o + pair * 2 * w;
                                    let p = full.get(&mut b);
                                    for k in [r, r + w] {
                                        px[k] = p as u8;
                                        px[k + 1] = p as u8;
                                        px[k + 2] = (p >> 8) as u8;
                                        px[k + 3] = (p >> 8) as u8;
                                    }
                                }
                            }
                            _ => {
                                for pair in 0..2 {
                                    let r = o + pair * 2 * w;
                                    let p1 = full.get(&mut b);
                                    let p2 = full.get(&mut b);
                                    for k in [r, r + w] {
                                        px[k] = p2 as u8;
                                        px[k + 1] = (p2 >> 8) as u8;
                                        px[k + 2] = p1 as u8;
                                        px[k + 3] = (p1 >> 8) as u8;
                                    }
                                }
                            }
                        }
                        blk += 1;
                        run -= 1;
                    }
                }
                2 => blk += run.min(blocks - blk),
                _ => {
                    let c = (t >> 8) as u8;
                    while run > 0 && blk < blocks {
                        let o = origin(blk);
                        for row in 0..4 {
                            self.pixels[o + row * w..o + row * w + 4].fill(c);
                        }
                        blk += 1;
                        run -= 1;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_levels_expand_six_bits() {
        assert_eq!(level(0), 0);
        assert_eq!(level(1), 4);
        assert_eq!(level(16), 0x41);
        assert_eq!(level(32), 0x82);
        assert_eq!(level(48), 0xC3);
        assert_eq!(level(63), 255);
        assert_eq!(run_length(0), 1);
        assert_eq!(run_length(58), 59);
        assert_eq!(run_length(59), 128);
        assert_eq!(run_length(63), 2048);
    }

    #[test]
    fn bits_are_read_low_first() {
        let mut b = Bits::new(&[0b1010_0110, 0xFF]);
        assert_eq!(b.bit(), 0);
        assert_eq!(b.bit(), 1);
        assert_eq!(b.bits(3), 0b001);
        assert_eq!(b.bits(5), 0b11101);
    }

    /// The CD's intro, when the game data is found.
    #[test]
    fn decodes_the_intro() {
        let Some(path) = crate::find_game_dir().map(|d| d.join("movie/englishintro2x.smk")).filter(|p| p.is_file()) else {
            eprintln!("intro movie not found; skipped");
            return;
        };
        let smk = Smacker::parse(std::fs::read(path).unwrap()).unwrap();
        assert_eq!((smk.width, smk.height, smk.frames), (640, 320, 1890));
        assert!((smk.frame_time - 0.06666).abs() < 1e-9);
        let (fmt, samples) = smk.audio(0).unwrap();
        assert_eq!(fmt, AudioFormat { rate: 22050, channels: 2, bits: 16, compressed: true });
        // As long as the pictures (1890 frames at 15 a second, 126 s) to
        // within 13 ms.
        assert_eq!(samples.len(), 5_556_028);
        assert!((samples.len() as f64 / 2.0 / 22050.0 - 126.0).abs() < 0.013);
        let mut dec = smk.frames();
        let mut n = 0;
        while dec.advance(&smk) {
            n += 1;
            // Frame 0 is black (the movie fades in); frame 1800 is the
            // title card.
            let black = dec.pixels.iter().all(|&p| dec.palette[p as usize] == [0, 0, 0]);
            match n - 1 {
                0 => assert!(black),
                1800 => assert!(!black),
                _ => {}
            }
        }
        assert_eq!(n, 1890);
    }
}
