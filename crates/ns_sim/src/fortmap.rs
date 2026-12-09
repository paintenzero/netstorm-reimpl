//! A mission's battlefield from its fort (`d/*.fort`, see
//! [`ns_formats::fort`]).
//!
//! The fort stores each territory as a puzzle piece of 16x16-cell chunks
//! and a seed; the original grows the island's ground from them when the
//! map loads (`islandbuilder.cpp`), and the port grows it the
//! same way with the same generator (see [`territory_land`]), so the
//! coastlines are the original's: every saved building of every mission
//! stands on the grown ground.
//!
//! The world's neutral ground (`Chaff`) is spelled out cell by cell: each
//! geyser stands on a 3x3 islet of `noIsland` cells. Bridges saved with the
//! map are laid finished. A mission with `randGeysers` gets a few more
//! geysers on islets a bridge's reach from each home (placed
//! by the level setup), and so does the demo, whose fort
//! has none. Others have only the fort's: "Bridge the Gap" has none until
//! its tutorial reaches step C ([`crate::CommandKind::Geysers`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use ns_formats::fort::{CHUNK, WORLD_CHUNKS};
use ns_formats::{Fort, FortObject, Territory};

use crate::rng::Rng;
use crate::rules::{Kind, Rules};
use crate::world::{Ground, PlayerId, World};

/// What a mission's fort puts on the board.
#[derive(Debug, Clone, Default)]
pub struct MissionMap {
    pub territories: Vec<Territory>,
    pub objects: Vec<FortObject>,
    /// The fort's player number (1-8) of each player of the setup, in
    /// order.
    pub slots: Vec<u8>,
    /// The mission's `randGeysers`: scatter geysers around the homes.
    pub rand_geysers: bool,
}

impl MissionMap {
    pub fn new(fort: &Fort, slots: Vec<u8>) -> Self {
        Self { territories: fort.territories.clone(), objects: fort.objects.clone(), slots, rand_geysers: false }
    }
}

/// Sky left around the map's ground.
const MARGIN: i32 = 12;
/// Geysers `randGeysers` adds per held territory.
const EXTRA_GEYSERS: usize = 4;

pub(crate) type Cells = BTreeSet<(i32, i32)>;

/// Types that are not units: map markers and effects.
fn skipped(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(n.as_str(), "noisland" | "island" | "bridge") || n.starts_with("bombexplode")
}

pub fn build(map: &MissionMap, setup: &crate::MatchSetup, rules: Arc<Rules>) -> World {
    let mut rng = Rng::new(setup.seed ^ 0xF027);
    let player_of = |slot: u8| map.slots.iter().position(|&s| s == slot).map(|i| i as PlayerId + 1);
    let foot = |name: &str| rules.get(name).map_or((1, 1), |r| (r.foot_x, r.foot_y));
    // Top-left of an object (the fort keeps the bottom-right cell).
    let top_left = |o: &FortObject| {
        let (fx, fy) = foot(&o.type_name);
        (o.x - fx + 1, o.y - fy + 1)
    };

    // Which territory each chunk belongs to.
    let mut chunk_owner: BTreeMap<(i32, i32), usize> = BTreeMap::new();
    for (i, t) in map.territories.iter().enumerate() {
        for &c in &t.chunks {
            chunk_owner.insert(c, i);
        }
    }

    // Who holds each territory: its priest's player, else most of its
    // buildings'.
    let holder: Vec<Option<u8>> = (0..map.territories.len())
        .map(|i| {
            let objs = map.objects.iter().filter(|o| o.territory == Some(map.territories[i].index) && o.owner != 0);
            let mut votes: BTreeMap<u8, usize> = BTreeMap::new();
            for o in objs {
                let w = if rules.get(&o.type_name).is_some_and(|r| r.kind == Kind::Priest) { 1000 } else { 1 };
                *votes.entry(o.owner).or_default() += w;
            }
            votes.into_iter().max_by_key(|&(s, n)| (n, std::cmp::Reverse(s))).map(|(s, _)| s)
        })
        .collect();

    // Ground every territory object needs. The original's ground (below)
    // already holds every saved building; this only guards odd forts.
    let mut forced: Vec<Cells> = vec![Cells::new(); map.territories.len()];
    let bridges: Vec<(i32, i32, u8, Option<u8>)> =
        map.objects.iter().filter(|o| o.type_name == "bridge").map(|o| (o.x, o.y, o.owner, o.frame)).collect();
    let bridge_cells: BTreeSet<(i32, i32)> = bridges.iter().map(|&(x, y, _, _)| (x, y)).collect();
    let mut islets = Cells::new();
    for o in &map.objects {
        let n = o.type_name.to_ascii_lowercase();
        if n == "noisland" {
            islets.insert((o.x, o.y));
            continue;
        }
        if n == "island" {
            for y in o.y - 2..=o.y {
                for x in o.x - 2..=o.x {
                    islets.insert((x, y));
                }
            }
            continue;
        }
        if skipped(&n) {
            continue;
        }
        let Some(ti) = o.territory.and_then(|t| map.territories.iter().position(|x| x.index == t)) else { continue };
        if rules.get(&o.type_name).is_some_and(|r| r.flies) {
            continue;
        }
        let (fx, fy) = foot(&o.type_name);
        let (x0, y0) = top_left(o);
        for y in y0..y0 + fy {
            for x in x0..x0 + fx {
                forced[ti].insert((x, y));
            }
        }
    }

    // Grow each territory's ground.
    let lands: Vec<Cells> = map
        .territories
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut land = territory_land(t, &chunk_owner, i);
            land.extend(forced[i].iter().copied());
            connect(&mut land);
            land
        })
        .collect();

    // Edge farms, round what the fort already holds.
    let ground: Cells = lands.iter().flatten().copied().collect();
    let mut blocked: Cells = forced.iter().flatten().copied().collect();
    blocked.extend(islets.iter().copied());
    let farms: Cells =
        map.territories.iter().enumerate().flat_map(|(i, t)| territory_farms(t, &chunk_owner, i, &ground, &blocked)).collect();

    // `randGeysers`: more geysers around the homes.
    let mut extra: Vec<(i32, i32)> = Vec::new();
    if map.rand_geysers && rules.get("geyser").is_some() {
        let mut occupied: Cells = lands.iter().flatten().copied().collect();
        occupied.extend(islets.iter().copied());
        for (i, land) in lands.iter().enumerate() {
            if holder[i].and_then(player_of).is_none() {
                continue;
            }
            for k in 0..EXTRA_GEYSERS {
                if let Some(at) = place_islet(land, &occupied, k, EXTRA_GEYSERS, &mut rng) {
                    for y in at.1..at.1 + 3 {
                        for x in at.0..at.0 + 3 {
                            islets.insert((x, y));
                            occupied.insert((x, y));
                        }
                    }
                    extra.push(at);
                }
            }
        }
    }

    // The board: everything above, with sky around it.
    let mut all: Vec<(i32, i32)> = lands.iter().flatten().copied().collect();
    all.extend(islets.iter().copied());
    all.extend(bridge_cells.iter().copied());
    for o in &map.objects {
        all.push((o.x, o.y));
    }
    if all.is_empty() {
        all.push((0, 0));
    }
    let (x0, y0) = all.iter().fold((i32::MAX, i32::MAX), |(a, b), &(x, y)| (a.min(x), b.min(y)));
    let (x1, y1) = all.iter().fold((i32::MIN, i32::MIN), |(a, b), &(x, y)| (a.max(x), b.max(y)));
    let (ox, oy) = (MARGIN - x0, MARGIN - y0);
    let width = (x1 - x0 + 1 + 2 * MARGIN).max(48);
    let height = (y1 - y0 + 1 + 2 * MARGIN).max(40);
    let mut w = World::new(rules.clone(), width, height, setup.seed);
    crate::mapgen::apply_options(&mut w, setup);
    for ps in &setup.players {
        w.add_player(&ps.name, &ps.color, ps.team, ps.storm_power, ps.ai);
        w.players.last_mut().unwrap().tech = ps.tech.clone();
        w.players.last_mut().unwrap().stock = ps.prod.clone();
        w.players.last_mut().unwrap().allowed = ps.allowed.clone();
        // `aiOff`: a computer player that never moves.
        if ps.idle {
            w.players.last_mut().unwrap().ai = None;
        }
        let id = w.players.last().unwrap().id;
        w.set_ai_params(id, &ps.ai_params);
    }

    // Territories become islands; the one with a player's priest is home.
    let shift = |c: &Cells| c.iter().map(|&(x, y)| (x + ox, y + oy)).collect::<Vec<_>>();
    let mut island_of = Vec::new();
    for (i, land) in lands.iter().enumerate() {
        let owner = holder[i].and_then(player_of);
        let has_priest = map.objects.iter().any(|o| {
            o.territory == Some(map.territories[i].index)
                && player_of(o.owner) == owner
                && rules.get(&o.type_name).is_some_and(|r| r.kind == Kind::Priest)
        });
        let id = w.add_island_cells(&shift(land), if has_priest { owner } else { None });
        w.islands[id as usize].owner = owner;
        island_of.push(id);
    }
    // Neutral islets, one island per patch.
    for patch in components(&islets) {
        w.add_island_cells(&shift(&patch), None);
    }
    for &(x, y) in &farms {
        if let Some(c) = w.cells.get_mut(((y + oy) * width + x + ox) as usize).filter(|c| matches!(c.ground, Ground::Island(_))) {
            c.farm = true;
        }
    }
    // As saved: each tile's frame gives its letter, cracks and hardening.
    for &(x, y, owner, frame) in &bridges {
        if let Some(p) = player_of(owner) {
            w.lay_bridge_frame(x + ox, y + oy, p, frame);
        }
    }

    // Units: territories first (their priests settle the homes), then the
    // rest of the world.
    let mut order: Vec<&FortObject> = map.objects.iter().filter(|o| !skipped(&o.type_name)).collect();
    order.sort_by_key(|o| (o.territory.is_none(), rules.get(&o.type_name).is_none_or(|r| r.kind != Kind::Priest)));
    for o in order {
        let Some(r) = rules.get(&o.type_name) else { continue };
        if !r.has_art {
            continue;
        }
        let (x, y) = top_left(o);
        let owner = match r.kind {
            Kind::Geyser | Kind::Nugget | Kind::Obelisk => None,
            _ => player_of(o.owner).or_else(|| o.territory.and_then(|t| {
                let i = map.territories.iter().position(|x| x.index == t)?;
                holder[i].and_then(player_of)
            })),
        };
        // `aiNoTemple`: that player's Temple is left out.
        if r.temple && owner.is_some_and(|p| setup.players.get(p as usize - 1).is_some_and(|ps| ps.no_temple)) {
            continue;
        }
        let made = w.spawn(&r.name.clone(), owner, x + ox, y + oy);
        // An Obelisk holds the Spell its fort names.
        if let (Some(id), Kind::Obelisk) = (made, r.kind) {
            w.entities.get_mut(&id).unwrap().spell = o.contents.first().cloned();
        }
        // An aimed unit faces as its saved frame shows.
        if let (Some(id), Some(f)) = (made, o.frame.and_then(|l| r.facing_of_frame(l as usize))) {
            w.entities.get_mut(&id).unwrap().facing = f;
        }
        if made.is_none() && std::env::var_os("NS_MAPDEBUG").is_some() {
            let who = w.cell(x + ox, y + oy).and_then(|c| c.occupant).and_then(|id| w.entities.get(&id)).map(|e| (e.type_name.clone(), e.x - ox, e.y - oy));
            eprintln!("{} at {},{} blocked by {:?}", r.name, x, y, who);
        }
    }
    for (x, y) in extra {
        w.spawn("geyser", None, x + ox, y + oy);
    }
    // A player whose priest found no ground still needs a home.
    for i in 0..w.players.len() {
        if w.players[i].home_island == u16::MAX {
            let id = w.players[i].id;
            if let Some(&isl) = island_of.iter().find(|&&isl| w.islands[isl as usize].owner == Some(id)) {
                w.players[i].home_island = isl;
                w.islands[isl as usize].home_of = Some(id);
            }
        }
    }
    w.mark_territory_dirty();
    w
}

/// The original's generator for terrain: a 32-bit LCG
/// whose high half is the value.
pub(crate) struct Lcg(pub(crate) u32);

impl Lcg {
    pub(crate) fn next(&mut self) -> i32 {
        if self.0 == 0 {
            self.0 = 0x0BAD_0BAD;
        }
        self.0 = self.0.wrapping_mul(0x10003).wrapping_add(3);
        (self.0 >> 16) as i32
    }

    /// `0..n`; nothing is drawn for `n <= 0`.
    pub(crate) fn range(&mut self, n: i32) -> i32 {
        if n <= 0 { 0 } else { self.next() % n }
    }
}

/// Which sides of a puzzle-piece chunk join its neighbours, by the piece's
/// letter (bits north 1, east 2, south 4, west 8).
fn piece_links(letter: u8) -> u8 {
    match letter {
        b'A' => 15,
        b'B' => 7,
        b'C' => 14,
        b'D' => 13,
        b'E' => 11,
        b'F' => 6,
        b'G' => 12,
        b'H' => 9,
        b'I' => 3,
        b'J' => 5,
        b'K' => 10,
        b'L' => 4,
        b'M' => 8,
        b'N' => 1,
        b'O' => 2,
        _ => 0,
    }
}

/// The links of each chunk of a territory, from its shape's letters. The
/// forts on the disc all lay their shapes unrotated; a rotated one joins
/// the neighbouring chunks it has.
fn chunk_links(t: &Territory) -> BTreeMap<(i32, i32), u8> {
    let (w, h, letters) = ns_formats::fort::SHAPES[t.shape as usize % ns_formats::fort::SHAPES.len()];
    let mut out = BTreeMap::new();
    if t.rotation == 0 {
        for y in 0..h {
            for x in 0..w {
                let l = letters.as_bytes()[(y * w + x) as usize];
                if l != b'.' {
                    out.insert((t.chunk_x + x, t.chunk_y + y), piece_links(l));
                }
            }
        }
    }
    if out.len() != t.chunks.len() || !t.chunks.iter().all(|c| out.contains_key(c)) {
        out.clear();
        let have: BTreeSet<(i32, i32)> = t.chunks.iter().copied().collect();
        for &(cx, cy) in &t.chunks {
            let mut m = 0;
            for (bit, (dx, dy)) in [(1, (0, -1)), (2, (1, 0)), (4, (0, 1)), (8, (-1, 0))] {
                if have.contains(&(cx + dx, cy + dy)) {
                    m |= bit;
                }
            }
            out.insert((cx, cy), m);
        }
    }
    out
}

/// A territory's ground, grown as the original grows it when a map loads
/// (`islandbuilder.cpp`).
///
/// Every chunk, row by row, gets a 4x4 core placed by the territory's seed
/// and a strip two cells wide to each joined side; the territory's second
/// chunk also gets a 10x10 block. Each chunk then floods from random
/// ground cells of its own until it has grown by `50 + rand(30)` percent
/// of a chunk less what it had (at least 20%), using a generator seeded
/// with the seed and the chunk's place in the order. Ground spreads only
/// into the territory's own chunks. Two passes then fill each sky cell
/// beside ground that has five ground cells in a row around it.
pub(crate) fn territory_land(t: &Territory, chunk_owner: &BTreeMap<(i32, i32), usize>, me: usize) -> Cells {
    const SIDE: i32 = WORLD_CHUNKS * CHUNK;
    let links = chunk_links(t);
    let mine = |x: i32, y: i32| {
        let c = ((x / CHUNK).clamp(0, WORLD_CHUNKS - 1), (y / CHUNK).clamp(0, WORLD_CHUNKS - 1));
        chunk_owner.get(&c) == Some(&me)
    };
    let mut grid = vec![false; (SIDE * SIDE) as usize];
    let at = |x: i32, y: i32| ((0..SIDE).contains(&x) && (0..SIDE).contains(&y)).then(|| (x * SIDE + y) as usize);
    let is = |g: &[bool], x: i32, y: i32| at(x, y).is_some_and(|i| g[i]);
    // Paints a rectangle (ends excluded) and counts the new ground.
    let paint = |g: &mut [bool], x0: i32, y0: i32, x1: i32, y1: i32| -> i32 {
        let mut n = 0;
        for x in x0..x1 {
            for y in y0..y1 {
                if let Some(i) = at(x, y) {
                    n += !g[i] as i32;
                    g[i] = true;
                }
            }
        }
        n
    };
    // The chunks in the original's order: row by row.
    let mut order: Vec<(i32, i32)> = t.chunks.iter().copied().filter(|&(x, y)| chunk_owner.get(&(x, y)) == Some(&me)).collect();
    order.sort_by_key(|&(x, y)| (y, x));
    let seed = t.seed as u32;
    let mut count = 0u32;
    let mut areas = Vec::new();
    for &(cx, cy) in &order {
        let mut rng = Lcg(count.wrapping_mul(4323).wrapping_add(seed));
        count += 1;
        let (bx, by) = (cx * CHUNK, cy * CHUNK);
        let mut x1 = bx + 4 + (seed & 7) as i32;
        let mut y1 = by + 4 + ((9999 - seed) & 7) as i32;
        let (mut x2, mut y2) = (x1 + 2, y1 + 2);
        let mut painted = paint(&mut grid, x1 - 1, y1 - 1, x2 + 1, y2 + 1);
        let l = links.get(&(cx, cy)).copied().unwrap_or(0);
        if l & 1 != 0 {
            y1 = by;
        }
        if l & 4 != 0 {
            y2 = by + CHUNK;
        }
        if l & 8 != 0 {
            x1 = bx;
        }
        if l & 2 != 0 {
            x2 = bx + CHUNK;
        }
        painted += paint(&mut grid, x1, y1, x2, y2);
        if count == 2 {
            painted += paint(&mut grid, bx + 3, by + 3, bx + 13, by + 13);
        }
        let share = (-(painted * 100) / 256 + 50 + rng.range(30)).max(20);
        areas.push(share * 256 / 100);
    }
    // Growth: the counter goes on from the cores.
    for (&(cx, cy), &area) in order.iter().zip(&areas) {
        let mut rng = Lcg(count.wrapping_mul(4323).wrapping_add(seed));
        count += 1;
        let mut budget = area;
        let mut guard = 1000;
        while budget > 0 {
            if guard == 0 {
                break;
            }
            guard -= 1;
            let rx = rng.range(15) + cx * CHUNK;
            let ry = rng.range(15) + cy * CHUNK;
            rng.range(1);
            if !is(&grid, rx, ry) {
                continue;
            }
            let before = budget;
            for y in ry - 1..=ry + 1 {
                for x in rx - 1..=rx + 1 {
                    if let Some(i) = at(x, y) {
                        if !grid[i] && mine(x, y) {
                            grid[i] = true;
                            budget -= 1;
                        }
                    }
                }
            }
            if budget < before {
                guard = 1000;
            }
        }
    }
    // Filling in, in place, column by column
    // within each row.
    const RING: [(i32, i32); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    for _ in 0..2 {
        for y in 1..SIDE {
            for x in 1..SIDE - 1 {
                if is(&grid, x, y) || ![(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|&(dx, dy)| is(&grid, x + dx, y + dy)) {
                    continue;
                }
                let mut run = 0;
                for k in 0..13 {
                    let (dx, dy) = RING[k & 7];
                    if is(&grid, x + dx, y + dy) {
                        run += 1;
                        if run >= 5 && k & 1 == 1 {
                            grid[(x * SIDE + y) as usize] = true;
                            break;
                        }
                    } else {
                        run = 0;
                    }
                }
            }
        }
    }
    let mut land = Cells::new();
    for x in 0..SIDE {
        for y in 0..SIDE {
            if grid[(x * SIDE + y) as usize] {
                land.insert((x, y));
            }
        }
    }
    land
}

/// The territory's edge farms, placed as the original places them when
/// the map loads (`populateTerritory`):
/// twenty a chunk of its shape, in 3x3 patches round random ground cells
/// of its chunks (the terrain generator seeded with the
/// territory's seed times 77), with 30000 tries after the last success. A
/// try on an inner corner of the coast counts but leaves the ground be. Farms go round what the fort already holds: a cell under
/// a saved object or a geyser islet is no place for one.
pub(crate) fn territory_farms(t: &Territory, chunk_owner: &BTreeMap<(i32, i32), usize>, me: usize, ground: &Cells, blocked: &Cells) -> Cells {
    let mut farms = Cells::new();
    let mine: Vec<(i32, i32)> = chunk_owner.iter().filter(|(_, &o)| o == me).map(|(&c, _)| c).collect();
    if mine.is_empty() {
        return farms;
    }
    let left = mine.iter().map(|c| c.0).min().unwrap() * CHUNK;
    let top = mine.iter().map(|c| c.1).min().unwrap() * CHUNK;
    let right = (mine.iter().map(|c| c.0).max().unwrap() + 1) * CHUNK;
    let bottom = (mine.iter().map(|c| c.1).max().unwrap() + 1) * CHUNK;
    let own = |x: i32, y: i32| x >= 0 && y >= 0 && chunk_owner.get(&(x / CHUNK, y / CHUNK)) == Some(&me);
    let mut rng = Lcg(t.seed as u32 * 77);
    let mut left_to_place = 20 * t.chunks.len() as i32;
    let mut attempts = 30_000;
    let try_place = |farms: &mut Cells, x: i32, y: i32| -> bool {
        if !ground.contains(&(x, y)) || farms.contains(&(x, y)) || blocked.contains(&(x, y)) || !own(x, y) {
            return false;
        }
        // Island ground not yet farmed.
        let isle = |x: i32, y: i32| ground.contains(&(x, y)) && !farms.contains(&(x, y));
        let inner = [(-1, -1), (1, -1), (1, 1), (-1, 1)].iter().any(|&(dx, dy)| !isle(x + dx, y + dy) && isle(x, y + dy) && isle(x + dx, y));
        if !inner {
            farms.insert((x, y));
        }
        true
    };
    while left_to_place > 0 {
        let y = top + rng.range(bottom - top);
        let x = left + rng.range(right - left);
        if try_place(&mut farms, x, y) {
            left_to_place -= 1;
            attempts = 30_000;
            'patch: for dx in -1..=1 {
                for dy in -1..=1 {
                    if left_to_place == 0 {
                        break 'patch;
                    }
                    if try_place(&mut farms, x + dx, y + dy) {
                        left_to_place -= 1;
                    }
                }
            }
        }
        if left_to_place == 0 {
            break;
        }
        attempts -= 1;
        if attempts == 0 {
            break;
        }
    }
    farms
}

fn bounds(c: &Cells) -> (i32, i32, i32, i32) {
    c.iter().fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |(a, b, p, q), &(x, y)| (a.min(x), b.min(y), p.max(x), q.max(y)))
}

/// Groups cells into 4-connected patches.
pub(crate) fn components(cells: &Cells) -> Vec<Cells> {
    let mut left = cells.clone();
    let mut out = Vec::new();
    while let Some(&start) = left.iter().next() {
        let mut patch = Cells::new();
        let mut q = VecDeque::from([start]);
        left.remove(&start);
        while let Some((x, y)) = q.pop_front() {
            patch.insert((x, y));
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                if left.remove(&(x + dx, y + dy)) {
                    q.push_back((x + dx, y + dy));
                }
            }
        }
        out.push(patch);
    }
    out
}

/// Joins every patch of a territory's ground to the largest with a
/// three-cell-wide causeway, so it is one island.
pub(crate) fn connect(land: &mut Cells) {
    loop {
        let mut parts = components(land);
        if parts.len() <= 1 {
            return;
        }
        parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
        let main = &parts[0];
        let other = &parts[1];
        // The closest pair of cells.
        let mut best = (i32::MAX, (0, 0), (0, 0));
        for &a in other {
            for &b in main {
                let d = (a.0 - b.0).abs() + (a.1 - b.1).abs();
                if d < best.0 {
                    best = (d, a, b);
                }
            }
        }
        let (_, (ax, ay), (bx, by)) = best;
        let mut x = ax;
        let mut y = ay;
        let lay = |x: i32, y: i32, land: &mut Cells| {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    land.insert((x + dx, y + dy));
                }
            }
        };
        while x != bx {
            lay(x, y, land);
            x += (bx - x).signum();
        }
        while y != by {
            lay(x, y, land);
            y += (by - y).signum();
        }
        lay(x, y, land);
    }
}

/// A free 3x3 islet `k` of `n` around a territory, a short bridge away
/// (top-left cell).
fn place_islet(land: &Cells, occupied: &Cells, k: usize, n: usize, rng: &mut Rng) -> Option<(i32, i32)> {
    let (x0, y0, x1, y1) = bounds(land);
    let (cx, cy) = ((x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0);
    let base = std::f64::consts::TAU * k as f64 / n as f64 + 0.6;
    for attempt in 0..24 {
        let angle = base + (rng.range(-30, 30) as f64).to_radians() + attempt as f64 * 0.13;
        let (dx, dy) = (angle.cos(), angle.sin());
        // Walk out of the island, then a gap a few bridge pieces long.
        let mut t = 0.0;
        while t < 64.0 {
            let (x, y) = ((cx + dx * t).round() as i32, (cy + dy * t).round() as i32);
            let near = (-1..=1).any(|j| (-1..=1).any(|i| land.contains(&(x + i, y + j))));
            if !near && t > 2.0 {
                break;
            }
            t += 1.0;
        }
        t += rng.range(4, 7) as f64;
        let (gx, gy) = ((cx + dx * t).round() as i32 - 1, (cy + dy * t).round() as i32 - 1);
        let free = (gy - 3..gy + 6).all(|y| (gx - 3..gx + 6).all(|x| !occupied.contains(&(x, y))));
        let on_world = gx >= 0 && gy >= 0 && gx + 3 <= WORLD_CHUNKS * CHUNK && gy + 3 <= WORLD_CHUNKS * CHUNK;
        if free && on_world {
            return Some((gx, gy));
        }
    }
    None
}
