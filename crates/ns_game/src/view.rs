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
/// `zoBRIDGE_CONNECTOR`, just above `zoBRIDGE`.
const Z_CONNECTOR: f32 = -35.0;
const Z_SHADOW: f32 = -30.0;
const Z_UNITS: f32 = 0.0;
const Z_AIR: f32 = 50.0;

/// The band a unit is drawn in: over everything on the ground while it
/// flies, or rides on something that does (a Priest carried off);
/// otherwise among the buildings, by its row, so that a walker goes
/// behind a Temple it walks up to.
fn band_of(w: &ns_sim::World, e: &SimEntity) -> f32 {
    let flies = |e: &SimEntity| w.rules.get(&e.type_name).is_some_and(|r| r.flies);
    if flies(e) || e.held_by.and_then(|c| w.entities.get(&c)).is_some_and(flies) {
        Z_AIR
    } else {
        Z_UNITS
    }
}

/// When the Priest cannot reach his place at an Altar: a map of the
/// cells round `me`'s Altars to `altar-debug.txt` (in the working
/// folder), to see what is in his way. `A` Altar cell he may cross, `X`
/// Altar cell he may not, `f` edge farm, `#` other building, `w` a
/// walker, `.` ground, `=` bridge, space sky; `P` the Priest, `c` his
/// chant place; capitals for cells he may stand on, `!` after a cell he
/// may not.
fn write_altar_debug(w: &ns_sim::World, me: ns_sim::PlayerId) {
    use std::fmt::Write as _;
    let priest = w.entities.values().find(|e| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Priest));
    let mut out = String::new();
    let _ = writeln!(out, "tick {} mission-independent dump", w.tick);
    if let Some(p) = priest {
        let _ = writeln!(out, "priest {} at ({}, {}) job {:?} moving {} stunned {} path {:?}", p.id, p.x, p.y, p.job, p.moving(), p.stunned, p.path);
    }
    for a in w.entities.values().filter(|a| a.owner == Some(me) && w.rules.get(&a.type_name).is_some_and(|r| r.kind == Kind::Altar)) {
        let chant = w.chant_cell(a.id);
        let _ = writeln!(out, "altar {} {} at ({}, {}) foot {}x{} runes {} stage {} chant {:?} platform {:?}", a.id, a.type_name, a.x, a.y, a.foot_x, a.foot_y, a.runes, a.stage, chant, w.platform(a.id));
        for y in a.y - 4..a.y + a.foot_y + 4 {
            let mut row = format!("{y:4} ");
            for x in a.x - 4..a.x + a.foot_x + 4 {
                let Some(c) = w.cell(x, y) else {
                    row.push_str("  ");
                    continue;
                };
                let ch = if priest.is_some_and(|p| (p.x, p.y) == (x, y)) {
                    'P'
                } else if chant == Some((x, y)) {
                    'c'
                } else if c.farm {
                    'f'
                } else if c.occupant == Some(a.id) {
                    if priest.is_some_and(|p| w.walkable(x, y, p.id)) { 'A' } else { 'X' }
                } else if c.walker.is_some() || c.occupant.is_some_and(|o| w.entities.get(&o).is_some_and(|e| w.rules.get(&e.type_name).is_some_and(|r| r.walker))) {
                    'w'
                } else if c.occupant.is_some() {
                    '#'
                } else {
                    match c.ground {
                        Ground::Sky => ' ',
                        Ground::Bridge(_) => '=',
                        _ => '.',
                    }
                };
                row.push(ch);
                row.push(if priest.is_some_and(|p| !w.walkable(x, y, p.id)) && ch != ' ' { '!' } else { ' ' });
            }
            let _ = writeln!(out, "{row}");
        }
    }
    let _ = std::fs::write("altar-debug.txt", out);
}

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

/// The `fringe.type` cliff hung under an island tile with the `fringe`
/// flag. Its frames are keyed like the tile above them: `AB` and `AE`
/// under the inner corners, otherwise the side letter with `A` (`EA` under
/// a bottom edge, `HA` and `IA` under the outer corners). The `lit` and
/// `unlit` frames are not part of the plain set.
fn fringe_line(sprites: &Sprites, side: u8, orient: u8, x: i32, y: i32) -> Option<usize> {
    let tf = sprites.type_frames("fringe")?;
    let frames = &sprites.data.unit("fringe")?.def.frames;
    let plain = |v: &Vec<usize>| -> Vec<usize> { v.iter().copied().filter(|&l| !frames[l].has_flag("lit") && !frames[l].has_flag("unlit")).collect() };
    let v = tf.by_key.get(&(side, orient)).or_else(|| tf.by_key.get(&(side, b'A'))).map(plain).filter(|v| !v.is_empty())?;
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
    // The bridge's hot foot (`hotfootRatioY = 0.27`): 2 pixels up. It puts
    // the top of the bridge's deck on the top of its cell, where the
    // 14-row `bridgeConnector` ramps expect it.
    let bridge_foot = hot_foot(&sprites, "bridge");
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
                    // Inner corners hang theirs too, though ground lies
                    // below them: it fills the step where the edge turns.
                    if fringe {
                        if let Some(img) = fringe_line(&sprites, side, orient, x, y).and_then(|l| sprites.get(&mut images, "fringe", l, false)) {
                            let a = Vec2::new(anchor.x, anchor.y + 43.0);
                            spawn_at(&mut commands, &img, a, depth(Z_FRINGE, a.y), TerrainSprite);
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
                        spawn_at(&mut commands, &img, anchor - bridge_foot, depth(Z_BRIDGE, anchor.y), TerrainSprite);
                    }
                    // Where the tile opens onto island ground, a
                    // `bridgeConnector` ramp on that island cell joins
                    // them over its rim: frames `A00`-`A03` for the island
                    // north, east, south and west of the bridge.
                    let open = ns_sim::bridge::letter_mask(side);
                    for (i, (dx, dy)) in [(0, -1), (1, 0), (0, 1), (-1, 0)].into_iter().enumerate() {
                        if open & (1 << i) == 0 || !land(x + dx, y + dy) {
                            continue;
                        }
                        if let Some(img) = sprites.get_colored(&mut images, "bridgeConnector", i, owner) {
                            let a = Vec2::new((x + dx) as f32 * CELL_W + 15.0, (y + dy) as f32 * CELL_H + 10.0);
                            spawn_at(&mut commands, &img, a, depth(Z_CONNECTOR, a.y), TerrainSprite);
                        }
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

/// A type's hot foot in pixels: `RiftType` scales `hotFootRatioX`/`Y` by
/// 16 and 11 and truncates (`int(ratio * scale)`, kept at type +0x1bc and
/// +0x1c0); absent, it is 0.
pub fn hot_foot(sprites: &Sprites, type_name: &str) -> Vec2 {
    let def = sprites.data.unit(type_name).map(|u| &u.def);
    let ratio = |k: &str| def.and_then(|d| d.float(k)).unwrap_or(0.0) as f32;
    Vec2::new((ratio("hotFootRatioX") * CELL_W).trunc(), (ratio("hotFootRatioY") * CELL_H).trunc())
}

/// Anchor (hotspot) of a unit in board pixels.
pub fn unit_anchor(sprites: &Sprites, e: &SimEntity) -> Vec2 {
    // An object stands on the far corner (bottom-right pixel) of the
    // bottom-right cell of its footprint, and its frame's hotspot is drawn
    // the hot foot up and left of that: the original subtracts the hot foot
    // from the object's place (`GunProcess` firing point: place + frame
    // point - hot foot). So a 3x3 Geyser's 40-wide spire (hotspot at its
    // bottom-right, hot foot 0.22 = 3,2 px) stands centred on its islet, a
    // Priest's feet (0.5, 0.2) on the bottom of his cell.
    let (cx, cy) = ((e.x + e.foot_x - 1) as f32, (e.y + e.foot_y - 1) as f32);
    let corner = Vec2::new(cx * CELL_W + CELL_W - 1.0, cy * CELL_H + CELL_H - 1.0);
    // A walker between two cells.
    let (ox, oy) = e.offset();
    let off = Vec2::new(ox as f32 * CELL_W / UNIT as f32, oy as f32 * CELL_H / UNIT as f32);
    corner - hot_foot(sprites, &e.type_name) + off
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

/// The frame line labelled `label` of a type.
fn label_line(sprites: &Sprites, type_name: &str, label: &str) -> Option<usize> {
    sprites.data.unit(type_name)?.def.frames.iter().position(|f| f.label.eq_ignore_ascii_case(label))
}

/// Ticks to milliseconds.
fn ms(ticks: i64) -> i64 {
    ticks * 1000 / ns_sim::TICK_HZ
}

/// The four lanes' letters (cannon convention: `L` north, `M` east, `N`
/// south, `O` west) and a facing's lane.
const LANES: [u8; 4] = [b'L', b'M', b'N', b'O'];
fn lane(facing: u8) -> usize {
    (facing / 2 % 4) as usize
}

/// A walker's facing (0 north, clockwise, eighths) as one of four ways:
/// 0 north, 1 east, 2 south, 3 west.
fn quarter(facing: u8) -> usize {
    (((facing % 8 + 1) % 8) / 2) as usize
}

/// The Sun Cannon's frames (`suncannon.type`): at rest down each lane, its
/// shot down each, and the barrel raised on the way between lanes: up
/// from the lane (`N2`.. `N4`, `E2`..`E4`, `S1`..`S4`, `W1`..`W4`), upright
/// across north-south (`NS`) or east-west (`WE`), and two diagonals
/// turning from one upright to the other.
const SC_REST: [&str; 4] = ["L01", "M03", "N00", "O02"];
const SC_FIRE: [&str; 4] = ["L25", "M27", "N24", "O26"];
const SC_RAISE: [&[&str]; 4] = [&["L11", "L10", "L09"], &["M19", "M18", "M17"], &["N04", "N05", "N06", "N07"], &["O12", "O13", "O14", "O15"]];
const SC_UPRIGHT: [&str; 4] = ["P08", "P16", "P08", "P16"];

/// The frames a Sun Cannon steps through turning from lane `a` to lane
/// `b` (0 north, clockwise), ending at rest down `b`: one each 0.2 s,
/// as many as [`ns_sim::world::SUN_CANNON_TURN`] counts
/// (`sunCannonNextFrameTable`).
pub fn sun_cannon_path(a: usize, b: usize) -> Vec<&'static str> {
    if a == b {
        return vec![SC_REST[b]];
    }
    let mut p: Vec<&str> = SC_RAISE[a].to_vec();
    p.push(SC_UPRIGHT[a]);
    if a % 2 != b % 2 {
        // NNE/SSW, ENE/WSW, WNW/ESE, NNW/SSE.
        let (nne, ene, wnw, nnw) = ("P22", "P23", "P20", "P21");
        let diag: [&str; 2] = match (a, b) {
            (0, 1) | (2, 3) => [nne, ene],
            (1, 0) | (3, 2) => [ene, nne],
            (0, 3) | (2, 1) => [nnw, wnw],
            _ => [wnw, nnw],
        };
        p.extend(diag);
        p.push(SC_UPRIGHT[b]);
    }
    p.extend(SC_RAISE[b].iter().rev());
    p.push(SC_REST[b]);
    p
}

/// A gun's frame: at rest down its lane (or orientation), or stepping
/// its fire animation from where [`ns_sim::world::FireAnim`] began, at
/// the paces the sim keeps ([`ns_sim::world::fire_animation`]).
fn gun_frame(sprites: &Sprites, tf: &crate::sprites::TypeFrames, e: &SimEntity, tick: u64) -> Option<usize> {
    let t = e.type_name.as_str();
    let since = e.fire_anim.map(|a| (a, tick.saturating_sub(a.start) as i64));
    let lane_v = tf.by_side.get(&LANES[lane(e.facing)]);
    let pick = |v: &Vec<usize>, k: usize| v.get(k.min(v.len() - 1)).copied();
    if t.eq_ignore_ascii_case("rainCannon") {
        // Three frames, 0.08 s each, a shot on the last.
        let k = since.filter(|&(_, s)| ms(s) < 240).map_or(0, |(_, s)| (ms(s) / 80) as usize);
        return lane_v.and_then(|v| pick(v, k));
    }
    if t.eq_ignore_ascii_case("thunderCannon") {
        // At rest while it charges (its "suck" frames drawn over it, see
        // [`overlay_line`]), then its last two, the shot on the last.
        let k = thunder_cannon_step(e, tick);
        return lane_v.and_then(|v| pick(v, if k >= 7 { k } else { 0 }));
    }
    if t.eq_ignore_ascii_case("thunderArcher") {
        // Lit as it strikes.
        let v = tf.by_side.get(&b'A')?;
        return pick(v, since.is_some_and(|(_, s)| ms(s) < 250) as usize);
    }
    if t.eq_ignore_ascii_case("sunCannon") {
        let to = lane(e.facing);
        let label = match since {
            Some((a, s)) if s < a.turn => {
                let path = sun_cannon_path(a.from.rem_euclid(4) as usize, to);
                path[((s / (ns_sim::TICK_HZ / 5)) as usize).min(path.len() - 1)]
            }
            // The shot: 0.07 s.
            Some((a, s)) if s - a.turn < 2 => SC_FIRE[to],
            _ => SC_REST[to],
        };
        return label_line(sprites, t, label);
    }
    if t.eq_ignore_ascii_case("windArcher") {
        // Twenty orientations, five a lane (`L00`..`O04`); after each
        // lane's five, four frames each winding back (`P05`..).
        let built = ns_sim::world::crossbow_orientation(lane(e.facing) as i64 * 90_000);
        let cur = if e.spin > 0 { e.spin - 1 } else { built };
        let rest = |o: i64| format!("{}{:02}", LANES[(o / 5) as usize] as char, o % 5);
        let label = match since {
            Some((a, s)) if s < a.turn => {
                let fwd = (cur - a.from).rem_euclid(20);
                let dir = if fwd <= 10 { 1 } else { -1 };
                rest((a.from + dir * (s / ns_sim::world::CROSSBOW_TURN)).rem_euclid(20))
            }
            Some((a, s)) if ms(s - a.turn) < 800 => format!("P{:02}", (cur / 5) * 25 + 5 + (cur % 5) * 4 + ms(s - a.turn) / 200),
            _ => rest(cur),
        };
        return label_line(sprites, t, &label);
    }
    lane_v.map(|v| v[0]).or(Some(tf.default))
}

/// Where the Thunder Cannon is in its nine-frame cluster: 0 at rest, then
/// one a frame each 0.5 s from 1, letting go on the last (8), 3.5 s in.
/// Frames 1 to 6 (`suck`) are the charge, drawn over the rest frame.
fn thunder_cannon_step(e: &SimEntity, tick: u64) -> usize {
    e.fire_anim.map(|a| tick.saturating_sub(a.start) as i64).filter(|&s| ms(s) < 3625).map_or(0, |s| 1 + (ms(s) / 500) as usize).min(8)
}

/// An Aerial Attack Base's frame: it runs its launch as the sim counts
/// down to the next attacker (one frame each 0.2 s), and stands empty
/// while its attacker is out.
fn aviary_frame(tf: &crate::sprites::TypeFrames, e: &SimEntity, w: &ns_sim::World) -> Option<usize> {
    use ns_sim::world::RAIN_LAUNCH;
    let v = tf.by_side.get(&b'P')?;
    let pick = |k: i64| v.get((k.max(0) as usize).min(v.len() - 1)).copied();
    let out = w.entities.values().any(|f| f.base == Some(e.id));
    let (cd, step) = (e.cooldown, ns_sim::TICK_HZ / 5);
    let age = i64::from(e.age);
    match e.type_name.to_ascii_lowercase().as_str() {
        "sunaviary" => pick(sun_aviary(e, w).0 as i64),
        // The Man o' War rises out of its base: frames 0 to 12.
        "rainaviary" if out || cd > RAIN_LAUNCH => pick(0),
        "rainaviary" => pick((12 - cd / step).clamp(0, 12)),
        // The Devil Maker spins while it makes its devil.
        "windaviary" if out && cd <= 0 => pick(0),
        "windaviary" => pick(age / 2 % v.len() as i64),
        _ => pick(0),
    }
}

/// The Whirligig's base: its frame, and what is drawn over it. It sways
/// closed (`P27`..`P30` and back) until the launch, the last
/// [`SUN_RELAUNCH`](ns_sim::world::SUN_RELAUNCH) ticks before the
/// Whirligig is made: then its dome opens (`P00`..`P10`, the first 22
/// ticks) and the Whirligig rises out of it (`P11`..`P26`, small pictures
/// with no base of their own, drawn over the open dome `P10`). While its
/// Whirligig is out, it stands closed (`P00`).
fn sun_aviary(e: &SimEntity, w: &ns_sim::World) -> (usize, Option<usize>) {
    use ns_sim::world::SUN_RELAUNCH;
    const OPEN: i64 = 22;
    if w.entities.values().any(|f| f.base == Some(e.id)) {
        return (0, None);
    }
    let cd = e.cooldown;
    if cd > SUN_RELAUNCH {
        let step = (ns_sim::TICK_HZ / 5) as u32;
        return ([27, 28, 29, 30, 29, 28][(e.age / step % 6) as usize], None);
    }
    let t = SUN_RELAUNCH - cd.max(0);
    if t < OPEN {
        return ((t / 2).min(10) as usize, None);
    }
    let k = 11 + (t - OPEN) * 16 / (SUN_RELAUNCH - OPEN).max(1);
    (10, Some(k.min(26) as usize))
}

/// Frame line to show for a unit right now.
pub fn unit_frame(sprites: &Sprites, kind: Option<Kind>, e: &SimEntity, w: &ns_sim::World) -> Option<usize> {
    let tf = sprites.type_frames(&e.type_name)?;
    let anim = |v: &Vec<usize>, rate: u32| v[(e.age / rate) as usize % v.len()];
    let name = e.type_name.to_ascii_lowercase();
    // A Growing Ice Tower steps through its frames, one each 40/14 s.
    if e.type_name.eq_ignore_ascii_case(ns_sim::world::GROWING_ICE_TOWER) {
        let v = tf.by_side.get(&b'P')?;
        let k = (e.age as usize * v.len() / (40 * ns_sim::TICK_HZ as usize)).min(v.len() - 1);
        return Some(v[k]);
    }
    // Trees and Residences (`randframe`) each show one of their frames.
    if sprites.data.unit(&e.type_name).is_some_and(|u| u.def.flags.iter().any(|f| f.eq_ignore_ascii_case("randframe"))) {
        let h = (e.id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
        return tf.world.get(h as usize % tf.world.len().max(1)).copied();
    }
    match kind {
        Some(Kind::Shooter) => gun_frame(sprites, tf, e, w.tick),
        Some(Kind::Aviary) if e.complete() => aviary_frame(tf, e, w),
        Some(Kind::Blocker) => tf.by_side.get(&LANES[lane(e.facing)]).map(|v| v[0]).or(Some(tf.default)),
        // A Workshop shows its Upgrades (`A`, `B`, `C`); its pieces at work
        // are drawn over it (`overlay_line`).
        Some(Kind::Factory) => {
            let v = tf.by_side.get(&[b'A', b'B', b'C'][(e.upgrades as usize).min(2)]).or_else(|| tf.by_side.get(&b'A'));
            v.map(|v| v[0]).or(Some(tf.default))
        }
        // The fence posts shimmer.
        Some(Kind::Fence) => tf.by_side.get(if name == "thunderfence" { &b'P' } else { &b'A' }).map(|v| anim(v, 2)).or(Some(tf.default)),
        Some(Kind::Priest) | Some(Kind::Mobile) => {
            if let Some(l) = chant_frame(tf, e, w) {
                return Some(l);
            }
            let walk = |v: &Vec<usize>| if e.moving() { anim(v, 3) } else { v[0] };
            let q = quarter(e.facing);
            match name.as_str() {
                // Four ways, eight steps each (`A` north, `B` east, `C`
                // south, `D` west).
                "bulf" => return tf.by_side.get(&(b'A' + q as u8)).map(walk).or(Some(tf.default)),
                // The crab walks sideways (`A`) east and west, `B` north
                // and south.
                "rainwalker" => {
                    let side = if e.facing % 8 == 0 || e.facing % 8 == 4 { b'B' } else { b'A' };
                    return tf.by_side.get(&side).map(walk).or(Some(tf.default));
                }
                // Four lines each going north, west, south, east (then
                // its turns), all labelled `A01`.
                "windwalker" => {
                    let group = [0, 3, 2, 1][q];
                    let v: Vec<usize> = tf.world.iter().copied().skip(group * 4).take(4).collect();
                    return (!v.is_empty()).then(|| walk(&v)).or(Some(tf.default));
                }
                // A Dust Devil grows out of the air (`B`), then whirls (`A`).
                "windflyer" => {
                    if let Some(b) = tf.by_side.get(&b'B').filter(|b| (e.age as usize) < b.len() * 2) {
                        return Some(b[e.age as usize / 2]);
                    }
                    return tf.by_side.get(&b'A').map(|v| anim(v, 2)).or(Some(tf.default));
                }
                _ => {}
            }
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
            tf.by_side.get(&side).map(walk).or(Some(tf.default))
        }
        Some(Kind::Geyser) => tf.by_side.get(&b'A').map(|v| anim(v, 3)).or(Some(tf.default)),
        _ if name == "thundervortex" => tf.by_side.get(&b'B').map(|v| anim(v, 2)).or(Some(tf.default)),
        _ => Some(tf.default),
    }
}

/// A Priest at his rune's place by his own Altar, in a Sacrifice, chants
/// (`priest.type`'s `K` to `O`, "CHANT - n bridges gone", for the runes
/// lit so far): once through, its 18 frames spread over his settling time
/// there (`chantTimes`, [`ns_sim::world::chant_ticks`]), then again and
/// again while the rune is raised.
fn chant_frame(tf: &crate::sprites::TypeFrames, e: &SimEntity, w: &ns_sim::World) -> Option<usize> {
    if e.moving() || e.stunned || e.held_by.is_some() {
        return None;
    }
    let a = w.entities.values().find(|a| {
        a.owner.is_some()
            && a.owner == e.owner
            && w.rules.get(&a.type_name).is_some_and(|r| r.kind == Kind::Altar)
            && w.chant_cell(a.id) == Some((e.x, e.y))
    })?;
    let v = tf.by_side.get(&(b'K' + a.runes.clamp(0, 4) as u8))?;
    let settle = ns_sim::world::chant_ticks(a.runes).max(1);
    let t = if a.stage < settle { a.stage } else { (a.stage - settle) % settle };
    v.get((t * v.len() as i64 / settle) as usize).copied()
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
            None => match unit_frame(&sprites, kind, e, w) {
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
        // The Altar's ring lies at bridge level (`dais.type`: `zorder =
        // "zoBRIDGE"`), under whoever walks round it, as the Priest does
        // at the Sacrifice; a captive on it (`altar.type`) stands among
        // the units.
        let band = if art_type == "dais" {
            Z_CONNECTOR
        } else {
            band_of(w, e)
        };
        let z = depth(band, anchor.y) + if chained.is_some() { 0.001 } else { 0.0 };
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

/// What is drawn over a unit's base frame (`baseframe`): the Sun Disc
/// Thrower's arm, a Temple's whirl, the Thunder Cannon's charge.
#[derive(Component)]
pub struct ArmSprite;

/// The Sun Disc Thrower's arm: sixteen ways curled (`P00`..`P15`) and
/// sixteen flung out (`P16`..`P31`). `GunAnim`'s turn step picks the
/// frame from the disc's angle (counterclockwise from east),
/// `round((360 - a) * 16 / 360)`, two steps on into the second set while
/// the arm is flung out.
pub fn disc_arm_line(e: &SimEntity, tick: u64) -> usize {
    let (angle, flung) = match e.fire_anim {
        Some(a) => ns_sim::world::disc_pose(a.dx, a.dy, a.from, tick.saturating_sub(a.start) as i64),
        None => (if e.spin > 0 { e.spin - 1 } else { ns_sim::world::DISC_REST }, false),
    };
    let step = (((360_000 - angle) * 16 + 180_000) / 360_000).rem_euclid(16) as usize;
    if flung { 16 + (step + 2) % 16 } else { step }
}

/// The line drawn over a unit's base, if any: the Disc Thrower's arm, the
/// Thunder Cannon's charge, the Rain Temple's whirl (`B`) and the Wind
/// Temple's (`A`).
fn overlay_line(sprites: &Sprites, e: &SimEntity, w: &ns_sim::World) -> Option<usize> {
    let tick = w.tick;
    let t = e.type_name.to_ascii_lowercase();
    let side = match t.as_str() {
        "sunaviary" => {
            let k = sun_aviary(e, w).1?;
            return sprites.type_frames(&t)?.by_side.get(&b'P')?.get(k).copied();
        }
        "sunarcher" => return Some(disc_arm_line(e, tick)),
        "thundercannon" => {
            let k = thunder_cannon_step(e, tick);
            let v = sprites.type_frames(&t)?.by_side.get(&LANES[lane(e.facing)])?;
            return (1..=6).contains(&k).then(|| v.get(k).copied()).flatten();
        }
        "rainvortex" => b'B',
        "windvortex" => b'A',
        // A Workshop at work: its line's first frame is the building
        // (`baseframe`), the rest small pieces drawn over it in turn
        // (`sunFactory` A02..A04, `rainFactory` A02..A03).
        _ if t.ends_with("factory") => {
            if e.work.is_empty() {
                return None;
            }
            let tf = sprites.type_frames(&t)?;
            let v = tf.by_side.get(&[b'A', b'B', b'C'][(e.upgrades as usize).min(2)]).or_else(|| tf.by_side.get(&b'A'))?;
            return (v.len() > 1).then(|| v[1 + (e.age / 4) as usize % (v.len() - 1)]);
        }
        _ => return None,
    };
    let v = sprites.type_frames(&t)?.by_side.get(&side)?;
    Some(v[(e.age / 2) as usize % v.len()])
}

pub fn sync_arms(
    mut commands: Commands,
    game: Res<Game>,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    state: Res<ViewState>,
    bases: Query<&Sprite, Without<ArmSprite>>,
    old: Query<Entity, With<ArmSprite>>,
) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let w = &game.world;
    for e in w.entities.values().filter(|e| e.complete()) {
        let Some(line) = overlay_line(&sprites, e, w) else { continue };
        // It shows as its base does (faded, hidden, tinted).
        let Some(color) = state.units.get(&e.id).and_then(|(b, _)| bases.get(*b).ok()).map(|s| s.color) else { continue };
        let colour = e.owner.and_then(|o| w.player(o)).map_or(0, |p| ns_sim::mapgen::color_index(&p.color));
        let Some(img) = sprites.get_colored(&mut images, &e.type_name, line, colour) else { continue };
        let anchor = unit_anchor(&sprites, e);
        let c = img.center(anchor);
        commands.spawn((Sprite { image: img.handle.clone(), color, ..default() }, Transform::from_xyz(c.x, c.y, depth(Z_UNITS, anchor.y) + 0.002), ArmSprite));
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

/// Damage bars over hurt owned units. Units carry no owner marker: they
/// show their owner in their own colours, and the original's ownership
/// markers (`useBanners`, F7) are `playerBanner` flags on islands, not yet
/// drawn here.
#[derive(Component)]
pub struct OwnerMark;

pub fn sync_marks(mut commands: Commands, game: Res<Game>, old: Query<Entity, With<OwnerMark>>) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let w = &game.world;
    for e in w.entities.values() {
        if e.owner.and_then(|o| w.player(o)).is_none() {
            continue;
        }
        let hp = w.rules.get(&e.type_name).map(|r| e.hp as f32 / r.max_hp_milli.max(1) as f32).unwrap_or(1.0);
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

/// A Storm Crystal over the head of each walker carrying one (and the
/// force field round a captive, and a Spell's bomb counting down).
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
            Transform::from_xyz(c.x, c.y, depth(band_of(w, e), a.y + 31.0)),
            CargoSprite,
        ));
    }
    // A Spell being cast: the bomb the transport drops (`requestDrop`), its
    // type's default frame, lying at its feet through the countdown
    // (`bombCountdown`, [`ns_sim::world::CAST`]) until it goes off.
    for e in w.entities.values().filter(|e| e.casting > 0) {
        let Some(spell) = e.spell.as_deref() else { continue };
        let Some(line) = sprites.type_frames(spell).map(|t| t.default) else { continue };
        let Some(img) = sprites.get(&mut images, spell, line, false) else { continue };
        let a = unit_anchor(&sprites, e);
        let c = img.center(a);
        commands.spawn((Sprite::from_image(img.handle.clone()), Transform::from_xyz(c.x, c.y, depth(band_of(w, e), a.y + 1.0)), CargoSprite));
    }
    let line = sprites.type_frames("nugget").map(|t| t.default);
    let Some(img) = line.and_then(|l| sprites.get(&mut images, "nugget", l, false)) else { return };
    // A crystal lying about keeps its worth in `cargo` too: only walkers'.
    for e in w.entities.values().filter(|e| e.cargo > 0 && w.rules.get(&e.type_name).is_some_and(|r| r.walker)) {
        let a = unit_anchor(&sprites, e) - Vec2::new(0.0, 22.0);
        let c = img.center(a);
        commands.spawn((Sprite::from_image(img.handle.clone()), Transform::from_xyz(c.x, c.y, depth(band_of(w, e), a.y + 30.0)), CargoSprite));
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
            // A shot lands in an explosion of `anim.type`: a puff of dust
            // on a Sun Barricade's field ("used when fence gets hit"),
            // a medium one for the Thunder Cannon's bolt, else a small one.
            Event::Hit { x, y, kind } => {
                let side = if kind.eq_ignore_ascii_case("fenceShield") {
                    ANIM_PUFF
                } else if kind.to_ascii_lowercase().contains("thunder") {
                    ANIM_MEDIUM
                } else {
                    ANIM_SMALL
                };
                spawn_anim(&mut commands, &sprites, side, Vec2::new(x as f32 * CELL_W / UNIT as f32, y as f32 * CELL_H / UNIT as f32));
            }
            Event::Destroyed { type_name, owner, x, y, .. } => {
                let anchor = Vec2::new(x as f32 * CELL_W + 16.0, y as f32 * CELL_H + 11.0);
                spawn_anim(&mut commands, &sprites, ANIM_LARGE, anchor);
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
                // The Explode Spells' own art is only their menu icon
                // (`spells.gif`): they go off as explosions of their size.
                match spell.to_ascii_lowercase().as_str() {
                    "bombexplodesmall" => spawn_anim(&mut commands, &sprites, ANIM_SMALL, at),
                    "bombexplodemedium" => spawn_anim(&mut commands, &sprites, ANIM_MEDIUM, at),
                    "bombexplodelarge" => spawn_anim(&mut commands, &sprites, ANIM_LARGE, at),
                    _ => spawn_effect(&mut commands, &sprites, &spell, at),
                }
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
            Event::Rejected { player, reason } if player == me => {
                if reason.starts_with("Your Priest can't reach") {
                    write_altar_debug(&game.world, me);
                }
                game.say(now, reason)
            }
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

/// `anim.type`'s explosions: very large (`A`), medium (`B`), a puff of
/// dust (`C`) and small (`D`).
const ANIM_LARGE: u8 = b'A';
const ANIM_MEDIUM: u8 = b'B';
const ANIM_PUFF: u8 = b'C';
const ANIM_SMALL: u8 = b'D';

/// One of `anim.type`'s explosions, played once at `anchor`.
fn spawn_anim(commands: &mut Commands, sprites: &Sprites, side: u8, anchor: Vec2) {
    let Some(frames) = sprites.type_frames("anim").and_then(|tf| tf.by_side.get(&side)).cloned() else { return };
    spawn_frames(commands, "anim", frames, anchor);
}

fn spawn_effect(commands: &mut Commands, sprites: &Sprites, type_name: &str, anchor: Vec2) {
    let Some(tf) = sprites.type_frames(type_name) else { return };
    spawn_frames(commands, type_name, tf.world.clone(), anchor);
}

fn spawn_frames(commands: &mut Commands, type_name: &str, frames: Vec<usize>, anchor: Vec2) {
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

    /// The Sun Cannon's turns take as many 0.2 s steps as the sim counts,
    /// each through frames the type has, ending at rest down the new lane.
    #[test]
    fn sun_cannon_paths_match_the_turn_table() {
        for a in 0..4 {
            for b in (0..4).filter(|&b| b != a) {
                let p = sun_cannon_path(a, b);
                assert_eq!(p.len() as i64, ns_sim::world::SUN_CANNON_TURN[a][b], "{a} to {b}: {p:?}");
                assert_eq!(*p.last().unwrap(), SC_REST[b]);
                let mut back = sun_cannon_path(b, a);
                back.pop();
                back.reverse();
                back.push(SC_REST[b]);
                assert_eq!(back, p, "{a} to {b} retraces {b} to {a}");
            }
        }
    }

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
