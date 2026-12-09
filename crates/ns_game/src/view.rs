//! Draws the simulation with the original sprites.
//!
//! Board cell (x, y) covers screen pixels [x*16, x*16+16) x [y*11, y*11+11)
//! (y down); Bevy's y axis points up, so translations negate y. Draw order
//! follows the original's z-order bands (sky, island, bridge, emplacements,
//! flyers) with painter's ordering by screen row inside a band.

use std::collections::HashMap;

use bevy::audio::{AudioSinkPlayback, Volume};
use bevy::prelude::*;
use ns_sim::bridge::bridge_side;
use ns_sim::world::{Entity as SimEntity, EntityId, Ground};
use ns_sim::{Event, Kind, UNIT};

use crate::session::Game;
use crate::sprites::{SpriteImage, Sprites, CELL_H, CELL_W};

#[derive(Component)]
pub struct TerrainSprite;
/// Sprite of a simulation entity (the id is kept for inspectors and mods).
#[derive(Component)]
#[allow(dead_code)]
pub struct UnitSprite(pub EntityId);
#[derive(Component)]
#[allow(dead_code)]
pub struct ShadowSprite(pub EntityId);
#[derive(Component)]
pub struct ProjectileSprite;
#[derive(Component)]
pub struct Effect {
    pub type_name: String,
    pub frames: Vec<usize>,
    pub anchor: Vec2,
    pub age: f32,
}
#[derive(Component)]
pub struct Sky;

#[derive(Resource, Default)]
pub struct ViewState {
    terrain_hash: u64,
    units: HashMap<EntityId, (Entity, Option<Entity>)>,
    pub sounds: HashMap<String, Option<Handle<AudioSource>>>,
}

const Z_SKY: f32 = -100.0;
const Z_ISLAND: f32 = -50.0;
const Z_FRINGE: f32 = -60.0;
const Z_BRIDGE: f32 = -40.0;
const Z_SHADOW: f32 = -30.0;
const Z_UNITS: f32 = 0.0;
const Z_AIR: f32 = 50.0;

/// Painter's depth inside a band from the anchor's screen row.
fn depth(band: f32, anchor_y_px: f32) -> f32 {
    band + anchor_y_px * 0.001
}

pub fn player_color(name: &str) -> Color {
    match name.to_ascii_lowercase().as_str() {
        "blue" => Color::srgb(0.25, 0.45, 1.0),
        "red" => Color::srgb(0.95, 0.2, 0.15),
        "green" => Color::srgb(0.2, 0.85, 0.3),
        "yellow" => Color::srgb(1.0, 0.9, 0.2),
        "purple" => Color::srgb(0.7, 0.3, 0.9),
        "orange" => Color::srgb(1.0, 0.55, 0.1),
        "cyan" | "lightblue" => Color::srgb(0.2, 0.9, 0.9),
        "white" => Color::srgb(0.95, 0.95, 0.95),
        _ => Color::srgb(0.9, 0.9, 0.9),
    }
}

/// The battle sky: `Gifcloud.gif` coloured by `gifcloud.col`, as in the
/// original game (the GIF's own palette is a placeholder ramp).
/// Its cloud entries flash with distant thunder ([`crate::ambient`]).
pub fn spawn_sky(mut commands: Commands, mut sprites: ResMut<Sprites>, mut images: ResMut<Assets<Image>>, game: Res<Game>) {
    let cloud = sprites.data.vfs.read("d/Gifcloud.gif").and_then(|b| ns_formats::IndexedImage::decode_gif(&b).ok()).and_then(|mut img| {
        img.palette = sprites.data.vfs.read("d/gifcloud.col").and_then(|d| ns_formats::Palette::from_col(&d).ok())?;
        Some(img)
    });
    let (handle, tw, th) = match cloud {
        Some(img) => {
            let sky = crate::ambient::SkyPalette::new(&img, &mut images);
            let out = (sky.image.clone(), img.width as f32, img.height as f32);
            commands.insert_resource(sky);
            out
        }
        None => {
            commands.remove_resource::<crate::ambient::SkyPalette>();
            let Some(img) = sprites.gif(&mut images, "d/sunny.gif", None) else { return };
            (img.handle.clone(), img.w as f32, img.h as f32)
        }
    };
    let (bw, bh) = (game.world.width as f32 * CELL_W, game.world.height as f32 * CELL_H);
    let mut y = -th;
    while y < bh + th {
        let mut x = -tw;
        while x < bw + tw {
            commands.spawn((
                Sprite::from_image(handle.clone()),
                Transform::from_xyz(x + tw / 2.0, -(y + th / 2.0), Z_SKY),
                Sky,
            ));
            x += tw;
        }
        y += th;
    }
}

fn hash_cell(x: i32, y: i32) -> u64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 29;
    h
}

fn pick<'a>(sprites: &'a Sprites, ty: &str, side: u8, orient: u8, x: i32, y: i32) -> Option<usize> {
    let tf = sprites.type_frames(ty)?;
    let v = tf.by_key.get(&(side, orient))?;
    Some(v[(hash_cell(x, y) % v.len() as u64) as usize])
}

/// Edge farms, as `populateTerritory` lays them on every
/// territory: 20 for each 16-by-16 chunk, each at a random spot of its
/// ground with the 3-by-3 cells round it, up to 30000 tries. They show
/// on the rim, where `edgefarm.type` has a farmed twin of each `isle.type`
/// edge frame (inside, its frames are plain grass).
fn edge_farms(w: &ns_sim::World) -> std::collections::HashSet<(i32, i32)> {
    // A mission's farms are the original's, laid by the simulation.
    let laid: std::collections::HashSet<(i32, i32)> =
        (0..w.height).flat_map(|y| (0..w.width).map(move |x| (x, y))).filter(|&(x, y)| w.cell(x, y).is_some_and(|c| c.farm)).collect();
    if !laid.is_empty() {
        return laid;
    }
    // A generated map: the port's own placement in the same manner,
    // drawn only.
    let mut farms = std::collections::HashSet::new();
    for (i, isl) in w.islands.iter().enumerate() {
        let mine = |x: i32, y: i32| w.cell(x, y).is_some_and(|c| c.ground == Ground::Island(i as u16));
        let cells = (isl.y..isl.y + isl.h).flat_map(|y| (isl.x..isl.x + isl.w).map(move |x| (x, y))).filter(|&(x, y)| mine(x, y)).count();
        // Geyser islets are no territory.
        if cells < 64 {
            continue;
        }
        let mut left = 20 * cells.div_ceil(256);
        let mut seed = 0x2545_F491_4F6C_DD1D_u64 ^ (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = |n: i32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as i32
        };
        for _ in 0..30_000 {
            if left == 0 {
                break;
            }
            let (x, y) = (isl.x + next(isl.w), isl.y + next(isl.h));
            if !mine(x, y) || !farms.insert((x, y)) {
                continue;
            }
            left -= 1;
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                if left > 0 && mine(x + dx, y + dy) && farms.insert((x + dx, y + dy)) {
                    left -= 1;
                }
            }
        }
    }
    farms
}

/// Island autotile: side letters follow `isle.type` (A fill, B left edge,
/// C top, D right, E bottom, F/G/H/I outer corners, AB..AE inner corners).
fn isle_tile(land: impl Fn(i32, i32) -> bool, x: i32, y: i32) -> (u8, u8, bool) {
    let (n, e, s, w) = (land(x, y - 1), land(x + 1, y), land(x, y + 1), land(x - 1, y));
    match (n, e, s, w) {
        (true, true, true, true) => {
            if !land(x - 1, y + 1) {
                (b'A', b'B', true)
            } else if !land(x - 1, y - 1) {
                (b'A', b'C', false)
            } else if !land(x + 1, y - 1) {
                (b'A', b'D', false)
            } else if !land(x + 1, y + 1) {
                (b'A', b'E', true)
            } else {
                (b'A', b'A', false)
            }
        }
        (true, true, true, false) => (b'B', b'F', false),
        (false, true, true, true) => (b'C', b'G', false),
        (true, false, true, true) => (b'D', b'H', false),
        (true, true, false, true) => (b'E', b'I', true),
        (false, true, true, false) => (b'F', b'L', false),
        (false, false, true, true) => (b'G', b'M', false),
        (true, false, false, true) => (b'H', b'N', true),
        (true, true, false, false) => (b'I', b'O', true),
        _ => (b'A', b'A', false),
    }
}

pub fn sync_terrain(
    mut commands: Commands,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    game: Res<Game>,
    mut state: ResMut<ViewState>,
    old: Query<Entity, With<TerrainSprite>>,
) {
    let w = &game.world;
    let mut h: u64 = 1469598103934665603;
    for c in &w.cells {
        let v = match c.ground {
            Ground::Sky => 0,
            Ground::Island(i) => 1 + i as u64 * 4,
            Ground::Bridge(p) => 2 + p as u64 * 4 + if c.bridge_hp < ns_sim::world::CRACKED { 1 << 20 } else { 0 },
            Ground::Platform(p) => 3 + p as u64 * 4,
        };
        h = (h ^ v).wrapping_mul(1099511628211);
    }
    if h == state.terrain_hash {
        return;
    }
    state.terrain_hash = h;
    for e in &old {
        commands.entity(e).despawn();
    }
    let land = |x: i32, y: i32| w.cell(x, y).is_some_and(|c| matches!(c.ground, Ground::Island(_)));
    let walk = |x: i32, y: i32| w.cell(x, y).is_some_and(|c| c.ground != Ground::Sky);
    let farms = edge_farms(w);
    for y in 0..w.height {
        for x in 0..w.width {
            let c = w.cell(x, y).unwrap();
            let anchor = Vec2::new(x as f32 * CELL_W + 15.0, y as f32 * CELL_H + 10.0);
            match c.ground {
                Ground::Sky => {}
                Ground::Island(_) => {
                    let (side, orient, fringe) = isle_tile(land, x, y);
                    let line = if (side, orient) == (b'A', b'A') {
                        // Interior: the 82 grass variations ("scrambler").
                        sprites.type_frames("isle").and_then(|tf| {
                            let mut all: Vec<usize> = tf.by_key.get(&(b'A', b'A')).cloned().unwrap_or_default();
                            all.extend(tf.by_key.get(&(b'A', b'P')).cloned().unwrap_or_default());
                            (!all.is_empty()).then(|| all[(hash_cell(x, y) % all.len() as u64) as usize])
                        })
                    } else {
                        pick(&sprites, "isle", side, orient, x, y)
                    };
                    // A farm keeps its piece's frame (`matchframe`); inland
                    // that is rough grass (`AA`, `rgrass.gif`).
                    let farm = farms
                        .contains(&(x, y))
                        .then(|| pick(&sprites, "edgefarm", side, orient, x, y))
                        .flatten()
                        .and_then(|l| sprites.get(&mut images, "edgefarm", l, false));
                    if let Some(img) = farm.or_else(|| line.and_then(|l| sprites.get(&mut images, "isle", l, false))) {
                        spawn_at(&mut commands, &img, anchor, depth(Z_ISLAND, anchor.y), TerrainSprite);
                    }
                    if fringe && !land(x, y + 1) {
                        let n = sprites.type_frames("fringe").map(|t| t.lines).unwrap_or(0);
                        if n > 0 {
                            let l = (hash_cell(x, y) % 9) as usize;
                            if let Some(img) = sprites.get(&mut images, "fringe", l.min(n - 1), false) {
                                let a = Vec2::new(anchor.x, anchor.y + 43.0);
                                spawn_at(&mut commands, &img, a, depth(Z_FRINGE, a.y), TerrainSprite);
                            }
                        }
                    }
                }
                Ground::Bridge(_) | Ground::Platform(_) => {
                    // The letter the tile was laid with, else from its
                    // neighbours.
                    let side = if c.letter != 0 { c.letter } else { bridge_side(walk(x, y - 1), walk(x + 1, y), walk(x, y + 1), walk(x - 1, y)) };
                    // Its variation; cracked (`setBridgeCracked`) adds 10, hardened shows the `hard` 20.
                    let cracked = matches!(c.ground, Ground::Bridge(_)) && c.bridge_hp < ns_sim::world::CRACKED;
                    let base = c.variant.max(1) as u32;
                    let image = if c.hardened { 20 } else if cracked { 10 + base } else { base };
                    let line = sprites.data.unit("bridge").and_then(|u| {
                        u.def
                            .find_frame(side, b'P', image)
                            .or_else(|| u.def.find_frame(side, b'P', if cracked { 11 } else { 1 }))
                            .or_else(|| u.def.find_frame(side, b'P', 1))
                    });
                    // In its owner's colours, like any bridge unit.
                    let owner = match c.ground {
                        Ground::Bridge(p) | Ground::Platform(p) => w.player(p).map_or(0, |p| ns_sim::mapgen::color_index(&p.color)),
                        _ => 0,
                    };
                    if let Some(img) = line.and_then(|l| sprites.get_colored(&mut images, "bridge", l, owner)) {
                        spawn_at(&mut commands, &img, anchor, depth(Z_BRIDGE, anchor.y), TerrainSprite);
                    }
                }
            }
        }
    }
}

fn spawn_at(commands: &mut Commands, img: &SpriteImage, anchor: Vec2, z: f32, marker: impl Bundle) -> Entity {
    let c = img.center(anchor);
    commands.spawn((Sprite::from_image(img.handle.clone()), Transform::from_xyz(c.x, c.y, z), marker)).id()
}

/// Anchor (hotspot) of a unit in board pixels.
pub fn unit_anchor(sprites: &Sprites, e: &SimEntity) -> Vec2 {
    let def = sprites.data.unit(&e.type_name).map(|u| &u.def);
    let rx = def.and_then(|d| d.float("hotFootRatioX")).unwrap_or(1.0) as f32;
    let ry = def.and_then(|d| d.float("hotFootRatioY")).unwrap_or(1.0) as f32;
    // The ratios place the hot foot inside the object's own cell, the
    // bottom-right one of its footprint, as fractions of a cell: the type
    // files keep the pixel values they came from beside them
    // (`//hotFootX = 1;` over `hotFootRatioX = 0.0625;`, a sixteenth).
    // Without them the hot foot is that cell's far corner.
    let (cx, cy) = ((e.x + e.foot_x - 1) as f32, (e.y + e.foot_y - 1) as f32);
    // A walker between two cells.
    let (ox, oy) = e.offset();
    let (ox, oy) = (ox as f32 * CELL_W / UNIT as f32, oy as f32 * CELL_H / UNIT as f32);
    Vec2::new((cx + rx.min(1.0)) * CELL_W - (rx >= 1.0) as u8 as f32 + ox, (cy + ry.min(1.0)) * CELL_H - (ry >= 1.0) as u8 as f32 + oy)
}

/// Which of the Priest's four events this is.
fn ev_kind(e: &Event) -> u8 {
    match e {
        Event::Stunned { .. } => 0,
        Event::Captured { .. } => 1,
        Event::Chained { .. } => 2,
        _ => 3,
    }
}

/// Where a unit stands; a Priest carried off rides on his transport.
pub fn held_anchor(sprites: &Sprites, w: &ns_sim::World, e: &SimEntity) -> Vec2 {
    match e.held_by.and_then(|h| w.entities.get(&h)).filter(|h| w.rules.get(&h.type_name).is_some_and(|r| r.walker)) {
        Some(carrier) => unit_anchor(sprites, carrier) - Vec2::new(0.0, 14.0),
        None => unit_anchor(sprites, e),
    }
}

/// Frame line to show for a unit right now.
pub fn unit_frame(sprites: &Sprites, kind: Option<Kind>, e: &SimEntity) -> Option<usize> {
    let tf = sprites.type_frames(&e.type_name)?;
    let anim = |v: &Vec<usize>, rate: u32| v[(e.age / rate) as usize % v.len()];
    // A Growing Ice Tower steps through its frames, one each 40/14 s.
    if e.type_name.eq_ignore_ascii_case(ns_sim::world::GROWING_ICE_TOWER) {
        let v = tf.by_side.get(&b'P')?;
        let k = (e.age as usize * v.len() / (40 * ns_sim::TICK_HZ as usize)).min(v.len() - 1);
        return Some(v[k]);
    }
    match kind {
        Some(Kind::Shooter) | Some(Kind::Aviary) | Some(Kind::Blocker) => {
            // Cannon convention: L north, M east, N south, O west.
            let side = match e.facing {
                0 | 1 => b'L',
                2 | 3 => b'M',
                4 | 5 => b'N',
                _ => b'O',
            };
            tf.by_side.get(&side).map(|v| v[0]).or(Some(tf.default))
        }
        Some(Kind::Priest) | Some(Kind::Mobile) => {
            // Walkers: `A` north, then clockwise (`priest.type`); the walk
            // cycle plays only on the move.
            // An Aerial Attacker has one side, its rotor turning always
            // (`sunFlyer.type` A00..A07).
            if tf.by_side.len() == 1 {
                if let Some(v) = tf.by_side.get(&b'A') {
                    return Some(anim(v, 2));
                }
            }
            let side = b'A' + e.facing % 8;
            let frame = |v: &Vec<usize>| if e.moving() { anim(v, 3) } else { v[0] };
            tf.by_side.get(&side).map(frame).or(Some(tf.default))
        }
        Some(Kind::Geyser) => tf.by_side.get(&b'A').map(|v| anim(v, 3)).or(Some(tf.default)),
        _ => Some(tf.default),
    }
}

/// The Altar is drawn as the original's two parts. Its ring is
/// `dais.type`: `P03` standing, and at each of the first four runes one
/// of its rune bridges burns (eleven frames) and is gone (`P04`..`P47`).
/// A captive chained on it is `altar.type`'s piece: `O` while he
/// struggles, `L` while the Sacrifice burns after the fifth rune. Returns the type and frame line to draw.
fn altar_art(sprites: &Sprites, w: &ns_sim::World, e: &SimEntity) -> Option<(String, usize)> {
    let is_altar = |a: &SimEntity| w.rules.get(&a.type_name).is_some_and(|r| r.kind == Kind::Altar);
    if is_altar(e) {
        let tf = sprites.type_frames("dais")?;
        // `dais.cpp`: an Altar of level 1, 2 or 3 is built on the first
        // three frames of line N, M or L (line 14 - level),
        // stands on frame 3, 64 or 120 of the bank (P03, P64, O20; set
        // when built and on an Upgrade),
        // and its five runes run eleven frames apart from there; the level is read back from the frame (below 64 one, below 120 two, else three).
        let level = (e.upgrades as usize).min(2);
        if !e.complete() {
            let v = tf.by_side.get(&[b'N', b'M', b'L'][level])?;
            let k = ((e.built_permille * 3 / 1000) as usize).min(2);
            return v.get(k).map(|&l| ("dais".to_string(), l));
        }
        let base = [3, 64, 120][level];
        // Each of the first four runes burns a rune bridge: eleven frames,
        // one each 0.1 s (`DaisType::burnBridge`, and
        // `daisBridgeBurnPeriod`); the fifth starts the fire.
        let lit = e.runes.min(4);
        let i = if lit == 0 {
            base
        } else {
            // It burns on while the Priest walks to his next place.
            let f = (e.rune_since * 10 / ns_sim::TICK_HZ + 1).min(11);
            base + ((lit - 1) * 11 + f) as usize
        };
        return (i < tf.lines).then(|| ("dais".to_string(), i));
    }
    let a = w.chained_to(e).and_then(|a| w.entities.get(&a))?;
    let tf = sprites.type_frames(&a.type_name)?;
    let fire = a.rune_since;
    let line = if a.runes >= ns_sim::world::RUNES {
        // The fire's frames, one each 0.12 s.
        let v = tf.by_side.get(&b'L')?;
        v[((fire * 100 / (12 * ns_sim::TICK_HZ)) as usize).min(v.len() - 1)]
    } else {
        let v = tf.by_side.get(&b'O')?;
        v[(a.age / 3) as usize % v.len()]
    };
    Some((a.type_name.clone(), line))
}

#[allow(clippy::too_many_arguments)]
pub fn sync_units(
    mut commands: Commands,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    game: Res<Game>,
    mut state: ResMut<ViewState>,
    mut q: Query<(&mut Sprite, &mut Transform), Without<ShadowSprite>>,
    mut qs: Query<(&mut Sprite, &mut Transform), With<ShadowSprite>>,
    gumps: Res<crate::gump::Gumps>,
) {
    let w = &game.world;
    let gone: Vec<EntityId> = state.units.keys().filter(|id| !w.entities.contains_key(id)).copied().collect();
    for id in gone {
        if let Some((e, s)) = state.units.remove(&id) {
            commands.entity(e).despawn();
            if let Some(s) = s {
                commands.entity(s).despawn();
            }
        }
    }
    for e in w.entities.values() {
        let rules = w.rules.get(&e.type_name);
        let kind = rules.map(|r| r.kind);
        // The Altar's ring, and a captive chained on it, have art of
        // their own.
        let art = altar_art(&sprites, w, e);
        let chained = w.chained_to(e).and_then(|a| w.entities.get(&a)).filter(|_| art.is_some());
        let (art_type, line) = match art {
            Some((t, l)) => (t, l),
            None => match unit_frame(&sprites, kind, e) {
                Some(l) => (e.type_name.clone(), l),
                None => continue,
            },
        };
        // The board draws a unit through its type's colour table for the
        // owner's colour (`typeColorTable[type]` block `colorRemap[owner]`).
        let colour = e.owner.and_then(|o| w.player(o)).map_or(0, |p| ns_sim::mapgen::color_index(&p.color));
        let Some(img) = sprites.get_colored(&mut images, &art_type, line, colour) else { continue };
        let shadow = sprites.get(&mut images, &art_type, line, true);
        let anchor = match chained {
            Some(a) => unit_anchor(&sprites, a),
            None => held_anchor(&sprites, w, e),
        };
        let c = img.center(anchor);
        let mut color = match e.owner.and_then(|o| w.player(o)) {
            Some(p) if !p.alive => Color::srgba(0.6, 0.6, 0.6, 1.0),
            _ => Color::WHITE,
        };
        // An immobilized or captive Priest glows in his force field.
        if (e.stunned || e.held_by.is_some()) && chained.is_none() {
            color = Color::srgb(0.65, 0.85, 1.0);
        }
        if !e.complete() {
            color = color.with_alpha(0.35 + 0.65 * e.built_permille as f32 / 1000.0);
        }
        // Paralysis tints a unit; Invisibility leaves a faint shimmer to
        // its owner and next to nothing to the rest.
        let tick = game.world.tick;
        if e.paralyzed_until > tick {
            color = Color::srgb(0.75, 0.6, 1.0).with_alpha(color.alpha());
        }
        if e.hidden_until > tick {
            color = color.with_alpha(color.alpha() * if e.owner == Some(game.me) { 0.35 } else { 0.06 });
        }
        // F2, "Hide buildings so you can see behind them".
        if gumps.hide_buildings && kind != Some(Kind::Mobile) && kind != Some(Kind::Geyser) {
            color = color.with_alpha(color.alpha() * 0.3);
        }
        let z = depth(if kind == Some(Kind::Mobile) { Z_AIR } else { Z_UNITS }, anchor.y) + if chained.is_some() { 0.001 } else { 0.0 };
        let entry = state.units.get(&e.id).copied();
        match entry {
            Some((ent, sh)) => {
                if let Ok((mut s, mut t)) = q.get_mut(ent) {
                    s.image = img.handle.clone();
                    s.color = color;
                    t.translation = Vec3::new(c.x, c.y, z);
                }
                if let (Some(sh), Some(simg)) = (sh, &shadow) {
                    if let Ok((mut s, mut t)) = qs.get_mut(sh) {
                        let sc = simg.center(anchor);
                        s.image = simg.handle.clone();
                        t.translation = Vec3::new(sc.x, sc.y, depth(Z_SHADOW, anchor.y));
                    }
                }
            }
            None => {
                let ent = commands
                    .spawn((Sprite { image: img.handle.clone(), color, ..default() }, Transform::from_xyz(c.x, c.y, z), UnitSprite(e.id)))
                    .id();
                let sh = shadow.map(|simg| {
                    let sc = simg.center(anchor);
                    commands
                        .spawn((
                            Sprite { image: simg.handle.clone(), color: Color::srgba(0.0, 0.0, 0.0, 0.35), ..default() },
                            Transform::from_xyz(sc.x, sc.y, depth(Z_SHADOW, anchor.y)),
                            ShadowSprite(e.id),
                        ))
                        .id()
                });
                state.units.insert(e.id, (ent, sh));
            }
        }
    }
}

/// The runes of a Sacrifice (`rune.type`, one frame line each), where
/// `DaisType::buildRune` puts them: rune `k` at the
/// Altar's far corner moved by the placing point of the Altar's frame
/// for it (`getRunePos`: `dais` line 3 + 11k). The one being
/// raised shows faint, as anything does that is being built.
#[derive(Component)]
pub struct RuneSprite;

pub fn sync_runes(mut commands: Commands, game: Res<Game>, mut sprites: ResMut<Sprites>, mut images: ResMut<Assets<Image>>, old: Query<Entity, With<RuneSprite>>) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let w = &game.world;
    for a in w.entities.values().filter(|a| a.ritual > 0 && w.rules.get(&a.type_name).is_some_and(|r| r.kind == Kind::Altar)) {
        let colour = a.owner.and_then(|o| w.player(o)).map_or(0, |p| ns_sim::mapgen::color_index(&p.color));
        let corner = unit_anchor(&sprites, a);
        for k in 0..ns_sim::world::runes_shown(a) {
            let Some((px, py)) = sprites.frame_point("dais", 3 + 11 * k as usize) else { continue };
            let Some(img) = sprites.get_colored(&mut images, "rune", k as usize, colour) else { continue };
            let anchor = corner + Vec2::new(px as f32, py as f32);
            let alpha = if k < a.runes {
                1.0
            } else {
                let settle = ns_sim::world::chant_ticks(k);
                0.35 + 0.65 * ((a.stage - settle) as f32 / w.rune_ticks(a.id).max(1) as f32).clamp(0.0, 1.0)
            };
            let c = img.center(anchor);
            commands.spawn((
                Sprite { image: img.handle.clone(), color: Color::WHITE.with_alpha(alpha), ..default() },
                Transform::from_xyz(c.x, c.y, depth(Z_UNITS, anchor.y) + 0.002),
                RuneSprite,
            ));
        }
    }
}

/// The fields between fence posts, cell by cell in `fenceShield.type`'s
/// art (`J` north-south, `K` east-west): the Barricade's force field, the
/// Acid Barricade's green, the Arc Spire's flickering pulse.
#[derive(Component)]
pub struct FieldSprite;

pub fn sync_fields(mut commands: Commands, game: Res<Game>, mut sprites: ResMut<Sprites>, mut images: ResMut<Assets<Image>>, time: Res<Time>, old: Query<Entity, With<FieldSprite>>) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let t = time.elapsed_secs();
    for (kind, _, x0, y0, x1, y1) in game.world.fence_fields() {
        let vertical = x1 - x0 <= UNIT;
        let Some(img) = sprites.by_label(&mut images, "fenceShield", if vertical { "J00" } else { "K00" }) else { continue };
        let color = match kind.to_ascii_lowercase().as_str() {
            "rainfence" => Color::srgba(0.55, 1.0, 0.45, 0.8),
            "thunderfence" => Color::srgba(0.7, 0.85, 1.0, if (t * 12.0) as i32 % 3 == 0 { 0.3 } else { 0.9 }),
            _ => Color::WHITE,
        };
        let (cx0, cy0, cx1, cy1) = ((x0 / UNIT) as i32, (y0 / UNIT) as i32, ((x1 - 1) / UNIT) as i32, ((y1 - 1) / UNIT) as i32);
        for y in cy0..=cy1 {
            for x in cx0..=cx1 {
                let anchor = Vec2::new(x as f32 * CELL_W + 15.0, y as f32 * CELL_H + 10.0);
                let c = img.center(anchor);
                commands.spawn((Sprite { image: img.handle.clone(), color, ..default() }, Transform::from_xyz(c.x, c.y, depth(Z_UNITS, anchor.y) + 0.002), FieldSprite));
            }
        }
    }
}

/// Owner banners: a small coloured marker on each owned building.
#[derive(Component)]
pub struct OwnerMark;

pub fn sync_marks(mut commands: Commands, game: Res<Game>, gumps: Res<crate::gump::Gumps>, old: Query<Entity, With<OwnerMark>>) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let w = &game.world;
    for e in w.entities.values() {
        let Some(p) = e.owner.and_then(|o| w.player(o)) else { continue };
        let x = e.x as f32 * CELL_W + 3.0;
        let y = (e.y + e.foot_y) as f32 * CELL_H - 3.0;
        let hp = w.rules.get(&e.type_name).map(|r| e.hp as f32 / r.max_hp_milli.max(1) as f32).unwrap_or(1.0);
        if !gumps.hide_ownership {
            commands.spawn((
                Sprite { color: player_color(&p.color), custom_size: Some(Vec2::new(4.0, 4.0)), ..default() },
                Transform::from_xyz(x, -y, 40.0),
                OwnerMark,
            ));
        }
        if hp < 0.999 {
            let width = e.foot_x as f32 * CELL_W - 4.0;
            commands.spawn((
                Sprite { color: Color::srgba(0.1, 0.1, 0.1, 0.8), custom_size: Some(Vec2::new(width, 2.0)), ..default() },
                Transform::from_xyz(e.x as f32 * CELL_W + 2.0 + width / 2.0, -(e.y as f32 * CELL_H - 2.0), 41.0),
                OwnerMark,
            ));
            commands.spawn((
                Sprite {
                    color: Color::srgb(1.0 - hp, hp, 0.1),
                    custom_size: Some(Vec2::new(width * hp.max(0.0), 2.0)),
                    ..default()
                },
                Transform::from_xyz(e.x as f32 * CELL_W + 2.0 + width * hp.max(0.0) / 2.0, -(e.y as f32 * CELL_H - 2.0), 42.0),
                OwnerMark,
            ));
        }
    }
}

/// A Storm Crystal over the head of each walker carrying one.
#[derive(Component)]
pub struct CargoSprite;

pub fn sync_cargo(
    mut commands: Commands,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    game: Res<Game>,
    old: Query<Entity, With<CargoSprite>>,
) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let w = &game.world;
    // The force field round an immobilized or captive Priest.
    let field = sprites.type_frames("forceField").filter(|t| !t.world.is_empty()).map(|t| t.world.clone());
    for e in w.entities.values().filter(|e| e.stunned || e.held_by.is_some()) {
        let Some(lines) = &field else { break };
        let line = lines[(e.age as usize / 3) % lines.len()];
        let Some(img) = sprites.get(&mut images, "forceField", line, false) else { continue };
        let a = held_anchor(&sprites, w, e);
        let c = img.center(a);
        commands.spawn((
            Sprite { image: img.handle.clone(), color: Color::srgba(1.0, 1.0, 1.0, 0.8), ..default() },
            Transform::from_xyz(c.x, c.y, depth(Z_AIR, a.y + 31.0)),
            CargoSprite,
        ));
    }
    let line = sprites.type_frames("nugget").map(|t| t.default);
    let Some(img) = line.and_then(|l| sprites.get(&mut images, "nugget", l, false)) else { return };
    // A crystal lying about keeps its worth in `cargo` too: only walkers'.
    for e in w.entities.values().filter(|e| e.cargo > 0 && w.rules.get(&e.type_name).is_some_and(|r| r.walker)) {
        let a = unit_anchor(&sprites, e) - Vec2::new(0.0, 22.0);
        let c = img.center(a);
        commands.spawn((Sprite::from_image(img.handle.clone()), Transform::from_xyz(c.x, c.y, depth(Z_AIR, a.y + 30.0)), CargoSprite));
    }
}

pub fn sync_projectiles(
    mut commands: Commands,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    game: Res<Game>,
    old: Query<Entity, With<ProjectileSprite>>,
) {
    for e in &old {
        commands.entity(e).despawn();
    }
    for p in &game.world.projectiles {
        let px = Vec2::new(p.x as f32 * CELL_W / UNIT as f32, p.y as f32 * CELL_H / UNIT as f32 - 12.0);
        let line = sprites.type_frames(&p.kind).filter(|t| !t.world.is_empty()).map(|t| t.world[(p.age as usize / 2) % t.world.len()]);
        let img = line.and_then(|l| sprites.get(&mut images, &p.kind, l, false));
        match img {
            Some(img) => {
                let c = img.center(px);
                commands.spawn((Sprite::from_image(img.handle.clone()), Transform::from_xyz(c.x, c.y, Z_AIR + 10.0), ProjectileSprite));
            }
            None => {
                commands.spawn((
                    Sprite { color: Color::srgb(1.0, 0.9, 0.4), custom_size: Some(Vec2::splat(3.0)), ..default() },
                    Transform::from_xyz(px.x, -px.y, Z_AIR + 10.0),
                    ProjectileSprite,
                ));
            }
        }
    }
}

/// Turns simulation events into explosions and sounds.
pub fn consume_events(
    mut commands: Commands,
    mut game: ResMut<Game>,
    sprites: Res<Sprites>,
    mut state: ResMut<ViewState>,
    mut audio: ResMut<Assets<AudioSource>>,
    time: Res<Time>,
    settings: Res<crate::Settings>,
    mut music: ResMut<crate::music::Music>,
    window: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cam: Query<&Transform, With<crate::hud::MainCamera>>,
) {
    let events = std::mem::take(&mut game.events);
    let now = time.elapsed_secs_f64();
    let me = game.me;
    // Interface sounds play centred; board sounds come from where they
    // happen (stereo, "Speaker Swap L/R").
    let mut sounds: Vec<String> = std::mem::take(&mut game.ui_sounds);
    let mut placed: Vec<(String, Vec2)> = Vec::new();
    let cell = |x: i32, y: i32| Vec2::new(x as f32 * CELL_W + CELL_W / 2.0, -(y as f32 * CELL_H + CELL_H / 2.0));
    for ev in events {
        match ev {
            Event::Hit { x, y, kind } => {
                let effect = if kind.contains("thunder") { "bombExplodeMedium" } else { "bombExplodeSmall" };
                spawn_effect(&mut commands, &sprites, effect, Vec2::new(x as f32 * CELL_W / UNIT as f32, y as f32 * CELL_H / UNIT as f32));
            }
            Event::Destroyed { type_name, owner, x, y, .. } => {
                let anchor = Vec2::new(x as f32 * CELL_W + 16.0, y as f32 * CELL_H + 11.0);
                spawn_effect(&mut commands, &sprites, "bombExplodeLarge", anchor);
                placed.push(("bigExplosion.wav".into(), cell(x, y)));
                if owner == Some(me) {
                    game.last_lost = Some((x, y));
                }
                let _ = type_name;
            }
            // A Spell learned or cast: its own `activeSound` and
            // `fireSound`, and its art where it goes off.
            Event::SpellLearned { id, spell } => {
                let snd = sprites.data.unit(&spell).and_then(|u| u.def.string("activeSound").map(String::from));
                if let (Some(snd), Some(e)) = (snd, game.world.entities.get(&id)) {
                    placed.push((snd, cell(e.x, e.y)));
                }
            }
            Event::SpellCast { spell, x, y, .. } => {
                let at = Vec2::new(x as f32 * CELL_W / UNIT as f32, y as f32 * CELL_H / UNIT as f32);
                spawn_effect(&mut commands, &sprites, &spell, at);
                if let Some(snd) = sprites.data.unit(&spell).and_then(|u| u.def.string("fireSound").map(String::from)) {
                    placed.push((snd, cell((x / UNIT) as i32, (y / UNIT) as i32)));
                }
            }
            Event::Placed { id, player, .. } if player == me => {
                game.recent.retain(|r| *r != id);
                game.recent.push(id);
                if game.recent.len() > 5 {
                    game.recent.remove(0);
                }
            }
            Event::Chat { from, to, text } => {
                let me_bit = ns_sim::world::bit(me);
                let for_me = to == 0 || to & me_bit != 0 || from == me;
                if for_me && game.ignored & ns_sim::world::bit(from) == 0 {
                    // To one player only: shown as `<<name>>`.
                    let private = to.count_ones() == 1;
                    game.chat.push(crate::session::ChatLine { from, to, private, text, at: now });
                    if game.chat.len() > 100 {
                        game.chat.remove(0);
                    }
                    if from != me {
                        sounds.push("newChatMessage.wav".into());
                    }
                }
            }
            Event::AllianceRequested { from, to } if to == me => {
                let name = game.world.player(from).map(|p| p.name.clone()).unwrap_or_default();
                game.say(now, format!("{name} requests an Alliance"));
                game.alliance_offers.push(from);
                sounds.push("newWarnMessage.wav".into());
            }
            Event::AllianceComplete { a, b } => {
                let n = |p| game.world.player(p).map(|p| p.name.clone()).unwrap_or_default();
                let text = format!("{} and {} are now Allies", n(a), n(b));
                game.alliance_offers.retain(|o| *o != a && *o != b);
                game.say(now, text);
                sounds.push("newWarnMessage.wav".into());
            }
            Event::AllianceBroken { a, b } => {
                let n = |p| game.world.player(p).map(|p| p.name.clone()).unwrap_or_default();
                let text = format!("{} and {} have broken their Alliance.", n(a), n(b));
                game.say(now, text);
                sounds.push("newWarnMessage.wav".into());
            }
            // "~w%s wishes to declare a Draw".
            Event::DrawOffered { from } if from != me => {
                let name = game.world.player(from).map(|p| p.name.clone()).unwrap_or_default();
                game.say(now, format!("{name} wishes to declare a Draw"));
                sounds.push("newWarnMessage.wav".into());
            }
            Event::Gift { from, to, .. } if to == me => {
                let name = game.world.player(from).map(|p| p.name.clone()).unwrap_or_default();
                game.say(now, format!("{name} sent you Storm Power"));
                sounds.push("newWarnMessage.wav".into());
            }
            Event::Fired { from, .. } => {
                if let Some(e) = game.world.entities.get(&from) {
                    if let Some(s) = sprites.data.unit(&e.type_name).and_then(|u| u.def.string("fireSound")) {
                        placed.push((s.to_string(), cell(e.x, e.y)));
                    }
                }
            }
            Event::Built { id, type_name } => {
                let s = sprites.data.unit(&type_name).and_then(|u| u.def.string("buildDoneSound")).unwrap_or("buildDone.wav");
                match game.world.entities.get(&id) {
                    Some(e) => placed.push((s.to_string(), cell(e.x, e.y))),
                    None => sounds.push(s.to_string()),
                }
            }
            Event::BridgePlaced { player, .. } if player == me => sounds.push("bridgeHardenCast.wav".into()),
            Event::BridgeFell { x, y } => placed.push(("bridgeFall.WAV".into(), cell(x, y))),
            Event::Rejected { player, reason } if player == me => game.say(now, reason),
            Event::Defeated { player } => {
                let text = if player == me {
                    "Your high priest has fallen".to_string()
                } else {
                    let name = game.world.player(player).map(|p| p.name.clone()).unwrap_or_default();
                    format!("{name}'s high priest has fallen")
                };
                if player != me {
                    music.cue = Some("sacrifice.mus");
                }
                game.say(now, text);
            }
            Event::IslandClaimed { player, .. } if player == me => game.say(now, "Island claimed"),
            // Capture and Sacrifice (`help.english`, "How To Capture and
            // Sacrifice").
            Event::Stunned { id } | Event::Captured { priest: id, .. } | Event::Chained { priest: id, .. } | Event::Freed { priest: id } => {
                let Some(owner) = game.world.entities.get(&id).map(|p| p.owner) else { continue };
                let whose = match owner {
                    Some(o) if o == me => "Your High Priest".to_string(),
                    o => format!("{}'s High Priest", o.and_then(|o| game.world.player(o)).map(|p| p.name.clone()).unwrap_or_default()),
                };
                let what = match ev_kind(&ev) {
                    0 => "is immobilized",
                    1 => "has been captured",
                    2 => "is chained in the Sacrificial Circle",
                    _ => "is free",
                };
                game.say(now, format!("{whose} {what}"));
                if owner == Some(me) && ev_kind(&ev) < 3 {
                    sounds.push("newWarnMessage.wav".into());
                }
            }
            Event::Rune { altar, n } => {
                if let Some(a) = game.world.entities.get(&altar) {
                    placed.push(("buildDone.wav".into(), cell(a.x + a.foot_x / 2, a.y + a.foot_y / 2)));
                    if a.owner == Some(me) {
                        game.say(now, format!("Rune {n} of {}", ns_sim::world::RUNES));
                    }
                }
            }
            Event::Sacrificed { player, by } => {
                let n = |p| game.world.player(p).map(|p| p.name.clone()).unwrap_or_default();
                let text = if by == me { format!("You have sacrificed {}'s High Priest", n(player)) } else { format!("{} has sacrificed {}'s High Priest", n(by), n(player)) };
                game.say(now, text);
                game.sacrifices.push((player, by));
            }
            Event::CrystalDropped { id } => {
                if let Some(e) = game.world.entities.get(&id) {
                    if let Some(s) = sprites.data.unit(&e.type_name).and_then(|u| u.def.string("dropSound")) {
                        placed.push((s.to_string(), cell(e.x, e.y)));
                    }
                }
            }
            Event::Produced { player, type_name } if player == me => {
                let name = game.world.rules.get(&type_name).map(|r| r.description.clone()).unwrap_or(type_name);
                game.say(now, format!("{name} is ready"));
                sounds.push("getPiece.wav".into());
            }
            _ => {}
        }
    }
    if settings.mute {
        return;
    }
    let effect = Volume::Linear(settings.prefs.volume.clamp(1, 5) as f32 / 5.0);
    // Two ears a screen apart: a sound at the screen centre is at full
    // volume, one at an edge is mostly in one speaker, and further away
    // it fades.
    let win_w = window.single().map(|w| w.width()).unwrap_or(1280.0);
    let scale = sound_scale(win_w, cam.single().map(|t| t.scale.x).unwrap_or(1.0));
    placed.sort_by(|a, b| a.0.cmp(&b.0));
    placed.dedup_by(|a, b| a.0 == b.0);
    sounds.sort();
    sounds.dedup();
    let all = sounds.into_iter().map(|s| (s, None)).chain(placed.into_iter().map(|(s, p)| (s, Some(p))));
    for (s, at) in all.take(6) {
        let handle = state
            .sounds
            .entry(s.to_ascii_lowercase())
            .or_insert_with(|| {
                let bytes = sound_bytes(&sprites.data, &s)?;
                Some(audio.add(AudioSource { bytes: bytes.into() }))
            })
            .clone();
        if let Some(h) = handle {
            spawn_sound(&mut commands, h, at, effect, scale);
        }
    }
}

/// Plays a sound once: centred, or from board point `at` in stereo.
pub fn spawn_sound(commands: &mut Commands, h: Handle<AudioSource>, at: Option<Vec2>, volume: Volume, scale: bevy::audio::SpatialScale) {
    let play = PlaybackSettings::DESPAWN.with_volume(volume);
    match at {
        Some(p) => {
            commands.spawn((AudioPlayer::new(h), play.with_spatial(true).with_spatial_scale(scale), Transform::from_xyz(p.x, p.y, 0.0)));
        }
        None => {
            commands.spawn((AudioPlayer::new(h), play));
        }
    }
}

/// A one-second 440 Hz tone as a WAVE file (for `--sound-probe`).
pub fn test_tone() -> Vec<u8> {
    let rate = 22050u32;
    let samples: Vec<i16> = (0..rate).map(|i| ((i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 12000.0) as i16).collect();
    let data = samples.len() as u32 * 2;
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

/// A sound by the name the game uses. The CD's files may carry a volume
/// suffix (`getPiece-500.wav` for `getPiece.wav`), which the original
/// strips when it loads them.
pub fn sound_bytes(data: &ns_formats::GameData, name: &str) -> Option<Vec<u8>> {
    if let Some(b) = data.vfs.read(&format!("sound/{name}")) {
        return Some(b);
    }
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".wav").unwrap_or(&lower);
    let prefix = format!("sound/{stem}-");
    let found = data.vfs.list().into_iter().find(|p| {
        p.strip_prefix(&prefix).and_then(|r| r.strip_suffix(".wav")).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
    })?;
    data.vfs.read(&found)
}

fn spawn_effect(commands: &mut Commands, sprites: &Sprites, type_name: &str, anchor: Vec2) {
    let Some(tf) = sprites.type_frames(type_name) else { return };
    let frames = tf.world.clone();
    if frames.is_empty() {
        return;
    }
    commands.spawn((
        Sprite::default(),
        Transform::from_xyz(anchor.x, -anchor.y, Z_AIR + 20.0),
        Visibility::Hidden,
        Effect { type_name: type_name.into(), frames, anchor, age: 0.0 },
    ));
}

pub fn animate_effects(
    mut commands: Commands,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time>,
    mut q: Query<(Entity, &mut Effect, &mut Sprite, &mut Transform, &mut Visibility)>,
) {
    for (ent, mut fx, mut s, mut t, mut vis) in &mut q {
        fx.age += time.delta_secs();
        let i = (fx.age * 15.0) as usize;
        if i >= fx.frames.len() {
            commands.entity(ent).despawn();
            continue;
        }
        let ty = fx.type_name.clone();
        if let Some(img) = sprites.get(&mut images, &ty, fx.frames[i], false) {
            let c = img.center(fx.anchor);
            s.image = img.handle;
            t.translation = Vec3::new(c.x, c.y, Z_AIR + 20.0);
            *vis = Visibility::Visible;
        }
    }
}


/// The listener's ear offsets (on the camera): a window's width apart, so
/// a sound at a screen edge is twice as loud in that side's speaker as in
/// the other. "Speaker Swap L/R" exchanges them.
pub fn ears(win_w: f32, swap: bool) -> (Vec3, Vec3) {
    let half = win_w / 2.0 * if swap { -1.0 } else { 1.0 };
    (Vec3::new(-half, 0.0, 0.0), Vec3::new(half, 0.0, 0.0))
}

/// The scale of board sounds: the visible width (window width times the
/// camera's zoom, which also scales the ears) becomes 2 units, so the ears
/// sit 1 unit from the screen centre, where the volume is still full.
pub fn sound_scale(win_w: f32, cam_scale: f32) -> bevy::audio::SpatialScale {
    bevy::audio::SpatialScale::new_2d(2.0 / (win_w * cam_scale).max(1.0))
}

/// The looping wind of the original ("Wind Noise" in the Options menu).
#[derive(Component)]
pub struct Ambience;

/// Keeps the wind loop playing at the effect volume (Options, "Sound
/// Effect Volume" 1-5) and sets the listener's ears for stereo sounds
/// ("Speaker Swap L/R" exchanges them).
#[allow(clippy::too_many_arguments)]
pub fn ambience(
    mut commands: Commands,
    settings: Res<crate::Settings>,
    sprites: Res<Sprites>,
    mut audio: ResMut<Assets<AudioSource>>,
    mut playing: Query<(Entity, Option<&mut AudioSink>), With<Ambience>>,
    mut wind: Local<Option<Option<Handle<AudioSource>>>>,
    window: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut listener: Query<&mut SpatialListener>,
) {
    if let (Ok(win), Ok(mut listener)) = (window.single(), listener.single_mut()) {
        let (l, r) = ears(win.width(), settings.prefs.swap);
        let ears = &mut *listener;
        if ears.left_ear_offset != l || ears.right_ear_offset != r {
            ears.left_ear_offset = l;
            ears.right_ear_offset = r;
        }
    }
    let volume = Volume::Linear(0.6 * settings.prefs.volume.clamp(1, 5) as f32 / 5.0);
    let want = settings.prefs.wind && !settings.mute;
    let on = !playing.is_empty();
    if want && !on {
        let handle = wind
            .get_or_insert_with(|| sound_bytes(&sprites.data, "distantWindQuiet.wav").map(|b| audio.add(AudioSource { bytes: b.into() })))
            .clone();
        if let Some(h) = handle {
            commands.spawn((AudioPlayer::new(h), PlaybackSettings::LOOP.with_volume(volume), Ambience));
        }
    } else if !want && on {
        for (e, _) in &playing {
            commands.entity(e).despawn();
        }
    } else {
        for mut sink in playing.iter_mut().filter_map(|(_, s)| s) {
            if sink.volume() != volume {
                sink.set_volume(volume);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::Source;

    /// Left and right output level of a board sound at `at` (board
    /// coordinates) with the camera at `cam`, run through rodio's
    /// `Spatial` source with the positions Bevy derives from our listener
    /// and scale (`bevy_audio` `EarPositions::get` and `play_queued_audio`).
    fn levels(at: Vec2, cam: Transform, win_w: f32, swap: bool) -> (f32, f32) {
        let (l, r) = ears(win_w, swap);
        let scale = sound_scale(win_w, cam.scale.x).0;
        let gt = GlobalTransform::from(cam);
        let left = (gt.transform_point(l) * scale).to_array();
        let right = (gt.transform_point(r) * scale).to_array();
        let emitter = (at.extend(0.0) * scale).to_array();
        let tone = rodio::source::SineWave::new(440.0).take_duration(std::time::Duration::from_millis(200));
        let out: Vec<f32> = rodio::source::Spatial::new(tone, emitter, left, right).collect();
        let peak = |ch: usize| out.iter().skip(ch).step_by(2).fold(0.0f32, |m, s| m.max(s.abs()));
        (peak(0), peak(1))
    }

    #[test]
    fn board_sounds_are_placed_in_stereo() {
        let w = 1280.0;
        let cam = Transform::from_xyz(2000.0, -1500.0, 0.0).with_scale(Vec3::splat(0.5));
        let half = w * 0.5 / 2.0;
        let centre = levels(Vec2::new(2000.0, -1500.0), cam, w, false);
        assert!((centre.0 - centre.1).abs() < 1e-3 && centre.0 > 0.7, "centre {centre:?}");
        let right = levels(Vec2::new(2000.0 + half, -1500.0), cam, w, false);
        assert!(right.1 > 1.5 * right.0, "a sound at the right edge is louder on the right: {right:?}");
        let left = levels(Vec2::new(2000.0 - half, -1500.0), cam, w, false);
        assert!(left.0 > 1.5 * left.1, "and at the left edge on the left: {left:?}");
        let swapped = levels(Vec2::new(2000.0 + half, -1500.0), cam, w, true);
        assert!((swapped.0 - right.1).abs() < 1e-3 && (swapped.1 - right.0).abs() < 1e-3, "Speaker Swap exchanges the channels: {swapped:?}");
        let far = levels(Vec2::new(2000.0 + 4.0 * half, -1500.0), cam, w, false);
        println!("levels (left, right): centre {centre:?}, right edge {right:?}, left edge {left:?}, swapped {swapped:?}, two screens right {far:?}");
        assert!(far.1 < 0.5 * right.1, "further away is quieter: {far:?}");
        // Zooming out keeps a screen-edge sound just as far to the side.
        let zoomed = Transform { scale: Vec3::splat(1.5), ..cam };
        let edge = levels(Vec2::new(2000.0 + w * 1.5 / 2.0, -1500.0), zoomed, w, false);
        assert!((edge.0 - right.0).abs() < 1e-3 && (edge.1 - right.1).abs() < 1e-3, "{edge:?} vs {right:?}");
    }
}

/// A `Manabolt` (`mana.gif`, 18 cells a second) on its way: Energy from a
/// Temple or Generator to what it helps build. Its route is the straight
/// line from source to target (built with no rise).
///
/// Or, with no `line`, the Storm Power Stream ("a Storm Power Stream
/// streaks from the Workshop to the build site", `help.english`): an
/// unseen `teleportEffect` that flies straight at its
/// `speed`, 12 cells a second, trailing a `Streak` (`FieryTail.cpp`; started by `TeleportEffectType::notifyPostPop`).
#[derive(Component)]
pub struct Bolt {
    from: Vec2,
    to: Vec2,
    line: Option<usize>,
    age: f32,
    /// Cells a second.
    speed: f32,
    delay: f32,
    /// Where the head is now, board pixels.
    head: Vec2,
    /// The stream's particles left so far, and the time to the next pair.
    launched: u32,
    emit: f32,
}

/// A particle of the Storm Power Stream's tail: a line from where it was
/// left to the stream's head, wherever that is now (`FieryTail::draw`: `drawLine` from the particle to the head's screen
/// point). It goes when its life runs out or with the head.
#[derive(Component)]
pub struct Spark {
    /// Board pixels, y down.
    at: Vec2,
    life: f32,
    head: Entity,
}

/// A tail particle's life, seconds (`Streak` sets 2, `FieryTail::launch`
/// gives it; `process` takes the frame's time off).
const SPARK_LIFE: f32 = 2.0;

/// The stream's particles: ten round the head as it starts, then two each
/// frame (`FieryTail::process`), the frame taken as the
/// simulation's twentieth of a second; each up to 3 pixels either way
/// from the head.
const SPARKS_FIRST: u32 = 10;
const SPARK_EVERY: f32 = 1.0 / 20.0;

/// A tail particle's colour by its life left (`ColorList::getAgedColor`: entry `life / 2 x 11`, rounded down) from the `Streak` list
/// ([`streak_colors`]). So a particle starts grey, whitens in its first
/// half second, then turns blue as it dies.
fn spark_color(list: &[Color], life: f32) -> Color {
    let i = ((life.clamp(0.0, SPARK_LIFE) / SPARK_LIFE * list.len() as f32) as usize).min(list.len().saturating_sub(1));
    list.get(i).copied().unwrap_or(Color::WHITE)
}

/// The `Streak` colour list (`getStreakColorList`): two
/// lines of palette entries (`ColorLine`), eight from blue to white, then
/// three from white to grey (128/255), each fitted with a spread of 2.4.
pub fn streak_colors(pal: &ns_formats::palette::Palette) -> Vec<Color> {
    let (blue, white, grey) = ([0.0, 0.0, 1.0], [1.0, 1.0, 1.0], [128.0 / 255.0; 3]);
    color_line(pal, blue, white, 8, 2.4).into_iter().chain(color_line(pal, white, grey, 3, 2.4)).map(|i| {
        let c = pal.0[i];
        Color::srgb_u8(c[0], c[1], c[2])
    }).collect()
}

/// The palette entries the original takes for `n` steps from colour `a`
/// to `b` (`ColorLine`; `go`; the release's
/// `NsNearestColor`): the entries nearest each end; every entry
/// placed along the line from the first (`fit`: how far along,
/// and its squared distance off the line); the `n x spread` entries
/// nearest the line, by how far along; for each of `n` points evenly
/// along it (and a quarter step past the end) the one of those nearest;
/// and the last of the picked made the end's own entry.
pub fn color_line(pal: &ns_formats::palette::Palette, a: [f64; 3], b: [f64; 3], n: usize, spread: f64) -> Vec<usize> {
    use std::cmp::Ordering;
    let v: Vec<[f64; 3]> = pal.0.iter().map(|c| [c[0] as f64 / 255.0, c[1] as f64 / 255.0, c[2] as f64 / 255.0]).collect();
    let d2 = |p: &[f64; 3], q: &[f64; 3]| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>();
    let nearest = |t: &[f64; 3]| (0..256).fold((f64::MAX, 0), |(bd, bi), i| if d2(&v[i], t) < bd { (d2(&v[i], t), i) } else { (bd, bi) }).1;
    let (first, last) = (nearest(&a), nearest(&b));
    let r: Vec<[f64; 3]> = v.iter().map(|p| [p[0] - v[first][0], p[1] - v[first][1], p[2] - v[first][2]]).collect();
    let q = r[last];
    let qq: f64 = q.iter().map(|x| x * x).sum();
    // (index, off the line, along it, picked)
    let mut e: Vec<(usize, f64, f64, bool)> = (0..256)
        .map(|i| {
            let t = (0..3).map(|k| r[i][k] * q[k]).sum::<f64>() / qq;
            let off = (0..3).map(|k| (r[i][k] - t * q[k]).powi(2)).sum::<f64>();
            (i, off, if t.is_finite() { t } else { 0.0 }, false)
        })
        .collect();
    let cmp = |x: f64, y: f64| x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    e.sort_by(|x, y| cmp(x.1, y.1));
    let at = (((n as f64 * spread) as f32 + 0.5) as usize).min(255);
    let thresh = if e[at].1 == 0.0 { 0.05 } else { e[at].1 };
    e.sort_by(|x, y| match (x.1 < thresh, y.1 < thresh) {
        (true, true) => cmp(x.2, y.2),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => Ordering::Equal,
    });
    let count = ((n as f64 * spread) as usize).clamp(1, 256);
    let step = 1.0 / (n.max(2) - 1) as f64;
    let limit = step * 0.25 + 1.0;
    let mut target = 0.0;
    while target <= limit {
        let pick = (0..count).fold((10_000.0, 0), |(bd, bi), i| if (target - e[i].2).abs() < bd { ((target - e[i].2).abs(), i) } else { (bd, bi) }).1;
        e[pick].3 = true;
        target += step;
    }
    e.sort_by(|x, y| match (x.3, y.3) {
        (true, true) => cmp(x.2, y.2),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => Ordering::Equal,
    });
    let picked = e.iter().filter(|x| x.3).count();
    if picked > 0 {
        e[picked - 1].0 = last;
    }
    e.iter().take(n).map(|x| x.0).collect()
}

/// Board pixels of a position in sim units (y down).
fn px(x: i64, y: i64) -> Vec2 {
    Vec2::new(x as f32 * CELL_W / UNIT as f32, y as f32 * CELL_H / UNIT as f32)
}

/// The manabolt's side for an Energy letter: A wind, B sun, C thunder,
/// D rain (`manabolt.type`: `mana.gif` #0, #3, #2, #1).
fn bolt_line(sprites: &Sprites, letter: char) -> Option<usize> {
    let tf = sprites.type_frames("Manabolt")?;
    let side = match letter {
        'w' => b'A',
        't' => b'C',
        'r' => b'D',
        _ => b'B',
    };
    tf.by_side.get(&side).and_then(|v| v.first().copied()).or(Some(tf.default))
}

fn spawn_bolt(commands: &mut Commands, line: Option<usize>, speed: f32, from: Vec2, to: Vec2) {
    commands.spawn((Sprite::default(), Transform::from_xyz(from.x, -from.y, Z_AIR + 25.0), Visibility::Hidden, Bolt { from, to, line, age: 0.0, speed, delay: 0.0, head: from, launched: 0, emit: 0.0 }));
}

/// When a unit is laid, each Energy source that feeds it sends it one
/// manabolt (unit placement: `mana_pick`, then a `manabolt`
/// per source flies its path to the new unit); a unit laid
/// waiting for Energy gets its bolts once the Energy is there. A unit
/// laid down from the Production Window also gets a stream from its
/// Workshop.
pub fn rays(mut commands: Commands, game: Res<Game>, sprites: Res<Sprites>, mut fed: Local<std::collections::BTreeSet<EntityId>>, mut seen: Local<u64>) {
    let w = &game.world;
    let feeds = w.energy_feeds();
    fed.retain(|id| feeds.contains_key(id));
    for (unit, sources) in &feeds {
        if !fed.insert(*unit) {
            continue;
        }
        let Some(u) = w.entities.get(unit) else { continue };
        let (ux, uy) = u.center();
        for s in sources {
            let Some(e) = w.entities.get(s) else { continue };
            let letter = w.rules.get(&e.type_name).and_then(|r| r.energy_letter()).unwrap_or('s');
            if let Some(line) = bolt_line(&sprites, letter) {
                let (sx, sy) = e.center();
                spawn_bolt(&mut commands, Some(line), 18.0, px(sx, sy), px(ux, uy));
            }
        }
    }
    // New units from the Production Window: the newest ids since last time.
    let newest = w.entities.keys().copied().max().unwrap_or(0) as u64;
    if newest <= *seen {
        return;
    }
    let from = *seen;
    *seen = newest;
    if from == 0 {
        return;
    }
    for u in w.entities.values().filter(|e| e.id as u64 > from && !e.complete()) {
        let Some(r) = w.rules.get(&u.type_name) else { continue };
        if r.priest_built() || !r.buildable() {
            continue;
        }
        let Some(owner) = u.owner else { continue };
        let shop = w.entities.values().find(|s| {
            s.owner == Some(owner) && (s.work.iter().any(|n| n.eq_ignore_ascii_case(&r.name)) || r.transport() && w.is_temple_of(owner, s))
        });
        let Some(shop) = shop else { continue };
        let ((sx, sy), (ux, uy)) = (shop.center(), u.center());
        let speed = w.rules.get("teleportEffect").map_or(12.0, |r| r.speed as f32 * ns_sim::TICK_HZ as f32 / ns_sim::UNIT as f32);
        spawn_bolt(&mut commands, None, if speed > 0.0 { speed } else { 12.0 }, px(sx, sy), px(ux, uy));
    }
}

pub fn animate_bolts(
    mut commands: Commands,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time>,
    mut q: Query<(Entity, &mut Bolt, &mut Sprite, &mut Transform, &mut Visibility)>,
    mut sparks: Query<(Entity, &mut Spark, &mut Sprite, &mut Transform), Without<Bolt>>,
    mut streak: Local<Vec<Color>>,
) {
    let dt = time.delta_secs();
    if streak.is_empty() {
        *streak = streak_colors(&sprites.palette);
    }
    for (ent, mut b, mut s, mut t, mut vis) in &mut q {
        if b.delay > 0.0 {
            b.delay -= dt;
            continue;
        }
        b.age += dt;
        let speed = b.speed * CELL_W;
        let len = b.from.distance(b.to).max(1.0);
        let f = b.age * speed / len;
        let Some(line) = b.line else {
            // The stream: the head flies on, leaving particles; it and
            // they are gone once it arrives.
            if f >= 1.0 {
                commands.entity(ent).despawn();
                continue;
            }
            b.head = b.from.lerp(b.to, f);
            let n = if b.launched == 0 {
                SPARKS_FIRST
            } else {
                b.emit += dt;
                let n = (b.emit / SPARK_EVERY) as u32 * 2;
                b.emit %= SPARK_EVERY;
                n
            };
            for _ in 0..n {
                // `fastRandomFloat(-3, 3)` each way, stood in for by a hash.
                let k = (ent.to_bits() as u32).wrapping_mul(2_654_435_761) ^ b.launched.wrapping_mul(40_503);
                let r = |salt: u32| ((k ^ salt).wrapping_mul(2_246_822_519) >> 8) as f32 / (1u32 << 24) as f32 * 6.0 - 3.0;
                // The first ten are left 8 pixels off the head's point
                // (only the later ones take the 8 back, `Streak` +0x60).
                let off = if b.launched < SPARKS_FIRST { 8.0 } else { 0.0 };
                let at = b.head + Vec2::new(r(0x9E37) + off, r(0x7F4A) + off);
                b.launched += 1;
                commands.spawn((Sprite { color: spark_color(&streak, SPARK_LIFE), custom_size: Some(Vec2::ZERO), ..default() }, Transform::from_xyz(at.x, -at.y, Z_AIR + 25.0), Spark { at, life: SPARK_LIFE, head: ent }));
            }
            continue;
        };
        if f >= 1.0 {
            commands.entity(ent).despawn();
            continue;
        }
        let p = b.from.lerp(b.to, f);
        if let Some(img) = sprites.get(&mut images, "Manabolt", line, false) {
            let c = img.center(p);
            s.image = img.handle;
            t.translation = Vec3::new(c.x, c.y, Z_AIR + 25.0);
            *vis = Visibility::Visible;
        }
    }
    // Each particle draws its line to the head, aging by the frame's time.
    for (ent, mut p, mut s, mut t) in &mut sparks {
        p.life -= dt;
        let head = q.get(p.head).ok().filter(|(_, b, ..)| b.age * b.speed * CELL_W < b.from.distance(b.to).max(1.0)).map(|(_, b, ..)| b.head);
        let Some(head) = head.filter(|_| p.life > 0.0) else {
            commands.entity(ent).despawn();
            continue;
        };
        let d = Vec2::new(head.x - p.at.x, p.at.y - head.y);
        let mid = Vec2::new(p.at.x, -p.at.y) + d / 2.0;
        s.color = spark_color(&streak, p.life);
        s.custom_size = Some(Vec2::new(d.length().max(1.0), 1.0));
        *t = Transform::from_xyz(mid.x, mid.y, Z_AIR + 25.0).with_rotation(Quat::from_rotation_z(d.y.atan2(d.x)));
    }
}

#[cfg(test)]
mod streak_tests {
    use super::*;

    /// White to mid-grey in three steps over a few greys: the white entry,
    /// the grey nearest halfway, and the mid-grey one; a reddish entry off
    /// the line is passed over.
    #[test]
    fn color_lines_fit_the_palette() {
        let mut pal = ns_formats::palette::Palette([[0, 0, 0]; 256]);
        for (i, g) in [(10, 255), (11, 192), (12, 128), (13, 224), (14, 160)] {
            pal.0[i] = [g; 3];
        }
        pal.0[15] = [200, 150, 150];
        assert_eq!(color_line(&pal, [1.0; 3], [128.0 / 255.0; 3], 3, 2.4), vec![10, 11, 12]);
        // On a dense ramp the picks bunch at the near end, and the last
        // picked becomes the far end's entry, as in the original.
        let grey = ns_formats::palette::Palette::grayscale();
        assert_eq!(color_line(&grey, [1.0; 3], [128.0 / 255.0; 3], 3, 2.4)[..2], [255, 128]);
        assert_eq!(streak_colors(&pal).len(), 11);
    }
}

/// A Nimbian on the board (`dude.type`: eight walk frames a side, `A`
/// north and on clockwise).
#[derive(Component)]
pub struct DudeSprite;

/// A spark of a burning Nimbian's fire (`Burning`):
/// left where it rose, drifting up two pixels a second until its life
/// runs out (`processParticles`), drawn as five pixels
/// (`draw`) in the colour of its age; it goes with its Nimbian.
#[derive(Component)]
pub struct Ember {
    /// Board pixels, y down.
    at: Vec2,
    life: f32,
    dude: u32,
}

/// The fire's colours (`Burning::colorList`, set up in the constructor):
/// eight palette entries from orange (255, 115, 7) to yellow (255, 245,
/// 117), fitted with a spread of 2.4; a spark is picked by its life out of
/// nine (`getAgedColor`), so it starts yellow and dies orange.
pub fn fire_colors(pal: &ns_formats::palette::Palette) -> Vec<Color> {
    let (orange, yellow) = ([1.0, 115.0 / 255.0, 7.0 / 255.0], [1.0, 245.0 / 255.0, 117.0 / 255.0]);
    color_line(pal, orange, yellow, 8, 2.4)
        .into_iter()
        .map(|i| {
            let c = pal.0[i];
            Color::srgb_u8(c[0], c[1], c[2])
        })
        .collect()
}
const EMBER_MAX_LIFE: f32 = 9.0;
/// A fire point lets a spark go when a draw up to 1.4 falls under the
/// frame's time (`processParticles`).
const EMBER_CHANCE: f32 = 1.4;

/// The points a Nimbian's fire burns from (`adjustTotalFires`, which gives a `guy` one fire): a pixel of the frame it was
/// set alight in, picked at random below its top two rows and left of its
/// last few columns, and six to ten points climbing up and to the right
/// from it, two to a pixel, each on the figure. Offsets from its anchor,
/// board pixels.
fn fire_points(f: &ns_formats::shapes::Frame, rng: &mut u64) -> Vec<Vec2> {
    let mut draw = |lo: i64, hi: i64| -> i64 {
        *rng ^= *rng << 13;
        *rng ^= *rng >> 7;
        *rng ^= *rng << 17;
        if hi <= lo {
            lo
        } else {
            lo + (*rng % (hi - lo) as u64) as i64
        }
    };
    let (w, h) = (f.width as i64, f.height as i64);
    let opaque = |x: i64, y: i64| x >= 0 && y >= 0 && x < w && y < h && f.mask[(y * w + x) as usize];
    if h < 3 {
        return Vec::new();
    }
    let span = (w - 7).max(8).min(w - 1);
    for _ in 0..300 {
        let x = draw(0, span);
        let y = draw(2, h - 1);
        if !opaque(x, y + 1) {
            continue;
        }
        let n = draw(6, 11);
        let mut points = Vec::new();
        for i in 0..n {
            let (px, py) = (x + i / 2, y - i / 2);
            if w - 1 > px && py >= 0 && opaque(px, py) {
                points.push(Vec2::new((f.x0 as i64 + px) as f32, (f.y0 as i64 + py) as f32));
            }
        }
        return points;
    }
    Vec::new()
}

/// The fires burning, by Nimbian, and the spark image.
#[derive(Default)]
pub struct Fires {
    points: HashMap<u32, Vec<Vec2>>,
    colors: Vec<Color>,
    spark: Option<Handle<Image>>,
    rng: u64,
}

/// Nimbians, and the fires of those alight.
#[allow(clippy::too_many_arguments)]
pub fn sync_dudes(
    mut commands: Commands,
    game: Res<Game>,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time>,
    old: Query<Entity, With<DudeSprite>>,
    mut embers: Query<(Entity, &mut Ember, &mut Transform, &mut Sprite), Without<DudeSprite>>,
    mut fires: Local<Fires>,
) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let dt = time.delta_secs();
    let w = &game.world;
    if fires.colors.is_empty() {
        fires.colors = fire_colors(&sprites.palette);
        fires.rng = 0x9E37_79B9_7F4A_7C15;
    }
    let spark = fires
        .spark
        .get_or_insert_with(|| {
            // The five pixels: two on its row, two on the row above, one
            // above those, at the left.
            let mut rgba = vec![0u8; 2 * 3 * 4];
            for (x, y) in [(0, 2), (1, 2), (0, 1), (1, 1), (0, 0)] {
                rgba[(y * 2 + x) * 4..][..4].copy_from_slice(&[255; 4]);
            }
            images.add(crate::sprites::make_image(2, 3, rgba))
        })
        .clone();
    let anchor = |d: &ns_sim::dudes::Dude| Vec2::new(d.x as f32 * CELL_W / UNIT as f32, d.y as f32 * CELL_H / UNIT as f32);
    for d in &w.dudes {
        let Some(tf) = sprites.type_frames("dude") else { break };
        let Some(v) = tf.by_side.get(&(b'A' + d.facing % 8)) else { continue };
        let line = if d.moving() { v[(d.walked / 3) as usize % v.len()] } else { v[0] };
        let colour = d.owner.and_then(|o| w.player(o)).map_or(0, |p| ns_sim::mapgen::color_index(&p.color));
        let at = anchor(d);
        if let Some(img) = sprites.get_colored(&mut images, "dude", line, colour) {
            let c = img.center(at);
            commands.spawn((Sprite::from_image(img.handle.clone()), Transform::from_xyz(c.x, c.y, depth(Z_UNITS, at.y)), DudeSprite));
        }
        if let Some(sh) = sprites.get(&mut images, "dude", line, true) {
            let c = sh.center(at);
            commands.spawn((
                Sprite { image: sh.handle.clone(), color: Color::srgba(0.0, 0.0, 0.0, 0.35), ..default() },
                Transform::from_xyz(c.x, c.y, depth(Z_SHADOW, at.y)),
                DudeSprite,
            ));
        }
        if !d.burning() {
            continue;
        }
        // Set alight: its fire's points, from the frame it burns in.
        if !fires.points.contains_key(&d.id) {
            let frame = sprites.data.unit("dude").and_then(|u| u.bank).and_then(|b| sprites.data.shapes.banks[b].frames.get(line)).cloned();
            let mut rng = fires.rng;
            let points = frame.map(|f| fire_points(&f, &mut rng)).unwrap_or_default();
            fires.rng = rng;
            fires.points.insert(d.id, points);
        }
        let points = fires.points[&d.id].clone();
        for p in points {
            fires.rng ^= fires.rng << 13;
            fires.rng ^= fires.rng >> 7;
            fires.rng ^= fires.rng << 17;
            let roll = (fires.rng >> 40) as f32 / (1u64 << 24) as f32;
            if roll * EMBER_CHANCE >= dt {
                continue;
            }
            let life = 4.0 + 5.0 * ((fires.rng & 0xFFFF) as f32 / 65535.0);
            let at = at + p;
            commands.spawn((
                Sprite { image: spark.clone(), color: fires.colors.last().copied().unwrap_or(Color::WHITE), ..default() },
                Transform::from_xyz(at.x + 1.0, -(at.y - 0.5), Z_AIR - 1.0),
                Ember { at, life, dude: d.id },
            ));
        }
    }
    let burning: std::collections::HashSet<u32> = w.dudes.iter().filter(|d| d.burning()).map(|d| d.id).collect();
    let alive: std::collections::HashSet<u32> = w.dudes.iter().map(|d| d.id).collect();
    fires.points.retain(|id, _| burning.contains(id));
    let list = fires.colors.clone();
    for (ent, mut e, mut t, mut s) in &mut embers {
        e.life -= dt;
        e.at.y -= 2.0 * dt;
        if e.life <= 0.0 || !alive.contains(&e.dude) {
            commands.entity(ent).despawn();
            continue;
        }
        let i = ((e.life / EMBER_MAX_LIFE * list.len() as f32) as usize).min(list.len().saturating_sub(1));
        s.color = list.get(i).copied().unwrap_or(Color::WHITE);
        t.translation = Vec3::new(e.at.x + 1.0, -(e.at.y - 0.5), Z_AIR - 1.0);
    }
}
