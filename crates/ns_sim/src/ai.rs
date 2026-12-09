//! Computer opponents. The AI runs inside the deterministic tick (every peer
//! computes the same moves), so it only reads the world.
//!
//! Computer players are the original's `Brain`, ported in
//! [`crate::brain`]; [`think`] runs it. [`advise`] is the port's own
//! autopilot for human seats (the original has none): it extends bridges
//! towards the nearest enemy temple, carries Energy forward with
//! Generators, and plants the strongest affordable weapon on the front
//! closest to the enemy.

use crate::rules::{theme_letter, Kind, UnitRules, UNIT};
use crate::TICK_HZ;
use crate::world::{Command, CommandKind, Entity, Ground, Job, PlayerId, World};
use ns_formats::mission::AiParams;

/// The player's `AiParameters`; the defaults for a human on autopilot.
fn params(w: &World, me: PlayerId) -> AiParams {
    w.player(me).and_then(|p| p.ai.as_ref()).map(|a| a.params.clone()).unwrap_or_default()
}

/// Whether the player's Brain has ability `name` (`AiParameters` bits).
fn can(w: &World, me: PlayerId, name: &str) -> bool {
    w.player(me).and_then(|p| p.ai.as_ref()).is_none_or(|a| a.params.can(name))
}

/// The moves the computer would make for `id` right now. Used by the
/// in-tick AI and, outside the tick, as an autopilot for human seats whose
/// commands then travel through the network like any other input.
pub fn advise(w: &World, id: PlayerId) -> Vec<Command> {
    let mut out = Vec::new();
    if let Some(target) = enemy_focus(w, id) {
        let frontier = frontier(w, id, target);
        // One placement a think: a drop and a Workshop could want the
        // same cells, and a new bridge can turn the end a unit was to
        // hang from into a side. Bridges and drops take turns.
        // `BUILD_BRIDGES` (`Brain::manageBridges`).
        let bridge = if can(w, id, "BUILD_BRIDGES") { best_bridge(w, id, target, &frontier) } else { None };
        let drop = best_drop(w, id, target, &frontier).or_else(|| best_order(w, id));
        let bridge_turn = (w.tick / TICK_HZ as u64) % 2 == 0;
        // On a bridge turn with every piece still cracked, it waits for
        // one to ripen rather than spend on a drop.
        let ripening = bridge.is_none()
            && w.pieces(id).iter().enumerate().any(|(slot, p)| p.is_some() && !w.piece_solid(id, slot));
        match (bridge, drop) {
            (Some(b), Some(_)) if bridge_turn => out.push(b),
            (None, Some(_)) if bridge_turn && ripening => {}
            (_, Some(d)) => out.push(d),
            (Some(b), None) => out.push(b),
            (None, None) => {}
        }
    }
    out.extend(spells(w, id));
    out.extend(harvest(w, id));
    out.extend(sacrifice(w, id));
    out
}

/// Spells: a transport with an offensive Spell casts it once three enemy
/// units (or an enemy Priest) are in its reach and there is Storm Power
/// to spare; a transport without one goes to read an Obelisk standing
/// on or next to the own ground.
fn spells(w: &World, me: PlayerId) -> Option<Command> {
    let power = w.player(me)?.storm_power;
    for e in walkers(w, me).filter(|e| !is_priest(w, e) && e.casting <= 0) {
        let Some(sp) = e.spell.as_deref().and_then(|s| w.rules.get(s)) else { continue };
        let offensive = sp.name.to_ascii_lowercase().starts_with("bombexplode") || sp.name.eq_ignore_ascii_case("bombSpecialOne");
        if !offensive || power < sp.cost + 200 || w.can_cast(me, e.id).is_err() {
            continue;
        }
        let (cx, cy) = e.center();
        let reach = sp.range.max(UNIT / 2);
        let near = |t: &Entity| {
            let (tx, ty) = t.center();
            (tx - cx).pow(2) + (ty - cy).pow(2) < reach * reach
        };
        let mine_near = w.entities.values().filter(|t| t.id != e.id && t.owner == Some(me) && near(t)).count();
        let theirs: Vec<&Entity> = w.entities.values().filter(|t| t.owner.is_some_and(|o| w.is_enemy(me, o)) && near(t)).collect();
        if mine_near == 0 && (theirs.len() >= 3 || theirs.iter().any(|t| is_priest(w, t))) {
            return Some(Command { player: me, kind: CommandKind::Cast { entity: e.id } });
        }
    }
    // One reader at a time.
    if walkers(w, me).any(|e| matches!(e.job, Job::Read(_))) {
        return None;
    }
    let obelisk = w.entities.values().find(|o| {
        w.rules.get(&o.type_name).is_some_and(|r| r.kind == Kind::Obelisk)
            && crate::world::DIRS.iter().any(|&(dx, dy)| w.cell_owner(o.x + dx, o.y + dy) == Some(me))
    })?;
    let reader = walkers(w, me).filter(|e| !is_priest(w, e) && e.spell.is_none() && e.cargo == 0 && e.rider.is_none()).min_by_key(|e| dist2((e.x, e.y), (obelisk.x, obelisk.y)))?;
    Some(Command { player: me, kind: CommandKind::Order { entity: reader.id, x: obelisk.x, y: obelisk.y } })
}

/// An immobilized enemy Priest out of the enemy guns' reach.
fn prey(w: &World, me: PlayerId) -> Option<&Entity> {
    w.entities.values().find(|p| {
        p.stunned && p.held_by.is_none() && is_priest(w, p) && p.owner.is_some_and(|o| w.is_enemy(me, o)) && !under_fire(w, me, p.center())
    })
}

/// Saving up for an Altar to sacrifice an immobilized enemy Priest in.
fn saving_for_altar(w: &World, me: PlayerId) -> bool {
    can(w, me, "SACRIFICE_ENEMY_PRIEST")
        && can(w, me, "BUILD_DAIS")
        && prey(w, me).is_some() && !w.entities.values().any(|a| a.owner == Some(me) && w.rules.get(&a.type_name).is_some_and(|r| r.kind == Kind::Altar))
}

/// Own walkers free to take orders.
fn walkers<'a>(w: &'a World, me: PlayerId) -> impl Iterator<Item = &'a Entity> + 'a {
    w.entities
        .values()
        .filter(move |e| e.owner == Some(me) && !e.stunned && e.held_by.is_none() && w.rules.get(&e.type_name).is_some_and(|r| r.walker))
}

fn is_priest(w: &World, e: &Entity) -> bool {
    w.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Priest)
}

/// The original's road to victory: a transport carries an immobilized
/// enemy Priest to an Altar, where the own Priest sacrifices him. The
/// Priest raises an Altar once there is Storm Power to spare.
fn sacrifice(w: &World, me: PlayerId) -> Option<Command> {
    let order = |e: &Entity, (x, y): (i32, i32)| Some(Command { player: me, kind: CommandKind::Order { entity: e.id, x, y } });
    let altars: Vec<&Entity> = w.entities.values().filter(|a| w.is_altar_of(me, a)).collect();
    // A captive in an Altar: the Priest goes to chant there (see
    // `World::chant_cell`).
    if let Some(a) = altars.iter().find(|a| w.entities.values().any(|c| c.held_by == Some(a.id))) {
        let priest = walkers(w, me).find(|e| is_priest(w, e))?;
        if !matches!(priest.job, Job::Attend(t) if t == a.id) && (w.chant_cell(a.id).is_some() || !w.priest_beside(me, a.id)) {
            return order(priest, (a.x, a.y));
        }
        return None;
    }
    // `SACRIFICE_ENEMY_PRIEST` (`Brain::managePriest`) and
    // `CAPTURE_ENEMY_PRIEST` (`Brain::manageCarriers`).
    let sacrifices = can(w, me, "SACRIFICE_ENEMY_PRIEST");
    if !sacrifices {
        return None;
    }
    // A transport with a captive takes him to the Altar.
    if let (Some(t), Some(a)) = (walkers(w, me).find(|e| e.rider.is_some() && e.job == Job::Idle && !e.moving()), altars.first()) {
        return order(t, (a.x, a.y));
    }
    // An immobilized enemy Priest within reach: carry him off.
    if !altars.is_empty() && can(w, me, "CAPTURE_ENEMY_PRIEST") {
        let busy = walkers(w, me).any(|e| matches!(e.job, Job::Capture(_)) || e.rider.is_some());
        let prey = prey(w, me);
        if let (false, Some(p)) = (busy, prey) {
            let t = walkers(w, me).filter(|e| !is_priest(w, e) && e.cargo == 0).min_by_key(|e| (dist2((e.x, e.y), (p.x, p.y)), e.id));
            if let Some(t) = t {
                return order(t, (p.x, p.y));
            }
        }
    }
    // No Altar yet: the Priest raises one when it can be spared
    // (`BUILD_DAIS`, `Brain::getNextBuildingType`).
    if !can(w, me, "BUILD_DAIS") {
        return None;
    }
    let p = w.player(me)?;
    let r = w.rules.units.values().filter(|r| r.kind == Kind::Altar && r.priest_built() && !w.is_excluded(&r.name)).min_by_key(|r| (r.cost, r.name.clone()))?;
    let raising = w.entities.values().any(|e| e.owner == Some(me) && !e.complete() && w.rules.get(&e.type_name).is_some_and(|t| t.kind == Kind::Altar));
    let spare = if prey(w, me).is_some() { 0 } else { 1500 };
    if !altars.is_empty() || raising || p.storm_power < r.cost + spare {
        return None;
    }
    raise_near_home(w, me, r)
}

/// Sends idle walkers (the priest, ground transports) to the nearest
/// geyser touching this player's ground, and home with any crystal in
/// hand.
fn harvest(w: &World, me: PlayerId) -> Option<Command> {
    // The Priest, should his geyser or his cell come under fire, goes to
    // the safest side of home: losing him loses the battle. Transports
    // are cheap and keep at it.
    let home = w.entities.values().find(|t| w.takes_crystals(me, t));
    for e in walkers(w, me).filter(|e| e.rider.is_none() && is_priest(w, e)) {
        let Some(home) = home else { break };
        let at = match e.job {
            Job::Harvest(g) => w.entities.get(&g).map(|g| g.center()),
            Job::Idle if !e.moving() => Some(e.center()),
            _ => None,
        };
        if !at.is_some_and(|p| under_fire(w, me, p)) {
            continue;
        }
        if e.cargo > 0 {
            return Some(Command { player: me, kind: CommandKind::Order { entity: e.id, x: home.x, y: home.y } });
        }
        let danger = |x: i32, y: i32| -> i64 {
            w.entities
                .values()
                .filter(|t| t.owner.is_some_and(|o| w.is_enemy(me, o)) && w.rules.get(&t.type_name).is_some_and(|r| r.is_weapon()))
                .map(|t| {
                    let (tx, ty) = t.center();
                    -((tx - x as i64 * UNIT).pow(2) + (ty - y as i64 * UNIT).pow(2))
                })
                .max()
                .unwrap_or(i64::MIN)
        };
        let spot = (home.y - 1..=home.y + home.foot_y)
            .flat_map(|y| (home.x - 1..=home.x + home.foot_x).map(move |x| (x, y)))
            .filter(|&(x, y)| w.walkable(x, y, e.id) && w.entity_at(x, y).is_none_or(|o| o == e.id))
            .min_by_key(|&(x, y)| (danger(x, y), x, y));
        if let Some(spot) = spot.filter(|&s| s != (e.x, e.y) && danger(s.0, s.1) < danger(e.x, e.y)) {
            return Some(Command { player: me, kind: CommandKind::Order { entity: e.id, x: spot.0, y: spot.1 } });
        }
    }
    // Transports harvest; the Priest only while there are none, and only
    // out of the enemy guns' reach. `COLLECT_STORM_POWER` off, none goes
    // out for crystals; `USE_PRIEST_TO_COLLECT` off, the Priest never
    // does; `STOP_COLLECTING_FROM_DANGEROUS_GEYSERS` keeps transports off
    // geysers under fire too (`Brain::reportSid`).
    let collect = can(w, me, "COLLECT_STORM_POWER");
    let priest_collects = can(w, me, "USE_PRIEST_TO_COLLECT");
    let careful = can(w, me, "STOP_COLLECTING_FROM_DANGEROUS_GEYSERS");
    let transports = walkers(w, me).any(|e| !is_priest(w, e));
    // Idle, or stuck with no way to its geyser (`cooldown`: it found none).
    let stuck = |e: &Entity| matches!(e.job, Job::Harvest(_)) && !e.moving() && e.cooldown > 0 && e.cargo == 0;
    for walker in walkers(w, me).filter(|e| (e.job == Job::Idle || stuck(e)) && !e.moving() && e.rider.is_none()) {
        let priest = is_priest(w, walker);
        if walker.cargo == 0 && (!collect || (priest && (transports || !priest_collects))) {
            continue;
        }
        let target = if walker.cargo > 0 {
            home.map(|t| (t.x, t.y))
        } else {
            let mut geysers: Vec<(i32, i32, i32, u32)> = w
                .entities
                .values()
                .filter(|g| w.rules.get(&g.type_name).is_some_and(|r| r.kind == Kind::Geyser))
                .filter(|g| w.geyser_owner(g) == Some(me) && w.geyser_left(g.id) > 0 && !((priest || careful) && under_fire(w, me, g.center())))
                .filter(|g| walker.job != Job::Harvest(g.id))
                .map(|g| (dist2((g.x, g.y), (walker.x, walker.y)), g.x, g.y, g.id))
                .collect();
            geysers.sort();
            geysers.iter().take(4).find(|g| w.can_reach(walker.id, g.3)).map(|g| (g.1, g.2)).or_else(|| {
                // Nowhere else to go: a stuck walker steps out of the way,
                // lest it wall in a loaded one at the geyser.
                let Job::Harvest(g) = walker.job else { return None };
                let (gx, gy) = w.entities.get(&g)?.center();
                (-3..=3)
                    .flat_map(|dy| (-3..=3).map(move |dx| (walker.x + dx, walker.y + dy)))
                    .filter(|&(x, y)| w.walkable(x, y, walker.id) && w.walker_at(x, y).is_none() && w.entity_at(x, y).is_none())
                    .max_by_key(|&(x, y)| ((x as i64 * UNIT - gx).pow(2) + (y as i64 * UNIT - gy).pow(2), -dist2((x, y), (walker.x, walker.y)), -y, -x))
            })
        };
        if let Some((x, y)) = target {
            return Some(Command { player: me, kind: CommandKind::Order { entity: walker.id, x, y } });
        }
    }
    None
}

/// The computer players' turn, every tick: the shots their buildings
/// took (`brainReportDamage`), then `runAi` (see [`crate::brain`]).
pub fn think(w: &mut World) -> Vec<Command> {
    let mut out = Vec::new();
    for (owner, by) in std::mem::take(&mut w.ai_reports) {
        if let Some(ai) = w.players.iter_mut().find(|p| p.id == owner).and_then(|p| p.ai.as_mut()) {
            let params = ai.params.clone();
            ai.brain.report_damage(&params, by);
        }
    }
    let ids: Vec<PlayerId> = w.players.iter().filter(|p| p.alive && p.ai.is_some()).map(|p| p.id).collect();
    for id in ids {
        let mut brain = std::mem::take(&mut w.players.iter_mut().find(|p| p.id == id).unwrap().ai.as_mut().unwrap().brain);
        out.extend(crate::brain::run(w, id, &mut brain));
        w.players.iter_mut().find(|p| p.id == id).unwrap().ai.as_mut().unwrap().brain = brain;
        out.extend(reward(w, id));
    }
    out
}

/// A computer player's reward for a Sacrifice: the next Rank when it
/// knows everything, else an Altar Upgrade, else the highest Knowledge on
/// offer, else Storm Power.
fn reward(w: &World, me: PlayerId) -> Option<Command> {
    (w.player(me)?.rewards > 0).then_some(())?;
    let tech = if w.all_known(me) {
        crate::world::REWARD_RANK.to_string()
    } else if w.can_upgrade_altar(me) {
        crate::world::REWARD_ALTAR.to_string()
    } else {
        let c = w.knowledge_choices(me);
        c.iter().max_by_key(|n| w.rules.get(n).map_or(0, |r| r.level)).cloned().unwrap_or_default()
    };
    Some(Command { player: me, kind: CommandKind::Reward { tech } })
}

/// Centre of the nearest enemy temple or priest, in cells.
fn enemy_focus(w: &World, me: PlayerId) -> Option<(i32, i32)> {
    let home = w.islands.get(w.player(me)?.home_island as usize)?;
    let (hx, hy) = (home.x + home.w / 2, home.y + home.h / 2);
    w.entities
        .values()
        .filter(|e| {
            e.owner.is_some_and(|o| w.is_enemy(me, o))
                && w.rules.get(&e.type_name).is_some_and(|r| matches!(r.kind, Kind::Altar | Kind::Priest))
        })
        .map(|e| (e.x + e.foot_x / 2, e.y + e.foot_y / 2))
        .min_by_key(|&(x, y)| ((x - hx).pow(2) + (y - hy).pow(2), x, y))
}

/// A point some enemy weapon reaches, with a few cells to spare: the
/// priest's loss is the battle's.
fn under_fire(w: &World, me: PlayerId, (x, y): (i64, i64)) -> bool {
    w.entities.values().any(|e| {
        e.owner.is_some_and(|o| w.is_enemy(me, o))
            && w.rules.get(&e.type_name).is_some_and(|r| r.is_weapon() && {
                let (ex, ey) = e.center();
                let reach = r.range + 4 * UNIT;
                (ex - x).pow(2) + (ey - y).pow(2) <= reach * reach
            })
    })
}

fn dist2(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)
}

/// Own cells next to open sky, nearest to the target first; only those
/// still joined to the home, where a bridge may be laid.
fn frontier(w: &World, me: PlayerId, target: (i32, i32)) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    for y in 0..w.height {
        for x in 0..w.width {
            if w.cell_owner(x, y) != Some(me) || !w.linked_home(me, x, y) {
                continue;
            }
            let open = [(0, -1), (1, 0), (0, 1), (-1, 0)]
                .iter()
                .any(|(dx, dy)| w.cell(x + dx, y + dy).is_some_and(|c| c.ground == Ground::Sky));
            if open {
                v.push((x, y));
            }
        }
    }
    v.sort_by_key(|&c| (dist2(c, target), c.0, c.1));
    v.truncate(24);
    v
}

fn best_bridge(w: &World, me: PlayerId, target: (i32, i32), frontier: &[(i32, i32)]) -> Option<Command> {
    // Unclaimed geyser islands are worth detouring for until it holds
    // `GeyserAttachments` of them (`Brain::attachToGeyser`).
    let a = params(w, me);
    let is_geyser = |e: &&Entity| w.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Geyser);
    let attached = w.entities.values().filter(is_geyser).filter(|e| w.geyser_owner(e) == Some(me)).count();
    let geysers: Vec<(i32, i32)> = if attached < a.geyser_attachments as usize {
        w.entities.values().filter(is_geyser).filter(|e| w.geyser_owner(e).is_none()).map(|e| (e.x + 1, e.y + 1)).collect()
    } else {
        Vec::new()
    };
    let attach = can(w, me, "ATTACH_TO_ENEMY_ISLAND");
    if !attach && geysers.is_empty() {
        return None;
    }
    let mut best: Option<(i32, i32, i32, u8, u8)> = None;
    // It holds at most `MaxInHand` pieces.
    for slot in 0..w.pieces(me).len().min(a.max_in_hand as usize) {
        // A cracked piece lays cracked bridge, which Transports shun.
        if !w.piece_solid(me, slot) {
            continue;
        }
        for &(fx, fy) in frontier.iter().take(10) {
            for rot in 0..4u8 {
                for oy in -4..=1 {
                    for ox in -4..=1 {
                        let (x, y) = (fx + ox, fy + oy);
                        if w.can_bridge(me, slot, x, y, rot).is_err() {
                            continue;
                        }
                        let cells = w.bridge_cells(me, slot, x, y, rot);
                        // Without `ATTACH_TO_ENEMY_ISLAND` the enemy island
                        // draws no bridge (`Brain::attachedToEnemy` says it is
                        // joined already): only geysers do.
                        let mut near = if attach { cells.iter().map(|&c| dist2(c, target)).min().unwrap_or(i32::MAX) } else { i32::MAX };
                        if let Some(g) = cells.iter().flat_map(|&c| geysers.iter().map(move |&g| dist2(c, g))).min() {
                            near = near.min(g * 2);
                        }
                        // Open ends crumble (the bridge scan): a piece that
                        // leaves fewer of them is worth a few cells of way.
                        let score = near.isqrt() * 2 + w.bridge_fit(me, slot, x, y, rot) * 6;
                        let key = (score, x, y, rot, slot as u8);
                        if best.is_none_or(|b| key < b) {
                            best = Some(key);
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, x, y, rotation, slot)| Command { player: me, kind: CommandKind::Bridge { slot, x, y, rotation } })
}

fn allowed<'a>(w: &'a World, me: PlayerId) -> Vec<&'a UnitRules> {
    let p = w.player(me).unwrap();
    w.rules
        .buildable()
        .filter(|r| p.tech.is_empty() || p.tech.iter().any(|t| t.eq_ignore_ascii_case(&r.name)))
        .collect()
}

/// A weapon's worth: reach times strength; an Aerial Attack Base's one
/// frail attacker counts for a third.
fn worth(r: &UnitRules) -> i64 {
    let v = r.range / UNIT * r.damage_per_tick;
    if r.kind == Kind::Aviary { v / 3 } else { v }
}

/// Knowledge worth having in the Production Window, best first: the
/// cheapest Generator, the strongest weapons, the cheapest transport.
fn wanted<'a>(w: &'a World, me: PlayerId) -> Vec<&'a UnitRules> {
    let options: Vec<&UnitRules> = allowed(w, me).into_iter().filter(|r| !w.is_excluded(&r.name) && !r.name.eq_ignore_ascii_case("sunWalker")).collect();
    let mut v: Vec<&UnitRules> = Vec::new();
    v.extend(options.iter().filter(|r| r.kind == Kind::Battery).min_by_key(|r| (r.cost, r.name.clone())));
    let mut weapons: Vec<&UnitRules> = options.iter().copied().filter(|r| r.is_weapon()).collect();
    weapons.sort_by_key(|r| (std::cmp::Reverse(worth(r)), r.name.clone()));
    v.extend(weapons);
    v.extend(options.iter().filter(|r| r.transport() && !r.flies).min_by_key(|r| (r.cost, r.name.clone())));
    // A blocker to put up when its buildings come under fire.
    if can(w, me, "BUILD_BLOCKERS_WHEN_BUILDINGS_HARMED") {
        v.extend(options.iter().filter(|r| r.kind == Kind::Blocker).min_by_key(|r| (r.cost, r.name.clone())));
    }
    v
}

/// Puts Knowledge into production, or has the Priest raise a Workshop
/// for it when none can take it.
fn best_order(w: &World, me: PlayerId) -> Option<Command> {
    if saving_for_altar(w, me) {
        return None;
    }
    let window = w.production_window(me);
    let has = |n: &str| window.iter().any(|s| s.eq_ignore_ascii_case(n));
    let want: Vec<&UnitRules> = wanted(w, me).into_iter().filter(|r| !has(&r.name)).collect();
    for r in &want {
        if w.can_produce(me, &r.name).is_ok() {
            return Some(Command { player: me, kind: CommandKind::Produce { type_name: r.name.clone() } });
        }
    }
    // A Workshop for the best Knowledge no Workshop can take, while the
    // window is short of things to build.
    let first = want.first()?;
    let p = w.player(me)?;
    let workshops = w.entities.values().filter(|e| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.workshop)).count();
    let building = w.entities.values().any(|e| e.owner == Some(me) && !e.complete() && w.rules.get(&e.type_name).is_some_and(|r| r.priest_built()));
    if building || workshops >= 3 || window.len() >= 5 {
        return None;
    }
    let letter = theme_letter(first.theme);
    let r = w
        .rules
        .units
        .values()
        .filter(|r| r.workshop && r.priest_built() && theme_letter(r.theme) == letter && !w.is_excluded(&r.name))
        .min_by_key(|r| (r.cost, r.name.clone()))?;
    if p.storm_power < r.cost + 400 {
        return None;
    }
    raise_near_home(w, me, r)
}

/// The Priest raises `r` as near the middle of home as it fits.
fn raise_near_home(w: &World, me: PlayerId, r: &UnitRules) -> Option<Command> {
    let p = w.player(me)?;
    walkers(w, me).find(|e| is_priest(w, e) && e.job == Job::Idle)?;
    let home = w.islands.get(p.home_island as usize)?;
    let (hx, hy) = (home.x + home.w / 2, home.y + home.h / 2);
    let spot = (hy - 16..hy + 16)
        .flat_map(|y| (hx - 16..hx + 16).map(move |x| (x, y)))
        .filter(|&(x, y)| w.can_place(me, r, x, y).is_ok())
        .min_by_key(|&(x, y)| (dist2((x + r.foot_x / 2, y + r.foot_y / 2), (hx, hy)), x, y))?;
    Some(Command { player: me, kind: CommandKind::Raise { type_name: r.name.clone(), x: spot.0, y: spot.1 } })
}

/// Own cells where `mana` can be had, nearest to `target` first.
fn energy_spots(w: &World, me: PlayerId, mana: &str, target: (i32, i32)) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    for y in 0..w.height {
        for x in 0..w.width {
            if w.cell_owner(x, y) == Some(me) && w.energy_at(me, mana, x as i64 * UNIT + UNIT / 2, y as i64 * UNIT + UNIT / 2, 1).is_some() {
                v.push((x, y));
            }
        }
    }
    v.sort_by_key(|&c| (dist2(c, target), c.0, c.1));
    v
}

/// Lays an item of the Production Window down: `Collectors` transports
/// to carry crystals, a Generator to carry Energy toward the front when it
/// falls short of it, otherwise the strongest weapon it can afford as
/// near the front as Energy reaches.
fn best_drop(w: &World, me: PlayerId, target: (i32, i32), frontier: &[(i32, i32)]) -> Option<Command> {
    let p = w.player(me)?;
    let window: Vec<&UnitRules> = w
        .production_window(me)
        .iter()
        .filter_map(|n| w.rules.get(n))
        .filter(|r| w.refresh_left(me, &r.name) == 0 && r.cost <= p.storm_power)
        .collect();
    let spare = if saving_for_altar(w, me) { 0 } else { p.storm_power };
    let have = w.entities.values().filter(|e| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.transport())).count();
    let front = *frontier.first()?;
    // How far the reach of Energy falls short of the front.
    let reach = energy_spots(w, me, "s", target);
    let short = reach.first().is_none_or(|&c| dist2(c, front) > 36);
    let building = w.entities.values().any(|e| e.owner == Some(me) && !e.complete() && w.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Battery));
    // Collectors only once a geyser with crystals is joined to the ground.
    let own_geysers: Vec<(i32, i32)> = w
        .entities
        .values()
        .filter(|g| w.rules.get(&g.type_name).is_some_and(|r| r.kind == Kind::Geyser) && w.geyser_owner(g) == Some(me) && w.geyser_left(g.id) > 0)
        .map(|g| (g.x + g.foot_x / 2, g.y + g.foot_y / 2))
        .collect();
    let collectors = if can(w, me, "COLLECT_STORM_POWER") { params(w, me).collectors as usize } else { 0 };
    let transport = if have < collectors && !own_geysers.is_empty() {
        window.iter().filter(|r| r.transport() && !r.flies && r.cost <= spare / 4).min_by_key(|r| (r.cost, r.name.clone()))
    } else {
        None
    };
    let choice = transport.or_else(|| {
        if short {
            // Kept back: the cheapest weapon to stand at the Energy it carries.
            let weapon = w.production_window(me).iter().filter_map(|n| w.rules.get(n)).filter(|r| r.is_weapon()).map(|r| r.cost).min().unwrap_or(0);
            window
                .iter()
                .filter(|r| r.kind == Kind::Battery && r.cost + weapon <= spare && !building)
                .min_by_key(|r| (r.cost, r.name.clone()))
        } else {
            window
                .iter()
                .filter(|r| r.is_weapon() && r.cost <= spare)
                .filter(|r| energy_spots(w, me, &r.mana, target).first().is_some_and(|&c| dist2(c, front) <= 36))
                .max_by_key(|r| (worth(r), std::cmp::Reverse(r.name.clone())))
        }
    })?;
    // Transports go behind the lines; weapons and Generators as far
    // forward as Energy reaches.
    // Units go on islands or off the ends of bridges: only spots there.
    let solid = |x: i32, y: i32| w.cell(x, y).is_some_and(|c| c.ground != Ground::Sky);
    let holds = |&(x, y): &(i32, i32)| match w.cell(x, y).map(|c| c.ground) {
        Some(Ground::Bridge(_)) => crate::world::DIRS.iter().filter(|&&(dx, dy)| solid(x + dx, y + dy)).count() <= 1,
        Some(_) => true,
        None => false,
    };
    let mut spots: Vec<(i32, i32)> = energy_spots(w, me, &choice.mana, target).into_iter().filter(holds).collect();
    if choice.transport() {
        // A collector by an own geyser (`Brain::makeCollector`).
        spots.sort_by_key(|&c| own_geysers.iter().map(|&g| dist2(c, g)).min());
    }
    for &(fx, fy) in spots.iter().take(48) {
        // Of the places over the spot, a transport takes the first; the
        // rest the one whose middle is nearest the enemy.
        let fits = (-choice.foot_y..=1)
            .flat_map(|oy| (-choice.foot_x..=1).map(move |ox| (fx + ox, fy + oy)))
            .filter(|&(x, y)| w.can_build(me, &choice.name, x, y).is_ok());
        let best = if choice.transport() {
            fits.into_iter().next()
        } else {
            fits.min_by_key(|&(x, y)| (dist2((x + choice.foot_x / 2, y + choice.foot_y / 2), target), y, x))
        };
        if let Some((x, y)) = best {
            return Some(Command {
                player: me,
                // Aimed units face the enemy.
                kind: CommandKind::Build {
                    type_name: choice.name.clone(),
                    x,
                    y,
                    facing: crate::world::side_of((target.0 - x) as i64, (target.1 - y) as i64),
                },
            });
        }
    }
    None
}

