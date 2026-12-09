//! Nimbians (`dude.type`, the original's `Dude.cpp`): the little people
//! who run out of a destroyed building and make for home. They are
//! scenery: nothing targets them and they hold no cell, so the battle
//! plays the same with or without them. They draw from a random stream
//! of their own and stay out of the checksum, as the original's own
//! `fastRandom` draws and client-side squids do.

use crate::rng::Rng;
use crate::rules::{TICK_HZ, UNIT};
use crate::world::{EntityId, Ground, PlayerId, World};

/// At most thirty at once (`dudeList`, a `StaticSidList` of 30; `dudeCreate`, makes none past it) ...
pub const DUDE_CAP: usize = 30;
/// ... and with more than twenty about, a building lets out half as
/// many (`populateOrFlee`; one becomes none).
pub const DUDE_CROWD: usize = 20;
/// Each runs out a tenth of a second after the one before
/// (`dudeFleeHome`).
pub const DUDE_STAGGER: u64 = TICK_HZ as u64 / 10;
/// A fleeing Nimbian that finds no way home looks again every two
/// seconds, five times, and then is gone; one on its way looks again in
/// ten (`DudeType::regularCall` task 0x5103).
pub const FLEE_RETRY: u64 = 2 * TICK_HZ as u64;
pub const FLEE_TRIES: u32 = 5;
pub const FLEE_RECHECK: u64 = 10 * TICK_HZ as u64;
/// An explosion within four cells sets a Nimbian alight
/// (`dudeSufferKaboom`); it runs home at twice its pace and
/// burns out five seconds and eleven fifths of a second later (task
/// 0x5107: gone once it has been looked at more than ten
/// times), unless it gets home first.
pub const KABOOM_REACH: i32 = 4;
pub const BURN_FIRST: u64 = 5 * TICK_HZ as u64;
pub const BURN_CALL: u64 = TICK_HZ as u64 / 5;
pub const BURN_CALLS: u32 = 10;
/// Its pace when the type is missing (`dude.type`: `speed = 1.5`).
const DEFAULT_SPEED: i64 = 3 * UNIT / 2 / TICK_HZ;

/// What a Nimbian is about (`DudeType` tasks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DudeTask {
    /// Making for the nearest home of its side (0x5103).
    Flee,
    /// On fire (0x5107).
    Burning,
    /// Something was put down where it stands (0x5106): gone in a
    /// moment.
    Stuck,
}

#[derive(Debug, Clone)]
pub struct Dude {
    pub id: u32,
    pub owner: Option<PlayerId>,
    /// Where it stands, in position units (cell `c` spans `c * UNIT` to
    /// `(c + 1) * UNIT`).
    pub x: i64,
    pub y: i64,
    /// The cells still to walk, next last.
    pub path: Vec<(i32, i32)>,
    /// The way it faces, 0 north, clockwise in eighths.
    pub facing: u8,
    pub task: DudeTask,
    /// When its task is next looked at, and how often it has been.
    pub call_at: u64,
    pub calls: u32,
    /// Ticks on the move so far (its walk cycle).
    pub walked: u64,
}

impl Dude {
    pub fn cell(&self) -> (i32, i32) {
        (self.x.div_euclid(UNIT) as i32, self.y.div_euclid(UNIT) as i32)
    }
    pub fn burning(&self) -> bool {
        self.task == DudeTask::Burning
    }
    pub fn moving(&self) -> bool {
        !self.path.is_empty()
    }
}

/// The search treats a Nimbian as nobody in particular: no entity has
/// this id.
const NOBODY: EntityId = EntityId::MAX;

impl World {
    /// The random stream Nimbians draw from.
    pub(crate) fn dude_rng_for(seed: u64) -> Rng {
        Rng::new(seed ^ 0x6475_6465_0000_0000)
    }

    fn dude_speed(&self) -> i64 {
        self.rules.get("dude").map(|r| r.speed).filter(|&s| s > 0).unwrap_or(DEFAULT_SPEED)
    }

    /// A building or unit destroyed by damage lets its Nimbians out
    /// (`DamageableType::notifyPostDestroy`, with the
    /// destroyed-by-damage bit 0x100000 that `MainSquid::takeDamage`
    /// sets): each at a random point of its footprint
    /// (`dudeFleeHome`: a tenth of a cell in from its edges).
    pub(crate) fn release_dudes(&mut self, type_name: &str, owner: Option<PlayerId>, x: i32, y: i32, foot_x: i32, foot_y: i32) {
        let Some(mut n) = self.rules.get(type_name).map(|r| r.dudes as usize) else { return };
        if self.dudes.len() > DUDE_CROWD {
            n /= 2;
        }
        for i in 0..n {
            if self.dudes.len() >= DUDE_CAP {
                break;
            }
            let span = |rng: &mut Rng, cells: i32| {
                let lo = UNIT / 10;
                let hi = (cells as i64 * UNIT - UNIT / 10).max(lo);
                lo + rng.below((hi - lo + 1) as u64) as i64
            };
            let dx = span(&mut self.dude_rng, foot_x);
            let dy = span(&mut self.dude_rng, foot_y);
            let id = self.dude_next;
            self.dude_next += 1;
            self.dudes.push(Dude {
                id,
                owner,
                x: (x + foot_x) as i64 * UNIT - dx,
                y: (y + foot_y) as i64 * UNIT - dy,
                path: Vec::new(),
                facing: 4,
                task: DudeTask::Flee,
                call_at: self.tick + i as u64 * DUDE_STAGGER,
                calls: 0,
                walked: 0,
            });
        }
    }

    /// The cell a walker heads for to reach `home` (`getTopCenter`, which `DudeType::walkTo` and the path search's
    /// rounding up turn into a cell): its middle column, in its top row
    /// for a geyser or an emplacement, else just above it.
    pub fn door_of(&self, home: EntityId) -> Option<(i32, i32)> {
        let h = self.entities.get(&home)?;
        let inside = self.rules.get(&h.type_name).is_some_and(|r| r.door_inside);
        Some((h.x + h.foot_x / 2, if inside { h.y } else { h.y - 1 }))
    }

    /// The nearest home of `owner` (`getNearestOwned` over `homeList`).
    fn nearest_home(&self, owner: Option<PlayerId>, x: i64, y: i64) -> Option<EntityId> {
        self.entities
            .values()
            .filter(|h| h.owner.is_some() && h.owner == owner && h.held_by.is_none())
            .filter(|h| self.rules.get(&h.type_name).is_some_and(|r| r.home))
            .min_by_key(|h| {
                let (cx, cy) = h.center();
                ((cx - x) * (cx - x) + (cy - y) * (cy - y), h.id)
            })
            .map(|h| h.id)
    }

    /// Sends Nimbian `k` to its nearest home's door; false when there is
    /// no home or no way there.
    fn dude_walk_home(&mut self, k: usize) -> bool {
        let d = &self.dudes[k];
        let Some(door) = self.nearest_home(d.owner, d.x, d.y).and_then(|h| self.door_of(h)) else { return false };
        if d.path.first() == Some(&door) {
            return true;
        }
        let (x, y) = d.cell();
        if !self.cell(door.0, door.1).is_some_and(|c| c.ground != Ground::Sky) {
            return false;
        }
        match self.search(NOBODY, x, y, &|cx, cy| (cx, cy) == door, false, None) {
            Some(p) if !p.is_empty() => {
                self.dudes[k].path = p;
                true
            }
            _ => false,
        }
    }

    /// An explosion at cell (x, y) (`makeKaboom`: a
    /// missile landing, a Spell striking a unit, a unit caught in a
    /// blast).
    pub fn kaboom(&mut self, x: i32, y: i32) {
        for k in 0..self.dudes.len() {
            let (cx, cy) = self.dudes[k].cell();
            if (cx - x).abs() > KABOOM_REACH || (cy - y).abs() > KABOOM_REACH || self.dudes[k].burning() {
                continue;
            }
            let d = &mut self.dudes[k];
            d.task = DudeTask::Burning;
            d.calls = 0;
            d.call_at = self.tick + BURN_FIRST;
            self.dude_walk_home(k);
        }
    }

    /// Nimbians walk, look about, and go.
    pub(crate) fn dudes_step(&mut self) {
        let speed = self.dude_speed();
        let mut gone: Vec<u32> = Vec::new();
        for k in 0..self.dudes.len() {
            let (x, y) = self.dudes[k].cell();
            // The ground went from under it: it falls.
            if !self.cell(x, y).is_some_and(|c| c.ground != Ground::Sky) {
                gone.push(self.dudes[k].id);
                continue;
            }
            // On its way.
            if let Some(&(nx, ny)) = self.dudes[k].path.last() {
                let pace = if self.dudes[k].burning() { 2 * speed } else { speed };
                let d = &mut self.dudes[k];
                let (tx, ty) = (nx as i64 * UNIT + UNIT / 2, ny as i64 * UNIT + UNIT / 2);
                let (dx, dy) = (tx - d.x, ty - d.y);
                if dx != 0 || dy != 0 {
                    d.facing = facing_of(dx, dy);
                }
                let dist = crate::world::isqrt(dx * dx + dy * dy);
                d.walked += 1;
                if dist <= pace {
                    d.x = tx;
                    d.y = ty;
                    d.path.pop();
                    // Home (`DudeType::notifyEndOfPath`).
                    if d.path.is_empty() {
                        gone.push(d.id);
                        continue;
                    }
                } else {
                    d.x += dx * pace / dist;
                    d.y += dy * pace / dist;
                }
            }
            if self.dudes[k].call_at > self.tick {
                continue;
            }
            // Its task's turn (`DudeType::regularCall`).
            if self.dudes[k].task != DudeTask::Stuck && !self.walkable(x, y, NOBODY) {
                let d = &mut self.dudes[k];
                d.task = DudeTask::Stuck;
                d.path.clear();
                d.calls = 0;
            }
            let calls = self.dudes[k].calls;
            self.dudes[k].calls += 1;
            let next = match self.dudes[k].task {
                DudeTask::Flee => {
                    if self.dudes[k].moving() && calls > 0 {
                        FLEE_RECHECK
                    } else if calls >= FLEE_TRIES {
                        gone.push(self.dudes[k].id);
                        continue;
                    } else if self.dude_walk_home(k) {
                        FLEE_RECHECK
                    } else {
                        FLEE_RETRY
                    }
                }
                DudeTask::Burning => {
                    if calls > BURN_CALLS {
                        gone.push(self.dudes[k].id);
                        continue;
                    }
                    if !self.dudes[k].moving() {
                        // Nowhere to run (no mana producers in a battle):
                        // it flees as any other.
                        let d = &mut self.dudes[k];
                        d.task = DudeTask::Flee;
                        d.calls = 0;
                        0
                    } else {
                        BURN_CALL
                    }
                }
                DudeTask::Stuck => {
                    if calls > BURN_CALLS {
                        gone.push(self.dudes[k].id);
                        continue;
                    }
                    BURN_CALL
                }
            };
            self.dudes[k].call_at = self.tick + next.max(1);
        }
        if !gone.is_empty() {
            self.dudes.retain(|d| !gone.contains(&d.id));
        }
    }
}

/// The eighth of the compass a step points to, 0 north, clockwise.
fn facing_of(dx: i64, dy: i64) -> u8 {
    // Compass bearing in eighths, rounded.
    let (ax, ay) = (dx.abs(), dy.abs());
    let diag = ax * 5 > ay * 2 && ay * 5 > ax * 2;
    match (dx.signum(), dy.signum(), diag) {
        (1, -1, true) => 1,
        (1, 1, true) => 3,
        (-1, 1, true) => 5,
        (-1, -1, true) => 7,
        _ if ay >= ax => {
            if dy < 0 {
                0
            } else {
                4
            }
        }
        _ => {
            if dx > 0 {
                2
            } else {
                6
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::facing_of;

    #[test]
    fn facings_go_round_the_compass() {
        assert_eq!(facing_of(0, -5), 0);
        assert_eq!(facing_of(5, -5), 1);
        assert_eq!(facing_of(5, 0), 2);
        assert_eq!(facing_of(5, 5), 3);
        assert_eq!(facing_of(0, 5), 4);
        assert_eq!(facing_of(-5, 5), 5);
        assert_eq!(facing_of(-5, 0), 6);
        assert_eq!(facing_of(-5, -5), 7);
        assert_eq!(facing_of(10, -1), 2);
    }
}
