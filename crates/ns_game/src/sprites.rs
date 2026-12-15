//! Original sprites as GPU textures, created on first use.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use ns_formats::{Frame, GameData, Palette};

/// Board cell size in screen pixels (island tiles are 16x11).
pub const CELL_W: f32 = 16.0;
pub const CELL_H: f32 = 11.0;

/// `playerColorTable`: eight palette
/// entries shading each player's colour, player 1 first.
pub const PLAYER_COLORS: [[u8; 8]; 8] = [
    [81, 80, 76, 145, 146, 147, 4, 10],
    [94, 100, 170, 169, 204, 249, 217, 227],
    [195, 93, 185, 35, 31, 149, 70, 15],
    [207, 131, 133, 128, 136, 2, 142, 143],
    [189, 190, 253, 150, 148, 70, 14, 10],
    [113, 218, 219, 3, 52, 59, 67, 213],
    [9, 85, 155, 156, 6, 72, 144, 143],
    [220, 221, 222, 223, 224, 63, 227, 213],
];

/// A palette entry of a type coloured by `makeTypeColorTableDirect` (bridges, altars and some units) as drawn for `player`:
/// entries 228-237 take the player's first shade, 238-245 the eighth down
/// to the first. Player 0 (nobody) keeps the art's own colours.
pub fn direct_color(player: u8, i: u8) -> u8 {
    let Some(shades) = (player as usize).checked_sub(1).and_then(|p| PLAYER_COLORS.get(p)) else { return i };
    match i {
        0xe4..=0xed => shades[0],
        0xee..=0xf5 => shades[(0xf5 - i) as usize],
        _ => i,
    }
}

/// The source pixel the VFX scaler reads for destination pixel `i` of
/// `dn` when stretching `n` pixels: it steps through the source in 16.16
/// fixed point by a truncated (n - 1) / (dn - 1), rounding each position.
/// The truncation drops a half every so often, so this is not plain
/// rounding (a 52-row frame shrunk to 43 rows differs at rows 7, 21, 35).
pub fn vfx_source(i: usize, n: usize, dn: usize) -> usize {
    if dn > 1 && n > 0 {
        let step = ((n - 1) << 16) / (dn - 1);
        ((i * step + 0x8000) >> 16).min(n - 1)
    } else {
        0
    }
}

#[cfg(test)]
mod vfx_tests {
    use super::vfx_source;

    #[test]
    fn fixed_point_steps_drop_halves() {
        let rounded = |i: usize| (i * 51 * 2 / 42).div_ceil(2);
        let differ: Vec<usize> = (0..43).filter(|&i| vfx_source(i, 52, 43) != rounded(i)).collect();
        assert_eq!(differ, vec![7, 21, 35]);
        assert_eq!(vfx_source(42, 52, 43), 51);
        assert_eq!(vfx_source(5, 10, 10), 5);
        assert_eq!(vfx_source(3, 10, 1), 0);
    }
}

#[cfg(test)]
mod rank_tests {
    use super::*;

    /// `icon.B0` is the first `B` frame, and Ranks run `B0`-`B9`, then a
    /// `C` before them (`getRankIcon`).
    #[test]
    fn clusters_count_from_zero_and_ranks_pair_up() {
        let Some(dir) = ns_formats::find_game_dir() else { return };
        let mut s = Sprites::new(GameData::load(&dir, &[]).unwrap());
        let label = |s: &Sprites, l: Option<usize>| l.map(|l| s.data.unit("icon").unwrap().def.frames[l].label.clone());
        assert_eq!(label(&s, s.cluster_line("icon", "B", 0)).as_deref(), Some("B01"));
        assert_eq!(label(&s, s.cluster_line("icon", "B", 9)).as_deref(), Some("B10"));
        assert_eq!(s.cluster_line("icon", "B", 10), None);
        assert_eq!((s.cluster_len("icon", "B"), s.cluster_len("icon", "C")), (10, 14));
        assert_eq!((ns_sim::world::MAX_RANK as usize + 1), 10 * 14);
        let mut images = Assets::<Image>::default();
        let one = s.rank_icon(&mut images, 3).unwrap();
        let two = s.rank_icon(&mut images, 13).unwrap();
        assert_eq!((one.w, two.w), (10, 20), "Rank 13 is C0 and B3");
    }
}

/// How [`Sprites::scaled_line`] colours a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    /// In `player`'s colours (player 0: the art's own).
    Player(u8),
    /// Through `darkLookaside`.
    Dark,
}

enum TypeColors {
    /// `makeTypeColorTableDirect`.
    Direct,
    /// `makeTypeColorTable(type, offset, entries...)`.
    Table(f64, &'static [u8]),
}

/// The types `initTypeColorTables` colours for their
/// owner, in its order. (Isles and islands get tables too, but only while
/// player banners are off; they are on by default.) The offset is the
/// float -0.15 the original widens to a double.
const TYPE_COLORS: [(&str, TypeColors); 14] = [
    ("bridge", TypeColors::Direct),
    ("bridgeConnector", TypeColors::Direct),
    ("sunBalloon", TypeColors::Table(0.0, &[86, 188, 85, 247, 84, 31, 34, 75, 82, 74, 83, 156, 153, 70, 72, 71, 73, 152, 13, 144])),
    ("windBalloon", TypeColors::Table(-0.15000000596046448, &[87, 88, 85, 86, 84, 156, 75, 82, 153, 74, 73, 83, 155, 72, 71, 44, 152, 154, 70, 13, 144])),
    ("priest", TypeColors::Table(-0.15000000596046448, &[194, 195, 193, 196, 8, 39, 37, 180, 30, 29, 172, 28, 27, 248, 26, 17])),
    ("altar", TypeColors::Direct),
    ("bulf", TypeColors::Direct),
    ("sunWalker", TypeColors::Direct),
    ("windWalker", TypeColors::Table(0.0, &[218, 219, 220, 52, 53, 54, 55, 56, 57, 58, 59, 66, 161, 210, 19, 21, 214, 141, 18])),
    ("rainWalker", TypeColors::Direct),
    ("sunFlyer", TypeColors::Direct),
    ("rainBalloon", TypeColors::Direct),
    ("rainFlyer", TypeColors::Direct),
    ("outpost", TypeColors::Direct),
];

#[derive(Clone)]
pub struct SpriteImage {
    pub handle: Handle<Image>,
    pub x0: i32,
    pub y0: i32,
    pub w: u32,
    pub h: u32,
}

impl SpriteImage {
    /// Translation of the sprite centre for an anchor point in board
    /// pixels (y down), as Bevy coordinates (y up).
    pub fn center(&self, anchor_px: Vec2) -> Vec2 {
        Vec2::new(
            anchor_px.x + self.x0 as f32 + self.w as f32 / 2.0,
            -(anchor_px.y + self.y0 as f32 + self.h as f32 / 2.0),
        )
    }
}

/// Frame lines of each type indexed by (side, orientation).
#[derive(Default)]
pub struct TypeFrames {
    pub by_side: HashMap<u8, Vec<usize>>,
    pub by_key: HashMap<(u8, u8), Vec<usize>>,
    pub default: usize,
    pub lines: usize,
    /// Lines drawn on the board, in order (everything but `help` pictures).
    pub world: Vec<usize>,
}

#[derive(Resource)]
pub struct Sprites {
    pub data: GameData,
    pub palette: Palette,
    cache: HashMap<(usize, usize, bool), Option<SpriteImage>>,
    /// Frames recoloured through the light or dark lookaside.
    shaded: HashMap<(usize, usize, bool), Option<SpriteImage>>,
    /// Frames in a player's colours at a scale (see [`Sprites::scaled_line`]).
    scaled: HashMap<(usize, usize, u8, u32), Option<SpriteImage>>,
    /// Frames in a colour's shades (see [`Sprites::get_colored`]).
    colored: HashMap<(usize, usize, u8), Option<SpriteImage>>,
    /// Textures rolled to a tiling phase (see [`Sprites::rolled`]).
    rolled: HashMap<(AssetId<Image>, u32, u32), Handle<Image>>,
    gifs: HashMap<String, Option<SpriteImage>>,
    /// Rank pictures (see [`Sprites::rank_icon`]).
    ranks: HashMap<u8, Option<SpriteImage>>,
    pub frames: HashMap<String, TypeFrames>,
    /// The Technical Help files (`help/*.HLP`), read once.
    help: std::sync::Mutex<HashMap<String, Option<std::sync::Arc<ns_formats::HelpFile>>>>,
}

pub fn make_image(w: u32, h: u32, rgba: Vec<u8>) -> Image {
    Image::new(
        Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

impl Sprites {
    pub fn new(data: GameData) -> Self {
        let mut frames = HashMap::new();
        for (name, u) in &data.types {
            // `help` frames are the 153x122 encyclopedia pictures, never
            // drawn on the board.
            let in_world = |f: &ns_formats::FrameDef| !f.has_flag("help");
            let default = if u.def.frames.iter().any(|f| f.has_flag("default")) {
                u.def.default_frame()
            } else {
                u.def.frames.iter().position(in_world).unwrap_or(0)
            };
            let mut tf = TypeFrames { default, lines: u.def.frames.len(), ..Default::default() };
            for (i, f) in u.def.frames.iter().enumerate().filter(|(_, f)| in_world(f)) {
                tf.world.push(i);
                tf.by_side.entry(f.side).or_default().push(i);
                tf.by_key.entry((f.side, f.orientation)).or_default().push(i);
            }
            frames.insert(name.clone(), tf);
        }
        let palette = data.palette.clone();
        Self { data, palette, cache: HashMap::new(), shaded: HashMap::new(), scaled: HashMap::new(), colored: HashMap::new(), rolled: HashMap::new(), gifs: HashMap::new(), ranks: HashMap::new(), frames, help: Default::default() }
    }

    /// Frame line `line` of a type in colour `colour` (1-8, see
    /// [`ns_sim::mapgen::COLORS`]) through its `typeColorTable`; types
    /// without one, and colour 0, keep their own colours.
    pub fn get_colored(&mut self, images: &mut Assets<Image>, type_name: &str, line: usize, colour: u8) -> Option<SpriteImage> {
        if colour == 0 || !TYPE_COLORS.iter().any(|r| r.0.eq_ignore_ascii_case(type_name)) {
            return self.get(images, type_name, line, false);
        }
        let bank = self.data.unit(type_name)?.bank?;
        let key = (bank, line, colour);
        if let Some(c) = self.colored.get(&key) {
            return c.clone();
        }
        let table: Vec<u8> = (0..=255u8).map(|i| self.type_color(type_name, colour, i)).collect();
        let pal = &self.palette;
        let frame = self.data.shapes.banks[bank].frames.get(line).filter(|f| !f.is_empty());
        let img = frame.map(|f| {
            let mut rgba = vec![0u8; f.pixels.len() * 4];
            for (i, (&p, &m)) in f.pixels.iter().zip(&f.mask).enumerate() {
                if m {
                    let [r, g, b] = pal.rgb(table[p as usize]);
                    rgba[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, 255]);
                }
            }
            SpriteImage { handle: images.add(make_image(f.width, f.height, rgba)), x0: f.x0, y0: f.y0, w: f.width, h: f.height }
        });
        self.colored.insert(key, img.clone());
        img
    }

    /// Texture of the frame labelled `label` (e.g. fortGump `A02`).
    pub fn by_label(&mut self, images: &mut Assets<Image>, type_name: &str, label: &str) -> Option<SpriteImage> {
        let line = self.data.unit(type_name)?.def.frames.iter().position(|f| f.label.eq_ignore_ascii_case(label))?;
        self.get(images, type_name, line, false)
    }

    /// A frame recoloured through `lightLookaside` (`light`) or
    /// `darkLookaside`, as `drawPanelRect` draws bevelled marble edges.
    /// `createLookasides` maps every palette entry to the
    /// entry nearest (sum of absolute differences) to its colour times 1.5,
    /// capped at full (light, never one of the reserved entries 229-245), or
    /// times 0.6 (dark).
    pub fn by_label_shaded(&mut self, images: &mut Assets<Image>, type_name: &str, label: &str, light: bool) -> Option<SpriteImage> {
        let u = self.data.unit(type_name)?;
        let bank = u.bank?;
        let line = u.def.frames.iter().position(|f| f.label.eq_ignore_ascii_case(label))?;
        let key = (bank, line, light);
        if let Some(c) = self.shaded.get(&key) {
            return c.clone();
        }
        let table = self.lookaside(light);
        let pal = &self.palette;
        let frame = self.data.shapes.banks[bank].frames.get(line).filter(|f| !f.is_empty());
        let img = frame.map(|f| {
            let mut rgba = vec![0u8; f.pixels.len() * 4];
            for (i, (&p, &m)) in f.pixels.iter().zip(&f.mask).enumerate() {
                if m {
                    let [r, g, b] = pal.rgb(table[p as usize]);
                    rgba[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, 255]);
                }
            }
            SpriteImage { handle: images.add(make_image(f.width, f.height, rgba)), x0: f.x0, y0: f.y0, w: f.width, h: f.height }
        });
        self.shaded.insert(key, img.clone());
        img
    }

    /// Frame line `line` of a type as `ArtGump::draw`
    /// draws it at `scale`: recoloured for `tint`, then scaled the way
    /// `drawShapeTransformXlat` hands it to VFX, by `scale` in 16.16 fixed
    /// point about the hotspot. The bitmap's columns `x0..=x1` (relative to
    /// the hotspot) land on `floor(x0 * scale)..=floor(x1 * scale)`, and
    /// destination column i of the n' drawn takes source column
    /// round(i * (n - 1) / (n' - 1)), and the same down the rows. (Fitted on
    /// the retail captures: every bridge piece and unit in the production
    /// bar comes out the size the original draws it.) The image's `x0` and
    /// `y0` are its offset from the hotspot after scaling.
    pub fn scaled_line(&mut self, images: &mut Assets<Image>, type_name: &str, line: usize, tint: Tint, scale: f32) -> Option<SpriteImage> {
        let u = self.data.unit(type_name)?;
        let bank = u.bank?;
        let tint_key = match tint {
            Tint::Player(p) => p,
            Tint::Dark => u8::MAX,
        };
        let key = (bank, line, tint_key, scale.to_bits());
        if let Some(c) = self.scaled.get(&key) {
            return c.clone();
        }
        let table: Vec<u8> = match tint {
            Tint::Player(p) => (0..=255u8).map(|i| self.type_color(type_name, p, i)).collect(),
            Tint::Dark => self.lookaside(false),
        };
        let pal = &self.palette;
        let frame = self.data.shapes.banks[bank].frames.get(line).filter(|f| !f.is_empty());
        let img = frame.map(|f| {
            let fixed = (scale as f64 * 65536.0) as i64;
            let span = |a: i32, n: u32| {
                let lo = (a as i64 * fixed).div_euclid(65536);
                let hi = ((a + n as i32 - 1) as i64 * fixed).div_euclid(65536);
                (lo as i32, (hi - lo + 1).max(1) as usize)
            };
            let (x0, dw) = span(f.x0, f.width);
            let (y0, dh) = span(f.y0, f.height);
            let (w, h) = (f.width as usize, f.height as usize);
            let src = vfx_source;
            let mut rgba = vec![0u8; dw * dh * 4];
            for y in 0..dh {
                let sy = src(y, h, dh);
                for x in 0..dw {
                    let s = sy * w + src(x, w, dw);
                    if f.mask[s] {
                        let [r, g, b] = pal.rgb(table[f.pixels[s] as usize]);
                        rgba[(y * dw + x) * 4..(y * dw + x) * 4 + 4].copy_from_slice(&[r, g, b, 255]);
                    }
                }
            }
            SpriteImage { handle: images.add(make_image(dw as u32, dh as u32, rgba)), x0, y0, w: dw as u32, h: dh as u32 }
        });
        self.scaled.insert(key, img.clone());
        img
    }

    /// Palette entry `i` of `type_name`'s art as drawn for `player`
    /// (`typeColorTable`, built by `initTypeColorTables`).
    /// Most types have no table and keep their own colours. The "direct"
    /// ones swap the reserved shades ([`direct_color`]); the others take, for
    /// each listed entry, the player's shade whose lightness is nearest the
    /// entry's own plus an offset (`setColorTableEntry`, with the
    /// HLS lightness `RiftPal` computes, (max + min) / 2).
    pub fn type_color(&self, type_name: &str, player: u8, i: u8) -> u8 {
        let Some(rule) = TYPE_COLORS.iter().find(|r| r.0.eq_ignore_ascii_case(type_name)).map(|r| &r.1) else { return i };
        let Some(shades) = (player as usize).checked_sub(1).and_then(|p| PLAYER_COLORS.get(p)) else { return i };
        match rule {
            TypeColors::Direct => direct_color(player, i),
            TypeColors::Table(offset, entries) => {
                if !entries.contains(&i) {
                    return i;
                }
                let light = |j: u8| {
                    let c = self.palette.0[j as usize];
                    let (mx, mn) = (c.iter().max().copied().unwrap_or(0), c.iter().min().copied().unwrap_or(0));
                    (mx as f64 + mn as f64) / 255.0 * 0.5
                };
                let target = light(i) + offset;
                let mut best = (99.0, 0usize);
                for (k, &c) in shades.iter().enumerate() {
                    let d = (target - light(c)).abs();
                    if d < best.0 {
                        best = (d, k);
                    }
                }
                shades[best.1]
            }
        }
    }

    /// `lightLookaside` (`light`) or `darkLookaside`, made by
    /// `createLookasides`: every palette entry mapped to
    /// the entry nearest (sum of absolute differences) to its colour times
    /// 1.5, capped at full (light, never one of the reserved entries
    /// 229-245), or times 0.6 (dark).
    fn lookaside(&self, light: bool) -> Vec<u8> {
        let pal = &self.palette;
        let rgb = |i: usize| pal.0[i].map(|c| c as f64 / 255.0);
        (0..256)
            .map(|i| {
                let [r, g, b] = rgb(i);
                let target = if light { [r, g, b].map(|c| (c * 1.5).min(1.0)) } else { [r, g, b].map(|c| c * 0.6) };
                (0..256usize)
                    .filter(|&j| !light || !(229..=245).contains(&j))
                    .min_by(|&a, &b| {
                        let d = |j: usize| rgb(j).iter().zip(&target).map(|(c, t)| (c - t).abs()).sum::<f64>();
                        d(a).total_cmp(&d(b))
                    })
                    .unwrap_or(i) as u8
            })
            .collect()
    }

    /// `img` rolled so that tiling it from a box's corner puts texel
    /// (`dx`, `dy`) there: the original tiles panel textures from the
    /// screen's origin, not the panel's.
    pub fn rolled(&mut self, images: &mut Assets<Image>, img: &SpriteImage, dx: u32, dy: u32) -> Handle<Image> {
        if dx == 0 && dy == 0 {
            return img.handle.clone();
        }
        let key = (img.handle.id(), dx, dy);
        if let Some(h) = self.rolled.get(&key) {
            return h.clone();
        }
        let Some(src) = images.get(&img.handle).and_then(|i| i.data.clone()) else { return img.handle.clone() };
        let (w, h) = (img.w as usize, img.h as usize);
        if src.len() < w * h * 4 {
            return img.handle.clone();
        }
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let s = (((y + dy as usize) % h) * w + (x + dx as usize) % w) * 4;
                let d = (y * w + x) * 4;
                out[d..d + 4].copy_from_slice(&src[s..s + 4]);
            }
        }
        let handle = images.add(make_image(img.w, img.h, out));
        self.rolled.insert(key, handle.clone());
        handle
    }

    /// A GIF from the data as a texture, optionally recoloured with a `.col`
    /// palette (the battle palettes remap the sky ramp).
    pub fn gif(&mut self, images: &mut Assets<Image>, path: &str, col: Option<&str>) -> Option<SpriteImage> {
        let key = format!("{path}|{}", col.unwrap_or(""));
        if let Some(c) = self.gifs.get(&key) {
            return c.clone();
        }
        let img = self.data.vfs.read(path).and_then(|b| ns_formats::IndexedImage::decode_gif(&b).ok()).map(|mut img| {
            if let Some(p) = col.and_then(|c| self.data.vfs.read(c)).and_then(|d| Palette::from_col(&d).ok()) {
                img.palette = p;
            }
            SpriteImage {
                handle: images.add(make_image(img.width, img.height, img.to_rgba())),
                x0: 0,
                y0: 0,
                w: img.width,
                h: img.height,
            }
        });
        self.gifs.insert(key, img.clone());
        img
    }

    /// A Technical Help file (`readme.hlp`) from `help/`.
    pub fn help_file(&self, name: &str) -> Option<std::sync::Arc<ns_formats::HelpFile>> {
        let key = name.to_ascii_lowercase();
        let mut cache = self.help.lock().ok()?;
        cache
            .entry(key.clone())
            .or_insert_with(|| {
                let bytes = self.data.vfs.read(&format!("help/{key}"))?;
                match ns_formats::HelpFile::parse(&bytes) {
                    Ok(h) => Some(std::sync::Arc::new(h)),
                    Err(e) => {
                        eprintln!("help/{key}: {e}");
                        None
                    }
                }
            })
            .clone()
    }

    /// Picture `|bm<n>` of a Technical Help file as a texture.
    pub fn help_picture(&mut self, images: &mut Assets<Image>, file: &str, n: u16) -> Option<SpriteImage> {
        let key = format!("@hlp:{}:{n}", file.to_ascii_lowercase());
        if let Some(c) = self.gifs.get(&key) {
            return c.clone();
        }
        let img = self.help_file(file).and_then(|h| {
            let p = h.pictures.get(&n)?;
            Some(SpriteImage { handle: images.add(make_image(p.width, p.height, p.rgba.clone())), x0: 0, y0: 0, w: p.width, h: p.height })
        });
        self.gifs.insert(key, img.clone());
        img
    }

    /// Frame line `line`'s placing point (see [`Frame::point`]).
    pub fn frame_point(&self, type_name: &str, line: usize) -> Option<(i16, i16)> {
        let bank = self.data.unit(type_name)?.bank?;
        self.data.shapes.banks[bank].frames.get(line).map(|f| f.point)
    }

    /// Frame line `line`'s box about its hotspot: left, top, width, height.
    pub fn frame_rect(&self, type_name: &str, line: usize) -> Option<(i32, i32, u32, u32)> {
        let bank = self.data.unit(type_name)?.bank?;
        let f = self.data.shapes.banks[bank].frames.get(line)?;
        Some((f.x0, f.y0, f.width, f.height))
    }

    pub fn type_frames(&self, type_name: &str) -> Option<&TypeFrames> {
        self.frames.get(&type_name.to_ascii_lowercase())
    }

    /// Texture for frame line `line` of a type; `shadow` selects the
    /// secondary image rendered as a black silhouette.
    /// The line of frame `n` of a type's cluster `letters` (the frames
    /// whose label starts with them, in order), as `~[Itype.B4]` and
    /// `<!"type.B4">` name a picture: `n` counts from 0, so `icon.B0` is
    /// the frame labelled `B01`.
    pub fn cluster_line(&self, type_name: &str, letters: &str, n: usize) -> Option<usize> {
        let frames = &self.data.unit(type_name)?.def.frames;
        let in_cluster = |l: &str| l.len() > letters.len() && l[..letters.len()].eq_ignore_ascii_case(letters) && l[letters.len()..].chars().all(|c| c.is_ascii_digit());
        frames.iter().enumerate().filter(|(_, f)| in_cluster(&f.label)).nth(n).map(|(i, _)| i)
    }

    /// The number of frames in a type's cluster `letters`.
    pub fn cluster_len(&self, type_name: &str, letters: &str) -> usize {
        (0..).take_while(|&n| self.cluster_line(type_name, letters, n).is_some()).count()
    }

    /// A Rank's picture (`getRankIcon`): the `icon`
    /// type's `B` cluster holds the minor ranks and its `C` cluster the
    /// major ones, so Rank r is `B(r mod 10)`, after `C(r / 10 - 1)` from
    /// Rank 10 on, side by side.
    pub fn rank_icon(&mut self, images: &mut Assets<Image>, rank: u8) -> Option<SpriteImage> {
        if let Some(c) = self.ranks.get(&rank) {
            return c.clone();
        }
        let minors = self.cluster_len("icon", "B").max(1);
        let majors = self.cluster_len("icon", "C");
        let rank = (rank as usize).min((minors * (majors + 1)).saturating_sub(1));
        let mut parts = Vec::new();
        if rank >= minors {
            parts.extend(self.cluster_line("icon", "C", rank / minors - 1));
        }
        parts.extend(self.cluster_line("icon", "B", rank % minors));
        let bank = self.data.unit("icon").and_then(|u| u.bank);
        let frames: Vec<Frame> = parts.iter().filter_map(|&l| bank.and_then(|b| self.data.shapes.banks[b].frames.get(l)).cloned()).filter(|f| !f.is_empty()).collect();
        let img = (!frames.is_empty()).then(|| {
            let w: u32 = frames.iter().map(|f| f.width).sum();
            let h = frames.iter().map(|f| f.height).max().unwrap_or(1);
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            let mut x0 = 0;
            for f in &frames {
                let src = f.to_rgba(&self.palette);
                for y in 0..f.height {
                    let from = (y * f.width * 4) as usize;
                    let to = ((y * w + x0) * 4) as usize;
                    rgba[to..to + (f.width * 4) as usize].copy_from_slice(&src[from..from + (f.width * 4) as usize]);
                }
                x0 += f.width;
            }
            SpriteImage { handle: images.add(make_image(w, h, rgba)), x0: frames[0].x0, y0: frames[0].y0, w, h }
        });
        self.ranks.insert(rank as u8, img.clone());
        img
    }

    pub fn get(&mut self, images: &mut Assets<Image>, type_name: &str, line: usize, shadow: bool) -> Option<SpriteImage> {
        let u = self.data.unit(type_name)?;
        let bank = u.bank?;
        let lines = u.def.frames.len();
        let key = (bank, line, shadow);
        if let Some(c) = self.cache.get(&key) {
            return c.clone();
        }
        let b = &self.data.shapes.banks[bank];
        let frame: Option<&Frame> = if shadow { b.secondary(line, lines) } else { b.frames.get(line) };
        let img = frame.filter(|f| !f.is_empty()).map(|f| {
            let rgba = if shadow {
                f.mask.iter().flat_map(|&m| if m { [0, 0, 0, 255] } else { [0, 0, 0, 0] }).collect()
            } else {
                f.to_rgba(&self.palette)
            };
            SpriteImage { handle: images.add(make_image(f.width, f.height, rgba)), x0: f.x0, y0: f.y0, w: f.width, h: f.height }
        });
        self.cache.insert(key, img.clone());
        img
    }
}
