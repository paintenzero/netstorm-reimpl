//! A battle's map (multiplayer play and skirmishes), built as the
//! original builds it (`islandbuilder.cpp`):
//! each player's home territory takes two by two chunks out in its
//! direction from the middle of the 16x16-chunk world, and the rest of
//! the sky gets an archipelago of neutral islands, grown from random
//! seeds until 15 to 35 percent of the world is ground.
//!
//! A player's home is its fort's territory in the original; the port
//! gives each player the square two-by-two piece with a seed of its own
//! and grows it as a mission's territories grow ([`territory_land`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use ns_formats::fort::{CHUNK, SHAPES, WORLD_CHUNKS};
use ns_formats::Territory;

use crate::fortmap::{components, connect, territory_farms, territory_land, Cells, Lcg};
use crate::mapgen::MatchSetup;
use crate::rng::Rng;
use crate::rules::{Kind, Rules};
use crate::world::{PlayerId, World, MAX_RANK};

/// The direction (0 north, clockwise to 7 north-west) of each player's
/// home, by player number 1-8.
pub const PLAYER_DIRECTION: [u8; 9] = [0, 4, 0, 6, 2, 7, 3, 5, 1];

/// The eight neighbours, clockwise from the north.
const DIRS: [(i32, i32); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];

/// Chunks the archipelago reaches past the battle area.
const MARGIN: i32 = 2;
/// The share of ground, in percent, drawn twice between these halves unless the Archipelago option fixes it.
const DENSITY: (i32, i32) = (15, 35);

/// The top-left chunk of the two by two a home takes in a battle
/// (`ChunkMap.cpp`): four chunks out from the middle in its
/// direction, a diagonal four more round to the side.
pub fn home_chunk(direction: u8) -> (i32, i32) {
    let d = direction as usize & 7;
    let (dx, dy) = DIRS[d & !1];
    let (dx, dy) = (4 * dx, 4 * dy);
    let (mut right, mut bottom) = (9 + dx, 9 + dy);
    if d & 1 == 1 {
        right -= dy;
        bottom += dx;
    }
    (right - 2, bottom - 2)
}

/// The neutral ground. `seed` is the seed of the first
/// claimed chunk, row by row; `owned` tells a claimed chunk;
/// `homes` are the players' two-by-two chunks, cleared of it.
pub(crate) fn archipelago(seed: u32, owned: &dyn Fn(i32, i32) -> bool, homes: &[(i32, i32)]) -> Cells {
    // The default battle area, chunks 1 to 15, widened by
    // the margin (one less before) and capped at the world's edge; its
    // cells are not capped, and run on to 17 chunks.
    let (c0, c1) = (1 - MARGIN + 1, 15 + MARGIN);
    let (lo, hi) = (c0 * CHUNK, c1 * CHUNK);
    let span = c1.min(WORLD_CHUNKS) - c0;
    let g = hi + 1;
    let mut grid = vec![false; (g * g) as usize];
    let at = |x: i32, y: i32| ((0..g).contains(&x) && (0..g).contains(&y)).then(|| (x * g + y) as usize);
    let is = |grid: &[bool], x: i32, y: i32| at(x, y).is_some_and(|i| grid[i]);

    // Seeds: (2m+2)^2 * 85/25 cells on unclaimed chunks.
    let mut rng = Lcg(seed.wrapping_mul(93));
    let mut passes = (2 * MARGIN + 2).pow(2) * 85 / 25;
    while passes > 0 {
        let x = lo + 2 + rng.range(hi - 2 - (lo + 2));
        let y = lo + 2 + rng.range(hi - 2 - (lo + 2));
        if owned((x >> 4).min(WORLD_CHUNKS - 1), (y >> 4).min(WORLD_CHUNKS - 1)) {
            continue;
        }
        if let Some(i) = at(x, y) {
            grid[i] = true;
        }
        passes -= 1;
    }

    // How much ground: twice a draw between the halves of 15% and 35%.
    let mut rng = Lcg(seed.wrapping_mul(443));
    let area = span * span * 256;
    let (min, max) = (DENSITY.0 * area / 100 / 2, DENSITY.1 * area / 100 / 2);
    let first = min + rng.range(max - min);
    let mut budget = first + min + rng.range(max - min);

    // Growth: a random cell of the area; if ground, the
    // cells round it become ground too. A thousand misses in a row end it.
    let cells = (span << 4) - 1;
    let mut guard = 1000;
    while budget > 0 {
        if guard == 0 {
            break;
        }
        guard -= 1;
        let x = rng.range(cells) + c0 * CHUNK;
        let y = rng.range(cells) + c0 * CHUNK;
        rng.range(1);
        if !is(&grid, x, y) {
            continue;
        }
        let before = budget;
        for yy in y - 1..=y + 1 {
            for xx in x - 1..=x + 1 {
                if let Some(i) = at(xx, yy) {
                    if !grid[i] {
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

    // The homes' chunks are cleared for the homes.
    for &(hx, hy) in homes {
        for x in hx * CHUNK..(hx + 2) * CHUNK {
            for y in hy * CHUNK..(hy + 2) * CHUNK {
                if let Some(i) = at(x, y) {
                    grid[i] = false;
                }
            }
        }
    }

    // One pass of filling in: a sky cell beside
    // ground with five ground cells in a row round it.
    for x in 1..hi {
        for y in 1..hi - 1 {
            if is(&grid, x, y) || ![(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|&(dx, dy)| is(&grid, x + dx, y + dy)) {
                continue;
            }
            let mut run = 0;
            for k in 0..13 {
                let (dx, dy) = DIRS[k & 7];
                if is(&grid, x + dx, y + dy) {
                    run += 1;
                    if run >= 5 && k & 1 == 1 {
                        grid[(x * g + y) as usize] = true;
                        break;
                    }
                } else {
                    run = 0;
                }
            }
        }
    }

    // Wearing away, until nothing changes: ground
    // with too little ground round it (each side cell counting twice, each
    // corner once; four or less) falls away.
    loop {
        let mut changed = false;
        for y in 1..hi - 1 {
            for x in 1..hi - 1 {
                if !is(&grid, x, y) {
                    continue;
                }
                let count: i32 = DIRS.iter().enumerate().filter(|&(_, &(dx, dy))| is(&grid, x + dx, y + dy)).map(|(k, _)| if k % 2 == 0 { 2 } else { 1 }).sum();
                if count <= 4 {
                    grid[(x * g + y) as usize] = false;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    let side = WORLD_CHUNKS * CHUNK;
    let mut land = Cells::new();
    for x in 0..side {
        for y in 0..side {
            if grid[(x * g + y) as usize] {
                land.insert((x, y));
            }
        }
    }
    land
}

pub fn build(setup: &MatchSetup, rules: Arc<Rules>) -> World {
    let side = WORLD_CHUNKS * CHUNK;
    let mut rng = Rng::new(setup.seed ^ 0x51ED);
    let square = SHAPES.iter().position(|s| s.2 == "FGIH").unwrap_or(0) as u8;
    let players = &setup.players[..setup.players.len().min(8)];

    // Each player's home territory.
    let mut territories = Vec::new();
    let mut taken = [false; 8];
    for i in 0..players.len() {
        let mut dir = setup.slots.get(i).map_or(PLAYER_DIRECTION[i + 1], |&s| s % 8);
        while taken[dir as usize] {
            dir = (dir + 1) % 8;
        }
        taken[dir as usize] = true;
        let (cx, cy) = home_chunk(dir);
        let drawn = rng.range(1, 255) as u8;
        let seed = if players[i].home != 0 { players[i].home } else { drawn };
        territories.push(Territory {
            index: i,
            shape: square,
            rotation: 0,
            chunk_x: cx,
            chunk_y: cy,
            seed,
            chunks: vec![(cx, cy), (cx + 1, cy), (cx, cy + 1), (cx + 1, cy + 1)],
        });
    }
    let mut chunk_owner: BTreeMap<(i32, i32), usize> = BTreeMap::new();
    for (i, t) in territories.iter().enumerate() {
        for &c in &t.chunks {
            chunk_owner.insert(c, i);
        }
    }
    let lands: Vec<Cells> = territories
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut land = territory_land(t, &chunk_owner, i);
            connect(&mut land);
            land
        })
        .collect();
    let home_ground: Cells = lands.iter().flatten().copied().collect();

    // The archipelago, seeded by the first claimed chunk's seed.
    let first = (0..WORLD_CHUNKS).flat_map(|y| (0..WORLD_CHUNKS).map(move |x| (x, y))).find_map(|c| chunk_owner.get(&c));
    let seed = first.map_or(0x2333, |&i| territories[i].seed as u32);
    let homes: Vec<(i32, i32)> = territories.iter().map(|t| (t.chunk_x, t.chunk_y)).collect();
    let mut neutral = archipelago(seed, &|x, y| chunk_owner.contains_key(&(x, y)), &homes);
    // Kept off the homes, so that each stays an island of its own.
    neutral.retain(|&(x, y)| {
        !chunk_owner.contains_key(&(x / CHUNK, y / CHUNK))
            && !(-1..=1).any(|dy| (-1..=1).any(|dx| home_ground.contains(&(x + dx, y + dy))))
    });

    let mut w = World::new(rules.clone(), side, side, setup.seed);
    crate::mapgen::apply_options(&mut w, setup);
    for ps in players {
        w.add_player(&ps.name, &ps.color, ps.team, ps.storm_power, ps.ai);
        let p = w.players.last_mut().unwrap();
        p.tech = ps.tech.clone();
        p.stock = ps.prod.clone();
        p.allowed = ps.allowed.clone();
        if ps.idle {
            p.ai = None;
        }
        let id = p.id;
        w.set_ai_params(id, &ps.ai_params);
        let p = w.players.last_mut().unwrap();
        p.altar_level = ps.altar.clamp(1, 3);
        p.rank = ps.rank.min(MAX_RANK);
        p.basics = ps.basics.clone();
    }

    // Homes, then the neutral islands, then the homes' edge farms.
    let mut homes_ids = Vec::new();
    for (i, land) in lands.iter().enumerate() {
        let pid = i as PlayerId + 1;
        let cells: Vec<(i32, i32)> = land.iter().copied().collect();
        let id = w.add_island_cells(&cells, Some(pid));
        w.islands[id as usize].owner = Some(pid);
        homes_ids.push(id);
    }
    for patch in components(&neutral) {
        let cells: Vec<(i32, i32)> = patch.into_iter().collect();
        w.add_island_cells(&cells, None);
    }
    let mut blocked = Cells::new();
    for (i, land) in lands.iter().enumerate() {
        let pid = i as PlayerId + 1;
        let placed = place_home(&mut w, pid, land, setup.players[i].no_temple);
        let altar = setup.players[i].altar;
        let fort = if players[i].home != 0 { players[i].fort.as_slice() } else { &[] };
        let kept_altar = place_kept(&mut w, pid, homes_ids[i], fort, altar);
        if altar >= 2 && !kept_altar {
            place_upgraded_altar(&mut w, pid, land, altar);
        }
        blocked.extend(placed);
    }
    for (i, t) in territories.iter().enumerate() {
        for (x, y) in territory_farms(t, &chunk_owner, i, &home_ground, &blocked) {
            if let Some(c) = w.cells.get_mut((y * side + x) as usize) {
                if matches!(c.ground, crate::world::Ground::Island(_)) && c.occupant.is_none() {
                    c.farm = true;
                }
            }
        }
    }

    // Initial geysers ("Creating initial geysers"), from
    // the nugget placer with `predictableGeysers` on: three
    // round each of the first three players' homes and four round each
    // other's, drawn from one LCG seeded 0xFED in
    // the player's bounds (the home's chunks and four cells round them); then (12 - n) x n more for n players over the whole
    // battle, in two halves from a fresh LCG seeded 0xFED, kept out of
    // every home's bounds widened by 12 cells.
    // The first half stands on the archipelago's ground, the second in
    // open sky: the first half's kind is the sky only in the Auto-Demo
    // (`Guide::isDemo`, the mission's flag), which is a fort's map, not this one.
    let bounds: Vec<[i32; 4]> = territories
        .iter()
        .map(|t| {
            let (l, t0) = (t.chunk_x * CHUNK - 4, t.chunk_y * CHUNK - 4);
            [l, t0, l + 2 * CHUNK + 8, t0 + 2 * CHUNK + 8]
        })
        .collect();
    let mut lcg = Lcg(0xFED);
    for (i, b) in bounds.iter().enumerate() {
        nuggets(&mut w, &mut lcg, if i < 3 { 3 } else { 4 }, *b, &[], false);
    }
    let n = players.len() as i32;
    let total = (12 - n) * n;
    let keep_out: Vec<[i32; 4]> = bounds.iter().map(|b| [b[0] - 12, b[1] - 12, b[2] + 12, b[3] + 12]).collect();
    let mut lcg = Lcg(0xFED);
    let all = [0, 0, side, side];
    nuggets(&mut w, &mut lcg, total / 2, all, &keep_out, true);
    nuggets(&mut w, &mut lcg, total - total / 2, all, &keep_out, false);
    w.mark_territory_dirty();
    w
}

/// Where a `fx` by `fy` footprint fits on `land`, free, nearest `near`.
fn spot(w: &World, land: &Cells, fx: i32, fy: i32, near: (f64, f64)) -> Option<(i32, i32)> {
    let mut best: Option<(f64, (i32, i32))> = None;
    for &(x, y) in land {
        let fits = (y..y + fy).all(|cy| (x..x + fx).all(|cx| land.contains(&(cx, cy)))) && w.footprint_free(x, y, fx, fy);
        if !fits {
            continue;
        }
        let d = (x as f64 + fx as f64 / 2.0 - near.0).powi(2) + (y as f64 + fy as f64 / 2.0 - near.1).powi(2);
        if best.is_none_or(|(b, _)| d < b) {
            best = Some((d, (x, y)));
        }
    }
    best.map(|(_, at)| at)
}

fn centre(land: &Cells) -> (f64, f64) {
    let n = land.len().max(1) as f64;
    let (sx, sy) = land.iter().fold((0.0, 0.0), |(a, b), &(x, y)| (a + x as f64, b + y as f64));
    (sx / n, sy / n)
}

/// A new home as the forts hold one ("The War Begins": a Temple, a
/// Residence and the High Priest): the Temple by turns Wind, Rain and
/// Thunder (there is no Sun Temple) in the middle of the island, the
/// Residence and the Priest beside it. Rules without Temples (the builtin
/// test set) get the Altar instead. Returns the cells they take.
fn place_home(w: &mut World, pid: PlayerId, land: &Cells, no_temple: bool) -> Cells {
    let rules = w.rules.clone();
    let mid = centre(land);
    let mut used = Cells::new();
    let mut put = |w: &mut World, name: &str, near: (f64, f64)| -> Option<(i32, i32)> {
        let r = rules.get(name)?;
        let at = spot(w, land, r.foot_x, r.foot_y, near)?;
        w.spawn(name, Some(pid), at.0, at.1)?;
        for y in at.1..at.1 + r.foot_y {
            for x in at.0..at.0 + r.foot_x {
                used.insert((x, y));
            }
        }
        Some(at)
    };
    let themes = ["windVortex", "rainVortex", "thunderVortex"];
    let temple = rules
        .get(themes[(pid as usize + 2) % 3])
        .filter(|r| r.temple && r.has_art)
        .or_else(|| rules.units.values().find(|u| u.kind == Kind::Altar))
        .map(|r| r.name.clone());
    let mut beside = mid;
    if let Some(t) = temple.filter(|_| !no_temple) {
        if let Some((x, y)) = put(w, &t, mid) {
            let r = rules.get(&t).unwrap();
            beside = ((x + r.foot_x + 2) as f64, y as f64 + r.foot_y as f64 / 2.0);
        }
    }
    if rules.get("residence").is_some_and(|r| r.has_art) {
        put(w, "residence", beside);
    }
    if rules.get("priest").is_some() {
        put(w, "priest", (mid.0, mid.1 + 5.0));
    }
    used
}

/// The buildings the player's fort kept from the last battle, where they
/// stood on the home island (the same island, grown from the same seed),
/// finished; one that no longer fits (the Temple's alignment moves it with
/// the seat) is lost. A kept Altar takes the player's Altar level. Returns
/// whether an Altar was among them.
fn place_kept(w: &mut World, pid: PlayerId, island: u16, fort: &[crate::Kept], altar: u8) -> bool {
    let rules = w.rules.clone();
    let Some((ox, oy)) = w.islands.get(island as usize).map(|i| (i.x, i.y)) else { return false };
    let mut kept_altar = false;
    for k in fort {
        let Some(r) = rules.get(&k.type_name) else { continue };
        if r.temple || !(r.buildable() || r.priest_built()) || w.is_excluded(&r.name) || r.kind == Kind::Altar && kept_altar {
            continue;
        }
        let (x, y) = (ox + k.x as i32, oy + k.y as i32);
        let on_home = (y..y + r.foot_y).all(|cy| (x..x + r.foot_x).all(|cx| w.cell(cx, cy).is_some_and(|c| c.ground == crate::world::Ground::Island(island))));
        if !on_home {
            continue;
        }
        let Some(id) = w.spawn(&r.name, Some(pid), x, y) else { continue };
        let e = w.entities.get_mut(&id).unwrap();
        e.facing = k.facing & 7;
        e.upgrades = if r.kind == Kind::Altar { altar.clamp(1, 3) - 1 } else { k.upgrades.min(crate::world::MAX_UPGRADES as u8) };
        kept_altar |= r.kind == Kind::Altar;
    }
    kept_altar
}

/// An Upgraded Altar stays on its home island from battle to battle
/// (`help.english`, "How to Perform the Sacrifice"): the lowest free
/// place on the island.
fn place_upgraded_altar(w: &mut World, pid: PlayerId, land: &Cells, level: u8) {
    let rules = w.rules.clone();
    let Some(a) = rules.units.values().find(|u| u.kind == Kind::Altar) else { return };
    let (x0, y1) = (centre(land).0, land.iter().map(|c| c.1).max().unwrap_or(0) as f64);
    if let Some(at) = spot(w, land, a.foot_x, a.foot_y, (x0, y1)) {
        if let Some(id) = w.spawn(&a.name, Some(pid), at.0, at.1) {
            if let Some(e) = w.entities.get_mut(&id) {
                e.upgrades = level.clamp(1, 3) - 1;
            }
        }
    }
}

/// The nugget placer for geysers: `count` of them, each at
/// a random point of `rect` (left, top, right, bottom, inclusive; the
/// point's row drawn first) outside the `keep_out` boxes,
/// standing as the bottom-right of a three by three patch inside the
/// rect: of open sky, which becomes an islet under the geyser, or with
/// `ground`, of free island ground. A hundred misses in a row end the
/// run.
fn nuggets(w: &mut World, lcg: &mut Lcg, count: i32, rect: [i32; 4], keep_out: &[[i32; 4]], ground: bool) {
    let inside = |b: &[i32; 4], x: i32, y: i32| b[0] <= x && x <= b[2] && b[1] <= y && y <= b[3];
    let mut left = count;
    let mut tries = 100;
    while left > 0 {
        let y = rect[1] + lcg.range(rect[3] - rect[1]);
        let x = rect[0] + lcg.range(rect[2] - rect[0]);
        let ok = !keep_out.iter().any(|b| inside(b, x, y)) && inside(&rect, x - 2, y - 2) && if ground { w.place_geyser_on_ground(x - 2, y - 2) } else { w.place_geyser_at(x - 2, y - 2) };
        if ok {
            left -= 1;
            tries = 100;
        } else {
            tries -= 1;
            if tries == 0 {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Players 1 and 2 face each other north and south, 3 and 4 west and
    /// east, the rest in the corners.
    #[test]
    fn homes_lie_round_the_middle() {
        assert_eq!(home_chunk(PLAYER_DIRECTION[1]), (7, 11));
        assert_eq!(home_chunk(PLAYER_DIRECTION[2]), (7, 3));
        assert_eq!(home_chunk(PLAYER_DIRECTION[3]), (3, 7));
        assert_eq!(home_chunk(PLAYER_DIRECTION[4]), (11, 7));
        assert_eq!(home_chunk(PLAYER_DIRECTION[5]), (3, 3));
        assert_eq!(home_chunk(PLAYER_DIRECTION[6]), (11, 11));
        assert_eq!(home_chunk(PLAYER_DIRECTION[7]), (3, 11));
        assert_eq!(home_chunk(PLAYER_DIRECTION[8]), (11, 3));
    }

    /// Three geysers round each of two homes, then (12 - 2) x 2 = 20 over
    /// the battle, none of those within twelve cells of a home's bounds;
    /// half of those stand on the archipelago's ground, the rest and the
    /// homes' alone on fresh islets of their own.
    #[test]
    fn initial_geysers_follow_the_nugget_placer() {
        let rules = Arc::new(Rules::builtin());
        let w = MatchSetup::skirmish(5, 1, 1).build(rules.clone());
        let geysers: Vec<(i32, i32)> = w.entities.values().filter(|e| e.type_name == "geyser").map(|e| (e.x, e.y)).collect();
        assert_eq!(geysers.len(), 3 + 3 + 20);
        let homes: Vec<(i32, i32)> = (1..=2).map(|p| home_chunk(PLAYER_DIRECTION[p])).map(|(l, t)| (l * CHUNK, t * CHUNK)).collect();
        let near = |&(x, y): &(i32, i32), m: i32| homes.iter().any(|&(hx, hy)| x + 2 >= hx - 4 - m && x + 2 <= hx + 2 * CHUNK + 4 + m && y + 2 >= hy - 4 - m && y + 2 <= hy + 2 * CHUNK + 4 + m);
        assert_eq!(geysers.iter().filter(|g| near(g, 0)).count(), 6, "{geysers:?}");
        assert_eq!(geysers.iter().filter(|g| near(g, 12)).count(), 6, "the rest keep clear of the homes");
        // On ground already there, the geyser's island is bigger than its
        // 3x3 footprint.
        let on_land = |&(x, y): &(i32, i32)| {
            let Some(crate::Ground::Island(id)) = w.cell(x, y).map(|c| c.ground) else { return false };
            (0..w.height).flat_map(|cy| (0..w.width).map(move |cx| (cx, cy))).filter(|&(cx, cy)| w.cell(cx, cy).is_some_and(|c| c.ground == crate::Ground::Island(id))).count() > 9
        };
        assert_eq!(geysers.iter().filter(|g| on_land(g)).count(), 10, "the first half on ground");
        assert!(geysers.iter().filter(|g| near(g, 0)).all(|g| !on_land(g)));
        let again: Vec<(i32, i32)> = MatchSetup::skirmish(5, 1, 1).build(rules).entities.values().filter(|e| e.type_name == "geyser").map(|e| (e.x, e.y)).collect();
        assert_eq!(geysers, again);
    }

    /// A player's home seed gives the same island battle after battle.
    #[test]
    fn a_home_keeps_its_shape() {
        let rules = Arc::new(Rules::builtin());
        let home = |seed: u64| {
            let mut s = MatchSetup::skirmish(seed, 1, 1);
            s.players[0].home = 99;
            let w = s.build(rules.clone());
            let id = w.player(1).unwrap().home_island;
            let cells: Vec<(i32, i32)> = (0..w.height).flat_map(|y| (0..w.width).map(move |x| (x, y))).filter(|&(x, y)| w.cell(x, y).is_some_and(|c| c.ground == crate::Ground::Island(id))).collect();
            assert!(cells.len() > 400, "a home of {} cells", cells.len());
            cells
        };
        assert_eq!(home(1), home(2));
    }

    /// What stands on the home island when a battle ends stands there
    /// again in the next, where it stood, finished; what no longer fits
    /// is lost.
    #[test]
    fn a_home_keeps_its_buildings() {
        let rules = Arc::new(Rules::builtin());
        let mut s = MatchSetup::skirmish(5, 1, 1);
        s.players[0].home = 99;
        let mut w = s.build(rules.clone());
        let id = w.player(1).unwrap().home_island;
        let isl = w.islands[id as usize].clone();
        let free = |w: &World, fx: i32, fy: i32| {
            (isl.y..isl.y + isl.h)
                .flat_map(|y| (isl.x..isl.x + isl.w).map(move |x| (x, y)))
                .find(|&(x, y)| w.footprint_free(x, y, fx, fy) && (y..y + fy).all(|cy| (x..x + fx).all(|cx| w.cell(cx, cy).is_some_and(|c| c.ground == crate::Ground::Island(id)))))
                .unwrap()
        };
        let (cx, cy) = free(&w, 3, 3);
        let cannon = w.spawn("sunCannon", Some(1), cx, cy).unwrap();
        w.entities.get_mut(&cannon).unwrap().facing = 2;
        let (bx, by) = free(&w, 3, 3);
        w.spawn("sunBlocker", Some(1), bx, by).unwrap();
        let fort = w.fort_of(1);
        assert_eq!(fort.len(), 2, "{fort:?}");
        assert!(fort.iter().any(|k| k.type_name == "sunCannon" && (k.x as i32, k.y as i32) == (cx - isl.x, cy - isl.y) && k.facing == 2));
        // The next battle, from another seat.
        let mut s = MatchSetup::skirmish(6, 1, 1);
        s.players[0].home = 99;
        s.players[0].fort = fort.clone();
        s.players[0].fort.push(crate::Kept { type_name: "sunBlocker".into(), x: -50, y: 0, facing: 0, upgrades: 0 });
        let w2 = s.build(rules.clone());
        let mut again = w2.fort_of(1);
        again.retain(|k| fort.contains(k));
        assert_eq!(again, fort, "the off-island Stone Tower is lost");
        assert!(w2.entities.values().filter(|e| e.owner == Some(1) && e.type_name == "sunCannon").all(|e| e.complete()));
        // Without a fort seed, nothing is kept.
        let mut s = MatchSetup::skirmish(6, 1, 1);
        s.players[0].fort = fort;
        assert!(s.build(rules).fort_of(1).is_empty());
    }

    /// A fort keeps its one territory from battle to battle, whatever its
    /// player held when the battle ended: the original's battles only
    /// re-save the fort's own territory records (`FortData::updateTerritory`), and its one way to add an island is the mission
    /// editor's "Add Island" (edit mode only).
    #[test]
    fn a_fort_does_not_grow() {
        let rules = Arc::new(Rules::builtin());
        let home_cells = |w: &World| {
            let id = w.player(1).unwrap().home_island;
            w.cells.iter().filter(|c| c.ground == crate::Ground::Island(id)).count()
        };
        let mut s = MatchSetup::skirmish(5, 2, 1);
        s.players[0].home = 99;
        let mut w = s.build(rules.clone());
        let before = home_cells(&w);
        assert!(before > 0);
        // Player 1 ends the battle holding every other island too.
        let home = w.player(1).unwrap().home_island;
        let taken: Vec<usize> = (0..w.islands.len()).filter(|&i| i as u16 != home).collect();
        assert!(!taken.is_empty());
        for &i in &taken {
            w.islands[i].owner = Some(1);
        }
        let fort = w.fort_of(1);
        for seed in [6, 7] {
            let mut s = MatchSetup::skirmish(seed, 2, 1);
            s.players[0].home = 99;
            s.players[0].fort = fort.clone();
            let w2 = s.build(rules.clone());
            assert_eq!(home_cells(&w2), before, "the same one territory, seed {seed}");
        }
    }

    #[test]
    fn the_archipelago_covers_a_share_of_the_sky() {
        let homes = [(7, 11), (7, 3)];
        let owned = |x: i32, y: i32| homes.iter().any(|&(hx, hy)| (hx..hx + 2).contains(&x) && (hy..hy + 2).contains(&y));
        // A thousand misses in a row end the growth, so that some seeds
        // leave a few islands and the rest a sky a fifth to a quarter
        // ground, as the original's do.
        let shares: Vec<f64> = (1..=12).map(|s| archipelago(s, &owned, &homes).len() as f64 / 65536.0).collect();
        assert!(shares.iter().all(|&s| s < 0.40), "{shares:?}");
        assert!(shares.iter().any(|&s| s > 0.15), "{shares:?}");
        assert!(shares.iter().any(|&s| s < 0.02), "{shares:?}");
        let land = archipelago(1, &owned, &homes);
        assert!(land.iter().all(|&(x, y)| !owned(x / CHUNK, y / CHUNK)), "the homes' chunks are clear");
        // Islands, not dust: every cell has ground beside it.
        assert!(land.iter().all(|&(x, y)| [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|&(dx, dy)| land.contains(&(x + dx, y + dy)))));
        assert_eq!(land, archipelago(1, &owned, &homes), "the same seed, the same sky");
    }
}

#[cfg(test)]
mod picture {
    /// `NS_MAP_SEED=n cargo test -p ns_sim picture -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn picture() {
        let seed = std::env::var("NS_MAP_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
        let rules = std::sync::Arc::new(crate::Rules::builtin());
        let w = crate::MatchSetup::skirmish(seed, 1, 3).build(rules);
        let geysers: Vec<(i32, i32)> = w.entities.values().filter(|e| e.type_name == "geyser").map(|e| (e.x, e.y)).collect();
        for y in (0..w.height).step_by(4) {
            let row: String = (0..w.width)
                .step_by(2)
                .map(|x| {
                    if geysers.iter().any(|&(gx, gy)| (x..x + 2).contains(&gx) && (y..y + 4).contains(&gy)) {
                        return 'G';
                    }
                    match w.cell(x, y).map(|c| c.ground) {
                        Some(crate::Ground::Island(i)) => match w.islands[i as usize].home_of {
                            Some(p) => (b'0' + p) as char,
                            None => '#',
                        },
                        _ => '.',
                    }
                })
                .collect();
            println!("{row}");
        }
        println!("islands {} geysers {}", w.islands.len(), geysers.len());
    }
}
