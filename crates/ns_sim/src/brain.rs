//! The computer player: a port of the original's `Brain` (`ai.cpp`), as
//! the demo build (whose `Brain` is the retail one, down to its trace
//! strings) names it.
//!
//! `runAi` runs every frame for every computer player:
//! it takes a fresh look at the board (`initTransientVars`),
//! picks a mode, and runs the managers in the original's order:
//! `makeCollector`, `manageFactories`, `manageDrySpotList`,
//! `managePriest`, `manageAttack`, `manageBridges`, `manageCarriers`.
//! Placements go through `act`: the next waits
//! `TimeBetweenMoves` (and a bridge to a spot, a second more); walker
//! orders go out at once (`actInstantly`).
//!
//! What the port does its own way, because its world is its own: the
//! original's `BridgePlacer` (the piece search behind `guideBridge`)
//! is the port's search for the piece that brings its land nearest the
//! goal; `reportSid` and `reportGeyserSid`, which the original calls as
//! things come and go, are a comparison with the last frame's look;
//! and where the original walks the Priest to a building site and then
//! lays the building, the port's `Raise` does both.

use crate::rules::{theme_letter, Kind, UnitRules, TICK_HZ, UNIT};
use crate::world::{in_arc, lane, Command, CommandKind, Entity, EntityId, Ground, Job, PlayerId, World, DIRS};
use ns_formats::mission::AiParams;

/// Storm Power a computer player keeps before it spends on weapons or a
/// Workshop Upgrade (`0x4B0`).
const MONEY_TO_BUILD: i64 = 1200;
/// Enemy units remembered for shooting at the buildings (`addHate`).
pub const MAX_HATED: usize = 20;
/// Equally good spots kept for a drop (`findEffectiveSpot`).
const MAX_CANDIDATES: usize = 30;
/// Spots kept that want Energy (`DrySpotList`).
const MAX_DRY: usize = 16;
/// Board cells `findEffectiveSpot` looks at a frame (500 for a Generator).
const SCAN_BUDGET: i64 = 1000;
/// Random spots `makeCollector` tries.
const COLLECTOR_TRIES: usize = 20;
/// Random launch points `attachNearRecentDrop` tries.
const LAUNCH_TRIES: usize = 20;
/// "Near" for `getEdgeDist` (2 cells).
const NEAR: i64 = 2;
/// Recent Generator drops remembered (`0x2E8`).
const MAX_RECENT: usize = 8;
/// The Energy a spot asks for when the Brain itself wants Energy there
/// (`0x280`: the first Generator-like type whose `mana` is "ss"); a dry spot of that kind is struck off only where two Sun
/// sources reach. Such spots carry an empty type name.
const FAKE_MANA: &str = "ss";

fn secs(s: f64) -> u64 {
    (s * TICK_HZ as f64).round() as u64
}

/// A rectangle of cells, `x1`/`y1` exclusive.
type Rect = (i32, i32, i32, i32);

/// The original's `Brain` fields (offsets in the demo's struct).
#[derive(Debug, Clone, Default)]
pub struct Brain {
    rng: u64,
    /// Own things seen last frame (stands in for `reportSid`), and the
    /// geyser each transport was at.
    seen: Vec<EntityId>,
    at_geyser: Vec<(EntityId, EntityId)>,
    /// The enemy it plays against (`0x264`).
    pub enemy: Option<PlayerId>,
    /// `runAi`'s mode (`0x2D4`): 1 attack, 2 geysers, 3 expand, 4 a spot.
    pub mode: u8,
    /// `act`'s clocks (`0x5A0`, `0x5A8`).
    act_at: u64,
    act_late_at: u64,
    /// The Priest lays nothing more before this (`0x5B8`, 20 s).
    raise_after: u64,
    /// The next building-site search (`0x5C0`, 3 s).
    search_after: u64,
    /// No drop before this (`0x5E0`, after a salvage).
    salvage_after: u64,
    /// The transport sent for the enemy Priest (`0x388`), and when the
    /// next may go (`0x5D8`, 30 s).
    getter: Option<EntityId>,
    getter_after: u64,
    /// No Generator before this (`0x5B0`).
    battery_after: u64,
    /// Workshops to fill (`0x30C`) and to Upgrade (`0x318`).
    pub factories: Vec<EntityId>,
    pub upgrades: Vec<EntityId>,
    /// Knowledge put into production (`addProd`/`haveProd`).
    pub produced: Vec<String>,
    /// The geyser it bridges to (`0x3C0`), those it failed to reach
    /// (`0x354`) and when one is tried again (`0x5C8`), and those its
    /// transports died at (`0x33C`).
    pub dest: Option<EntityId>,
    failed: Vec<EntityId>,
    retry_at: u64,
    pub dangerous: Vec<EntityId>,
    /// The drop in hand (`0x3D4`), its rotation (`0x3D8`) and its place
    /// in the Production Window (`0x3D0`).
    pub cur: Option<String>,
    rot: u8,
    idx: usize,
    /// The best spots found for it and what each would hit (`0x3FC`,
    /// `0x4EC`), their worth (`0x3DC`).
    candidates: Vec<((i32, i32), Option<EntityId>)>,
    best: i64,
    scan_done: bool,
    done: bool,
    succeeded: bool,
    last_target: Option<EntityId>,
    need_full_scan: bool,
    /// The scan's cursor (`0xAF4`).
    cursor: (i32, i32),
    /// A building was hit: a blocker next (`0x3F8`).
    pub want_blocker: bool,
    /// Enemy units that shot at its buildings (`0x36C`) and the one its
    /// fire is concentrated on (`0x3EC`).
    pub hated: Vec<EntityId>,
    pub focus: Option<EntityId>,
    /// Spots a drop wants that Energy does not reach (`DrySpotList`).
    pub dry: Vec<((i32, i32), String)>,
    dry_idx: usize,
    /// A spot to bridge to (`sendBridgeHere`, `0xAE8`).
    pub pending: Option<(i32, i32)>,
    /// The transport looked at next (`0x6C8`).
    carrier_idx: usize,
    /// Generators lately laid (`0x2E8`).
    recent: Vec<EntityId>,
}

impl Brain {
    pub fn new(seed: u64) -> Self {
        Brain { rng: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66, done: true, cursor: (0, 0), ..Default::default() }
    }

    /// `fastRandomInt(n)`: 0..n.
    fn rand(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % n as u64) as usize
    }

    /// `act`: a placement; the next waits `TimeBetweenMoves`.
    fn act(&mut self, l: &Look) {
        let tbm = secs(l.params.time_between_moves);
        self.act_at = l.now + tbm;
        self.act_late_at = l.now + tbm + secs(1.0);
    }

    /// `addHate` and `brainReportDamage`: a
    /// shot at a building.
    pub fn report_damage(&mut self, params: &AiParams, by: EntityId) {
        let cap = if params.can("FOCUS_ON_THINGS_THAT_ATTACK_BUILDINGS") { MAX_HATED } else { 0 };
        if !self.hated.contains(&by) && self.hated.len() < cap {
            self.hated.push(by);
        }
        if params.can("BUILD_BLOCKERS_WHEN_BUILDINGS_HARMED") {
            self.want_blocker = true;
        }
    }
}

/// `initTransientVars`: what a frame's decisions rest on.
struct Look<'a> {
    me: PlayerId,
    now: u64,
    params: AiParams,
    money: i64,
    temple: Option<&'a Entity>,
    priest: Option<&'a Entity>,
    dais: Option<&'a Entity>,
    enemy: Option<PlayerId>,
    enemy_temple: Option<&'a Entity>,
    enemy_priest: Option<&'a Entity>,
    home: Rect,
    enemy_rect: Option<Rect>,
    /// Its Knowledge, in order.
    tech: Vec<&'a UnitRules>,
    /// The costliest of it (`0x290`).
    reserve: i64,
    enough_collectors: bool,
    enough_geysers: bool,
}

impl Look<'_> {
    fn can(&self, name: &str) -> bool {
        self.params.can(name)
    }
    fn ready_to_attack(&self) -> bool {
        // `readyToAttack`.
        self.enough_geysers && self.money > self.reserve + MONEY_TO_BUILD
    }
}

fn rules_of<'a>(w: &'a World, e: &Entity) -> Option<&'a UnitRules> {
    w.rules.get(&e.type_name)
}

fn is_priest(w: &World, e: &Entity) -> bool {
    rules_of(w, e).is_some_and(|r| r.kind == Kind::Priest)
}

fn is_dais(r: &UnitRules) -> bool {
    r.kind == Kind::Altar && !r.temple
}

fn cell_of(e: &Entity) -> (i32, i32) {
    (e.x + e.foot_x / 2, e.y + e.foot_y / 2)
}

fn dist2(a: (i32, i32), b: (i32, i32)) -> i64 {
    ((a.0 - b.0) as i64).pow(2) + ((a.1 - b.1) as i64).pow(2)
}

/// `getEdgeDist`: cells from a walker to the nearest cell of `t`.
fn edge_dist(e: &Entity, t: &Entity) -> i64 {
    let dx = (t.x - e.x).max(0).max(e.x - (t.x + t.foot_x - 1)) as i64;
    let dy = (t.y - e.y).max(0).max(e.y - (t.y + t.foot_y - 1)) as i64;
    dx.max(dy)
}

fn look<'a>(w: &'a World, me: PlayerId, b: &mut Brain) -> Option<Look<'a>> {
    let p = w.player(me)?;
    let params = p.ai.as_ref().map(|a| a.params.clone()).unwrap_or_default();
    let mine = |e: &&Entity| e.owner == Some(me);
    let temple = w.entities.values().filter(mine).find(|e| w.is_temple_of(me, e));
    let priest = w.entities.values().filter(mine).find(|e| is_priest(w, e));
    // The Altar a captive is sacrificed in; where the Temple is an Altar
    // itself (the port's builtin rules), the Temple.
    let dais = w
        .entities
        .values()
        .filter(mine)
        .find(|e| rules_of(w, e).is_some_and(is_dais))
        .or_else(|| temple.filter(|t| rules_of(w, t).is_some_and(|r| r.kind == Kind::Altar) && !w.rules.units.values().any(is_dais)));
    // The enemy: the last one while he still is one, else the first
    // player with a Priest who is no ally.
    let has_priest = |o: PlayerId| w.entities.values().any(|e| e.owner == Some(o) && is_priest(w, e));
    if !b.enemy.is_some_and(|o| w.is_enemy(me, o)) {
        b.enemy = w.players.iter().map(|q| q.id).find(|&o| w.is_enemy(me, o) && has_priest(o));
    }
    let enemy = b.enemy;
    let enemy_temple = enemy.and_then(|o| w.entities.values().find(|e| w.is_temple_of(o, e)));
    let enemy_priest = enemy.and_then(|o| w.entities.values().find(|e| e.owner == Some(o) && is_priest(w, e)));
    let isle = w.islands.get(p.home_island as usize)?;
    let home = (isle.x, isle.y, isle.x + isle.w, isle.y + isle.h);
    let enemy_rect = enemy.and_then(|o| w.player(o)).and_then(|q| w.islands.get(q.home_island as usize)).map(|i| (i.x, i.y, i.x + i.w, i.y + i.h));
    let tech: Vec<&UnitRules> = w
        .rules
        .buildable()
        .filter(|r| (p.tech.is_empty() || p.tech.iter().any(|t| t.eq_ignore_ascii_case(&r.name))) && w.is_allowed(me, &r.name) && !w.is_excluded(&r.name))
        .collect();
    let reserve = tech.iter().map(|r| r.cost).max().unwrap_or(0);
    // Geysers with crystals: those joined to its ground, and any at all.
    let geysers: Vec<&Entity> = w
        .entities
        .values()
        .filter(|g| rules_of(w, g).is_some_and(|r| r.kind == Kind::Geyser) && w.geyser_left(g.id) > 0)
        .collect();
    let attached = geysers.iter().filter(|g| w.geyser_owner(g) == Some(me) && !b.dangerous.contains(&g.id)).count();
    let collectors = collectors_of(w, me).count() as u32;
    let enough_collectors = if attached > 0 { collectors >= params.collectors } else { collectors >= params.collectors.min(1) };
    let enough_geysers = geysers.is_empty() || attached as u32 >= params.geyser_attachments.max(1);
    Some(Look {
        me,
        now: w.tick,
        money: p.storm_power,
        params,
        temple,
        priest,
        dais,
        enemy,
        enemy_temple,
        enemy_priest,
        home,
        enemy_rect,
        tech,
        reserve,
        enough_collectors,
        enough_geysers,
    })
}

/// Its transports (`0x2DC`): walkers that are no Priest.
fn collectors_of(w: &World, me: PlayerId) -> impl Iterator<Item = &Entity> {
    w.entities.values().filter(move |e| e.owner == Some(me) && rules_of(w, e).is_some_and(|r| r.transport()))
}

/// `runAi` for one player, one frame.
pub fn run(w: &World, me: PlayerId, b: &mut Brain) -> Vec<Command> {
    let mut out = Vec::new();
    let Some(l) = look(w, me, b) else { return out };
    report(w, &l, b);
    // `attachedToEnemy`: joined to the enemy Temple's ground
    // (always, without `ATTACH_TO_ENEMY_ISLAND`).
    let attached_to_enemy = !l.can("ATTACH_TO_ENEMY_ISLAND")
        || match (l.temple, l.enemy_temple) {
            (Some(t), Some(e)) => w.graph_at(t.x, t.y) != 0 && w.graph_at(t.x, t.y) == w.graph_at(e.x, e.y),
            _ => false,
        };
    let collect = l.can("COLLECT_STORM_POWER");
    b.mode = if l.ready_to_attack() && !attached_to_enemy {
        1
    } else if !l.enough_geysers && collect {
        2
    } else if b.pending.is_some() {
        4
    } else if !l.ready_to_attack() && collect {
        2
    } else {
        3
    };
    out.extend(make_collector(w, &l, b));
    out.extend(manage_factories(w, &l, b));
    manage_dry_spots(w, &l, b);
    out.extend(manage_priest(w, &l, b));
    out.extend(manage_attack(w, &l, b));
    out.extend(manage_bridges(w, &l, b));
    out.extend(manage_carriers(w, &l, b));
    out
}

/// `reportSid`: what came and went since the last look.
fn report(w: &World, l: &Look, b: &mut Brain) {
    let now: Vec<EntityId> = w.entities.values().filter(|e| e.owner == Some(l.me)).map(|e| e.id).collect();
    let alive = |id: &EntityId| w.entities.contains_key(id);
    for &id in now.iter().filter(|id| !b.seen.contains(id)) {
        let Some(r) = w.entities.get(&id).and_then(|e| rules_of(w, e)) else { continue };
        if r.workshop && !b.factories.contains(&id) {
            b.factories.push(id);
        }
        if r.kind == Kind::Battery {
            b.battery_after = 0;
            b.recent.retain(|&x| x != id);
            if b.recent.len() >= MAX_RECENT {
                b.recent.remove(0);
            }
            b.recent.push(id);
        }
    }
    // A transport lost at a geyser marks it dangerous
    // (`STOP_COLLECTING_FROM_DANGEROUS_GEYSERS`: "Geyser %d is dangerous").
    if l.can("STOP_COLLECTING_FROM_DANGEROUS_GEYSERS") {
        for &(t, g) in &b.at_geyser {
            if !alive(&t) && !b.dangerous.contains(&g) {
                b.dangerous.push(g);
            }
        }
    }
    b.at_geyser = collectors_of(w, l.me).filter_map(|e| match e.job {
        Job::Harvest(g) => Some((e.id, g)),
        _ => None,
    }).collect();
    let lost_workshop = b.factories.iter().any(|id| !alive(id));
    if lost_workshop {
        // A Workshop lost: the drop starts over, and every Workshop is
        // looked at again.
        b.cur = None;
        b.succeeded = false;
        b.last_target = None;
        b.need_full_scan = false;
        b.scan_done = false;
        b.rot = 6;
        b.done = true;
        b.upgrades.retain(|id| alive(id));
        b.factories = w.entities.values().filter(|e| e.owner == Some(l.me) && rules_of(w, e).is_some_and(|r| r.workshop)).map(|e| e.id).collect();
    }
    b.upgrades.retain(|id| alive(id));
    b.recent.retain(|id| alive(id));
    b.hated.retain(|id| alive(id));
    if b.focus.is_some_and(|f| !alive(&f)) {
        b.focus = None;
    }
    if b.last_target.is_some_and(|f| !alive(&f)) {
        b.last_target = None;
    }
    if b.getter.is_some_and(|g| !alive(&g)) {
        b.getter = None;
        b.getter_after = l.now + secs(30.0);
    }
    b.seen = now;
}

/// `makeCollector`: a transport, while it has fewer than
/// `Collectors`, on a random spot of the home island.
fn make_collector(w: &World, l: &Look, b: &mut Brain) -> Option<Command> {
    l.temple?;
    if l.enough_collectors {
        return None;
    }
    let types: Vec<&UnitRules> = l.tech.iter().copied().filter(|r| r.transport() && !r.flies).collect();
    if types.is_empty() {
        return None;
    }
    let window = w.production_window(l.me);
    let held = |r: &UnitRules| window.iter().any(|n| n.eq_ignore_ascii_case(&r.name));
    let mut t = types[b.rand(types.len())];
    if !held(t) {
        t = types[0];
    }
    if !held(t) || w.refresh_left(l.me, &t.name) > 0 || l.now < b.act_at || t.cost > l.money {
        return None;
    }
    let (x0, y0, x1, y1) = l.home;
    for _ in 0..COLLECTOR_TRIES {
        let x = x0 + b.rand((x1 - x0).max(1) as usize) as i32;
        let y = y0 + b.rand((y1 - y0).max(1) as usize) as i32;
        if w.can_build(l.me, &t.name, x, y).is_ok() {
            if t.kind == Kind::Battery {
                b.battery_after = l.now + secs(20.0);
            }
            b.act(l);
            return Some(Command { player: l.me, kind: CommandKind::Build { type_name: t.name.clone(), x, y, facing: 0 } });
        }
    }
    None
}

/// Whether a Workshop of theme letter `ws` makes `r` (Generators come out
/// of any).
fn makes(ws: char, r: &UnitRules) -> bool {
    r.kind == Kind::Battery || theme_letter(r.theme) == ws
}

/// `manageFactories`: fills each new Workshop's slots with
/// Knowledge of its theme not yet in the Production Window, and queues
/// an Upgrade for one too small for its theme; Upgrades once it has its
/// collectors and Storm Power to spare.
fn manage_factories(w: &World, l: &Look, b: &mut Brain) -> Option<Command> {
    l.temple?;
    if l.now < b.act_at {
        return None;
    }
    if let Some(&f) = b.factories.first() {
        let Some(ws) = w.entities.get(&f).filter(|e| w.is_workshop_of(l.me, e)) else {
            // Not finished yet: it waits its turn at the back.
            b.factories.remove(0);
            if w.entities.contains_key(&f) {
                b.factories.push(f);
            }
            return None;
        };
        let letter = theme_letter(rules_of(w, ws).and_then(|r| r.theme));
        let slots = w.slots_of(ws);
        let prods = ws.work.len();
        let window = w.production_window(l.me);
        // The first of its theme not in the Production Window.
        let t = l
            .tech
            .iter()
            .copied()
            .filter(|r| !r.name.eq_ignore_ascii_case("sunWalker") && makes(letter, r))
            .find(|r| !window.iter().any(|n| n.eq_ignore_ascii_case(&r.name)));
        if let Some(t) = t.filter(|t| slots > prods && w.can_slot(l.me, f, &t.name).is_ok()) {
            if !b.produced.iter().any(|n| n.eq_ignore_ascii_case(&t.name)) {
                b.produced.push(t.name.clone());
            }
            b.act(l);
            if slots <= prods + 1 {
                b.factories.retain(|&x| x != f);
                queue_upgrade(w, l, b, f, letter, ws.upgrades);
            }
            return Some(Command { player: l.me, kind: CommandKind::Slot { workshop: f, type_name: t.name.clone() } });
        }
        b.factories.retain(|&x| x != f);
        if t.is_some() {
            queue_upgrade(w, l, b, f, letter, ws.upgrades);
        }
        return None;
    }
    if l.enough_collectors && l.money >= MONEY_TO_BUILD && !b.upgrades.is_empty() {
        let f = b.upgrades.remove(0);
        if w.can_upgrade(l.me, f).is_ok_and(|c| c <= l.money) {
            b.act(l);
            return Some(Command { player: l.me, kind: CommandKind::Upgrade { workshop: f } });
        }
    }
    None
}

/// A Workshop below level 2 whose theme has Knowledge not yet in
/// production waits for an Upgrade.
fn queue_upgrade(_w: &World, l: &Look, b: &mut Brain, f: EntityId, letter: char, level: u8) {
    if level >= 2 || b.upgrades.contains(&f) {
        return;
    }
    let short = l.tech.iter().any(|r| !r.name.eq_ignore_ascii_case("sunWalker") && r.kind != Kind::Battery && theme_letter(r.theme) == letter && !b.produced.iter().any(|n| n.eq_ignore_ascii_case(&r.name)));
    if short {
        b.upgrades.push(f);
    }
}

/// `manageDrySpotList`: a spot Energy now reaches is
/// struck off ("Killed Dry Spot"), one a frame.
fn manage_dry_spots(w: &World, l: &Look, b: &mut Brain) {
    if b.dry.is_empty() {
        return;
    }
    b.dry_idx = (b.dry_idx + 1) % b.dry.len();
    let ((x, y), t) = b.dry[b.dry_idx].clone();
    let wet = match w.rules.get(&t) {
        Some(r) => has_energy(w, l.me, r, x, y),
        None => w.energy_at(l.me, FAKE_MANA, x as i64 * UNIT + UNIT / 2, y as i64 * UNIT + UNIT / 2, 1).is_some(),
    };
    if wet {
        // "Killed Dry Spot"
        b.dry.remove(b.dry_idx);
    }
}

fn has_energy(w: &World, me: PlayerId, r: &UnitRules, x: i32, y: i32) -> bool {
    let (cx, cy) = (x as i64 * UNIT + r.foot_x as i64 * UNIT / 2, y as i64 * UNIT + r.foot_y as i64 * UNIT / 2);
    w.energy_at(me, &r.mana, cx, cy, r.foot_x).is_some()
}

/// The type a Workshop of theme letter `c` is.
fn workshop_for(w: &World, c: char) -> Option<&UnitRules> {
    w.rules.units.values().filter(|r| r.workshop && r.priest_built() && theme_letter(r.theme) == c && !w.is_excluded(&r.name)).min_by_key(|r| (r.cost, r.name.clone()))
}

/// `getNextBuildingType`: what the Priest raises next.
fn next_building<'a>(w: &'a World, l: &Look) -> Option<&'a UnitRules> {
    // An Altar for a captured enemy Priest.
    if l.can("BUILD_DAIS") && l.dais.is_none() {
        if let Some(ep) = l.enemy_priest.filter(|p| p.stunned || p.held_by.is_some()) {
            let _ = ep;
            let dais = w.rules.units.values().filter(|r| is_dais(r) && r.priest_built() && w.is_allowed(l.me, &r.name) && !w.is_excluded(&r.name)).min_by_key(|r| (r.cost, r.name.clone()));
            if let Some(d) = dais.filter(|d| d.cost <= l.money && (l.temple.is_some() || l.money < 1000)) {
                return Some(d);
            }
        }
    }
    // Themes in its Knowledge: one Workshop for each four kinds of unit
    // (Generators aside), in the order they come.
    let mut themes: Vec<char> = Vec::new();
    let mut counts: Vec<(char, usize)> = Vec::new();
    let mut battery_theme = None;
    for r in &l.tech {
        if r.name.eq_ignore_ascii_case("sunWalker") {
            continue;
        }
        let c = theme_letter(r.theme);
        if r.kind == Kind::Battery {
            battery_theme.get_or_insert(c);
            continue;
        }
        let n = match counts.iter_mut().find(|(t, _)| *t == c) {
            Some((_, n)) => {
                *n += 1;
                *n
            }
            None => {
                counts.push((c, 1));
                1
            }
        };
        if n % 4 == 1 {
            themes.push(c);
        }
    }
    if l.temple.is_none() {
        // No Temple: one of its Generators' theme.
        let c = battery_theme?;
        return w.rules.units.values().filter(|r| r.temple && r.priest_built() && theme_letter(r.theme) == c && !w.is_excluded(&r.name)).min_by_key(|r| (r.cost, r.name.clone())).filter(|r| r.cost <= l.money);
    }
    let cheapest = themes.iter().filter_map(|&c| workshop_for(w, c)).min_by_key(|r| (r.cost, r.name.clone()))?;
    let golem = w.rules.get("sunWalker").map_or(0, |r| r.cost);
    if cheapest.cost > l.money || golem * l.params.collectors as i64 > l.money {
        return None;
    }
    let mut have: Vec<(char, i64)> = Vec::new();
    for e in w.entities.values().filter(|e| e.owner == Some(l.me)) {
        if let Some(r) = rules_of(w, e).filter(|r| r.workshop) {
            let c = theme_letter(r.theme);
            match have.iter_mut().find(|(t, _)| *t == c) {
                Some((_, n)) => *n += 1,
                None => have.push((c, 1)),
            }
        }
    }
    for c in themes {
        let n = match have.iter_mut().find(|(t, _)| *t == c) {
            Some((_, n)) => n,
            None => {
                have.push((c, 0));
                &mut have.last_mut().unwrap().1
            }
        };
        *n -= 1;
        if *n < 0 {
            return workshop_for(w, c);
        }
    }
    None
}

/// `BuildCheck` (`testMore`): the spot of the home island
/// farthest from the enemy where `r` may go up.
fn building_site(w: &World, l: &Look, r: &UnitRules) -> Option<(i32, i32)> {
    let (x0, y0, x1, y1) = l.home;
    let (ex, ey) = l.enemy_rect.map_or(((x0 + x1) / 2, (y0 + y1) / 2), |(a, b, c, d)| ((a + c) / 2, (b + d) / 2));
    let mut best: Option<(i64, i32, i32)> = None;
    for y in y0..y1 {
        for x in x0..x1 {
            if !matches!(w.cell(x, y).map(|c| c.ground), Some(Ground::Island(_))) || w.can_place(l.me, r, x, y).is_err() {
                continue;
            }
            let d = dist2((x, y), (ex, ey));
            if best.is_none_or(|b| d > b.0) {
                best = Some((d, x, y));
            }
        }
    }
    best.map(|(_, x, y)| (x, y))
}

/// A free cell beside `t` nearest the walker (`actMovePiece`'s
/// `getClosestPoint`).
fn beside(w: &World, e: &Entity, t: &Entity) -> Option<(i32, i32)> {
    (t.y - 1..=t.y + t.foot_y)
        .flat_map(|y| (t.x - 1..=t.x + t.foot_x).map(move |x| (x, y)))
        .filter(|&(x, y)| (x < t.x || x >= t.x + t.foot_x || y < t.y || y >= t.y + t.foot_y) && w.walkable(x, y, e.id) && w.entity_at(x, y).is_none_or(|o| o == e.id))
        .min_by_key(|&c| (dist2(c, (e.x, e.y)), c.1, c.0))
}

/// `actMovePiece`: walk next to `t`.
fn move_to(w: &World, l: &Look, e: &Entity, t: &Entity) -> Option<Command> {
    let (x, y) = beside(w, e, t)?;
    if (x, y) == (e.x, e.y) || e.job == Job::Go(x, y) {
        return None;
    }
    Some(Command { player: l.me, kind: CommandKind::Order { entity: e.id, x, y } })
}

/// A walker sent onto `t` (a geyser to harvest, the Temple to deliver).
fn order_onto(l: &Look, e: &Entity, t: &Entity, job: Job) -> Option<Command> {
    if e.job == job {
        return None;
    }
    Some(Command { player: l.me, kind: CommandKind::Order { entity: e.id, x: t.x, y: t.y } })
}

/// `goToVortex`: home to the Temple with its crystal.
fn go_home(w: &World, l: &Look, e: &Entity) -> Option<Command> {
    let t = l.temple?;
    if e.cargo > 0 {
        return order_onto(l, e, t, Job::Deliver);
    }
    if edge_dist(e, t) > NEAR {
        return move_to(w, l, e, t);
    }
    None
}

/// `managePriest`: the Altar, buildings, and crystals
/// while transports are short.
fn manage_priest(w: &World, l: &Look, b: &mut Brain) -> Option<Command> {
    let pr = l.priest?;
    let max = rules_of(w, pr)?.max_hp_milli;
    if l.now < b.act_at || pr.hp < max / 2 || pr.stunned || pr.held_by.is_some() || pr.casting > 0 || pr.moving() || l.now < b.raise_after {
        return None;
    }
    // The Altar: the Priest stays by it, and sacrifices a captive in it.
    if let Some(d) = l.dais.filter(|_| l.can("SACRIFICE_ENEMY_PRIEST")) {
        if matches!(pr.job, Job::Attend(_)) {
            return None;
        }
        if w.entities.values().any(|c| c.held_by == Some(d.id)) {
            if w.chant_cell(d.id).is_some() || !w.priest_beside(l.me, d.id) {
                return Some(Command { player: l.me, kind: CommandKind::Order { entity: pr.id, x: d.x, y: d.y } });
            }
            return None;
        }
        if edge_dist(pr, d) > NEAR {
            return move_to(w, l, pr, d);
        }
    }
    let t = next_building(w, l);
    if !(l.temple.is_some() && !l.enough_collectors && l.money < 400) {
        if let Some(t) = t {
            if l.now < b.search_after {
                return None;
            }
            b.search_after = l.now + secs(3.0);
            let raising = w.entities.values().any(|e| e.owner == Some(l.me) && !e.complete() && rules_of(w, e).is_some_and(|r| r.priest_built()));
            if raising || matches!(pr.job, Job::Construct(_)) {
                return None;
            }
            if t.cost > l.money || t.workshop && !w.knows_alignment(l.me, theme_letter(t.theme)) {
                return None;
            }
            if let Some((x, y)) = building_site(w, l, t) {
                b.raise_after = l.now + secs(20.0);
                b.act(l);
                return Some(Command { player: l.me, kind: CommandKind::Raise { type_name: t.name.clone(), x, y } });
            }
            // No room for an Altar: the original salvages a Workshop for
            // it, which the port's Sell does not take.
            return None;
        }
    }
    if l.enough_collectors || pr.hp < max || !l.can("USE_PRIEST_TO_COLLECT") {
        let t = l.temple?;
        if pr.cargo > 0 {
            return order_onto(l, pr, t, Job::Deliver);
        }
        return if edge_dist(pr, t) > NEAR && !matches!(pr.job, Job::Harvest(_)) { move_to(w, l, pr, t) } else { stop_harvest(w, l, pr) };
    }
    l.temple?;
    if pr.cargo > 0 {
        return go_home(w, l, pr);
    }
    if l.can("COLLECT_STORM_POWER") {
        let from = l.temple.map_or(cell_of(pr), cell_of);
        let pg = w.graph_at(pr.x, pr.y);
        let g = w
            .entities
            .values()
            .filter(|g| rules_of(w, g).is_some_and(|r| r.kind == Kind::Geyser) && w.geyser_owner(g) == Some(l.me) && w.geyser_left(g.id) > 0 && !b.dangerous.contains(&g.id))
            .filter(|g| (g.y - 1..=g.y + g.foot_y).any(|y| (g.x - 1..=g.x + g.foot_x).any(|x| w.graph_at(x, y) == pg)))
            .min_by_key(|g| (dist2(cell_of(g), from), g.id));
        if let Some(g) = g {
            return order_onto(l, pr, g, Job::Harvest(g.id));
        }
    }
    go_home(w, l, pr)
}

/// A Priest harvesting when he should be home comes home.
fn stop_harvest(w: &World, l: &Look, pr: &Entity) -> Option<Command> {
    let t = l.temple?;
    matches!(pr.job, Job::Harvest(_)).then(|| move_to(w, l, pr, t)).flatten()
}

/// `pickNextDrop`: the next unit of the Production Window
/// in turn (and each rotation of an aimed cannon), the same again after
/// a success (`REPEAT_SUCCESSFUL_DROPS`), a blocker after a hit
/// building.
fn pick_next_drop(w: &World, l: &Look, b: &mut Brain) {
    b.cursor = (0, 0);
    b.scan_done = false;
    let window: Vec<&UnitRules> = w.production_window(l.me).iter().filter_map(|n| w.rules.get(n)).collect();
    let n = window.len();
    if n == 0 {
        b.cur = None;
        b.done = true;
        return;
    }
    let cur = b.cur.as_deref().and_then(|c| w.rules.get(c));
    let mut repeat = false;
    if l.can("REPEAT_SUCCESSFUL_DROPS") {
        let roll = b.rand(100);
        if b.succeeded && cur.is_some() {
            if b.last_target.is_some_and(|t| b.hated.contains(&t)) {
                // "I hated the last one..."
                repeat = roll < 80;
            } else if b.hated.is_empty() && roll < 30 {
                // "That worked. Lets try it again!"
                repeat = true;
            }
        }
    }
    if b.want_blocker && !cur.is_some_and(|r| r.kind == Kind::Blocker) {
        if window.iter().any(|r| r.kind == Kind::Blocker) {
            repeat = false;
        } else {
            b.want_blocker = false;
        }
    }
    if repeat {
        if let Some(r) = cur {
            b.candidates.retain(|&((x, y), _)| w.can_rest(l.me, r, x, y).is_ok());
        }
    } else {
        for _ in 0..=n {
            let canon = b.cur.as_deref().and_then(|c| w.rules.get(c)).is_some_and(|r| r.lanes());
            if canon && b.rot < 6 {
                b.rot += 2;
            } else {
                b.idx = (b.idx + 1) % n;
                b.cur = Some(window[b.idx].name.clone());
                b.rot = 0;
            }
            let blocker = b.cur.as_deref().and_then(|c| w.rules.get(c)).is_some_and(|r| r.kind == Kind::Blocker);
            if !b.want_blocker || blocker {
                break;
            }
        }
        b.want_blocker = false;
        b.candidates.clear();
    }
    if b.candidates.is_empty() {
        b.best = 0;
    }
    b.done = false;
    b.succeeded = false;
    b.last_target = None;
    b.need_full_scan = b.candidates.is_empty();
    let r = b.cur.as_deref().and_then(|c| w.rules.get(c));
    if r.is_some_and(|r| r.transport()) || r.is_some_and(|r| r.kind == Kind::Battery) && l.now < b.battery_after {
        b.done = true;
        b.cur = None;
    }
}

/// What a `r` at (cx, cy) facing `facing` would shoot first
/// (`searchForTarget`, `aviarySearchForTarget`), as [`World::aim`] picks.
fn would_target(w: &World, me: PlayerId, r: &UnitRules, cx: i64, cy: i64, facing: u8) -> Option<EntityId> {
    let enemy = |t: &Entity| t.owner.is_some_and(|o| w.is_enemy(me, o)) && t.held_by.is_none() && t.hidden_until <= w.tick && w.has_hp(t);
    if r.lanes() {
        let dirs: Vec<u8> = if r.fixed_lane() { vec![facing & 6] } else { vec![0, 2, 4, 6] };
        let mut best: Option<(i64, EntityId)> = None;
        for d in dirs {
            let (lx0, ly0, lx1, ly1) = lane(cx, cy, d, r.range);
            for t in w.entities.values().filter(|t| enemy(t)) {
                let (x0, y0, x1, y1) = t.rect();
                if x1 <= lx0 || x0 >= lx1 || y1 <= ly0 || y0 >= ly1 {
                    continue;
                }
                let (tx, ty) = t.center();
                let d2 = (tx - cx).pow(2) + (ty - cy).pow(2);
                if best.is_none_or(|b| (d2, t.id) < b) {
                    best = Some((d2, t.id));
                }
            }
        }
        return best.map(|b| b.1);
    }
    let r2 = r.range * r.range;
    w.entities
        .values()
        .filter(|t| enemy(t))
        .filter(|t| !r.air_only() || rules_of(w, t).is_some_and(|tr| tr.flies))
        .filter(|t| !r.arc() || in_arc(facing & 6, t.center().0 - cx, t.center().1 - cy))
        .filter_map(|t| {
            let (x0, y0, x1, y1) = t.rect();
            let dx = (x0 - cx).max(0).max(cx - x1);
            let dy = (y0 - cy).max(0).max(cy - y1);
            let d2 = dx * dx + dy * dy;
            (d2 < r2).then_some((d2, t.id))
        })
        .min()
        .map(|b| b.1)
}

/// `getTargetValue`: what hitting `t` is worth.
fn worth(w: &World, l: &Look, b: &Brain, t: &Entity) -> i64 {
    let Some(r) = rules_of(w, t) else { return 0 };
    let mut v = if r.kind == Kind::Blocker { 5 } else { 10 };
    if r.kind == Kind::Priest {
        v += 5;
    }
    if r.temple {
        v += 6;
    }
    if is_dais(r) {
        v += 8;
    }
    // A transport carrying a Priest off.
    if r.transport() && t.rider.and_then(|x| w.entities.get(&x)).is_some_and(|x| is_priest(w, x)) {
        v += 400;
    }
    v += r.damage_per_tick * TICK_HZ / 1000;
    if b.hated.contains(&t.id) {
        v += 100;
    }
    if b.focus == Some(t.id) && t.hp <= r.max_hp_milli / 2 {
        v += 50;
    }
    if t.owner != l.enemy {
        v /= 2;
    }
    v
}

/// `blockerWouldBlock`: enemy guns a tower at (bx, by)
/// would draw (see [`World::new_blocker`]).
fn blocker_draws(w: &World, me: PlayerId, bx: i64, by: i64) -> Vec<EntityId> {
    let mut v: Vec<EntityId> = w
        .entities
        .values()
        .filter(|g| g.complete() && g.owner.is_some_and(|o| w.is_enemy(o, me)))
        .filter(|g| {
            let Some(r) = rules_of(w, g) else { return false };
            if !r.is_weapon() || r.kind == Kind::Aviary || r.air_only() {
                return false;
            }
            let Some(crate::world::Target::Entity(t)) = g.shot_at else { return false };
            let Some(te) = w.entities.get(&t) else { return false };
            let (gx, gy) = g.center();
            let reach = if r.lanes() {
                let (lx0, ly0, lx1, ly1) = lane(gx, gy, g.facing & 6, r.range);
                bx >= lx0 && bx < lx1 && by >= ly0 && by < ly1
            } else {
                (bx - gx).pow(2) + (by - gy).pow(2) < r.range * r.range && (!r.arc() || in_arc(g.facing & 6, bx - gx, by - gy))
            };
            let (x0, y0, x1, y1) = te.rect();
            let dx = (x0 - gx).max(0).max(gx - x1);
            let dy = (y0 - gy).max(0).max(gy - y1);
            reach && (bx - gx).pow(2) + (by - gy).pow(2) < dx * dx + dy * dy
        })
        .map(|g| g.id)
        .collect();
    v.sort();
    v
}

/// `getBatteryValue`: a Generator is worth most near a
/// spot that wants Energy, on ground that has some already.
fn battery_value(w: &World, l: &Look, b: &Brain, x: i32, y: i32) -> i64 {
    let best = b
        .dry
        .iter()
        .map(|&((dx, dy), _)| ((dx - x).abs() + (dy - y).abs()) as i64)
        .filter(|&d| d > 0)
        .map(|d| 1000 - d)
        .max()
        .unwrap_or(0);
    let range = w.energy_range() / UNIT;
    if best <= 1000 - 2 * range {
        return 0;
    }
    let (cx, cy) = (x as i64 * UNIT + UNIT / 2, y as i64 * UNIT + UNIT / 2);
    let kinds = ['w', 's', 'r', 't'];
    let n = kinds.iter().filter(|c| w.energy_at(l.me, &c.to_string(), cx, cy, 1).is_some()).count() as i64;
    if n == 0 || n >= kinds.len() as i64 {
        return 0;
    }
    best / (n + 1)
}

/// The spots `findEffectiveSpot` considers at a cell: off the end of a
/// bridge with open sky beyond, or, for towers and Generators once it
/// has its Workshops, its own ground.
fn spots_at(w: &World, l: &Look, b: &mut Brain, r: &UnitRules, x: i32, y: i32) -> Vec<(i32, i32)> {
    let Some(c) = w.cell(x, y) else { return Vec::new() };
    let sky = |x: i32, y: i32| w.cell(x, y).is_some_and(|c| c.ground == Ground::Sky);
    match c.ground {
        Ground::Bridge(_) => {
            let solid: Vec<(i32, i32)> = DIRS.iter().copied().filter(|&(dx, dy)| !sky(x + dx, y + dy) && w.cell(x + dx, y + dy).is_some()).collect();
            let mut v = Vec::new();
            for (dx, dy) in DIRS {
                // An end: the bridge behind, three cells of sky ahead.
                if solid != [(-dx, -dy)] || !(1..=3).all(|k| sky(x + dx * k, y + dy * k)) {
                    continue;
                }
                let j = b.rand(3) as i32;
                let (sx, sy) = if dx != 0 {
                    (if dx > 0 { x + 1 } else { x - r.foot_x }, y - (r.foot_y - 1).min(j))
                } else {
                    (x - (r.foot_x - 1).min(j), if dy > 0 { y + 1 } else { y - r.foot_y })
                };
                v.push((sx, sy));
            }
            v
        }
        Ground::Island(_) | Ground::Platform(_) if matches!(r.kind, Kind::Blocker | Kind::Battery | Kind::Fence) => {
            let enough_workshops = !b.factories.is_empty() || w.entities.values().any(|e| w.is_workshop_of(l.me, e)) || l.tech.iter().all(|t| !t.workshop);
            if enough_workshops && w.cell_owner(x, y) == Some(l.me) {
                vec![(x, y)]
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

/// `findEffectiveSpot`: a slice of the board scan for the
/// drop in hand. Every spot it may go is valued by what it would do
/// there; the best are kept, and a best spot Energy does not reach goes
/// on the `DrySpotList`. Returns whether the scan is through.
fn find_effective_spot(w: &World, l: &Look, b: &mut Brain, r: &UnitRules) -> bool {
    let mut budget = if r.kind == Kind::Battery { SCAN_BUDGET / 2 } else { SCAN_BUDGET };
    while budget > 0 {
        budget -= 1;
        let (mut x, mut y) = b.cursor;
        x += 1;
        if x >= w.width {
            x = 0;
            y += 1;
            if y >= w.height {
                b.cursor = (0, 0);
                return true;
            }
        }
        b.cursor = (x, y);
        if w.cell(x, y).is_none_or(|c| c.ground == Ground::Sky) {
            continue;
        }
        budget -= 5;
        for (sx, sy) in spots_at(w, l, b, r, x, y) {
            budget -= 0xA6;
            if w.can_rest(l.me, r, sx, sy).is_err() {
                continue;
            }
            let (cx, cy) = (sx as i64 * UNIT + r.foot_x as i64 * UNIT / 2, sy as i64 * UNIT + r.foot_y as i64 * UNIT / 2);
            let facing = b.rot;
            let (value, target) = match r.kind {
                Kind::Battery => (battery_value(w, l, b, sx, sy), None),
                Kind::Blocker => {
                    let guns = blocker_draws(w, l.me, cx, cy);
                    let v = guns.iter().filter_map(|g| w.entities.get(g)).map(|g| worth(w, l, b, g)).sum();
                    (v, guns.first().copied())
                }
                Kind::Shooter | Kind::Aviary => match would_target(w, l.me, r, cx, cy, facing) {
                    Some(t) => (w.entities.get(&t).map_or(0, |e| worth(w, l, b, e)), Some(t)),
                    None => (0, None),
                },
                _ => (0, None),
            };
            if value > b.best || value > 0 && value == b.best {
                if has_energy(w, l.me, r, sx, sy) {
                    if value > b.best {
                        b.candidates.clear();
                        b.best = value;
                    }
                    if b.candidates.len() >= MAX_CANDIDATES {
                        let i = b.rand(b.candidates.len());
                        b.candidates[i] = ((sx, sy), target);
                    } else {
                        b.candidates.push(((sx, sy), target));
                    }
                } else if b.dry.len() < MAX_DRY && !b.dry.iter().any(|(s, _)| *s == (sx, sy)) {
                    // "Dry spot (%d,%d)"
                    b.dry.push(((sx, sy), r.name.clone()));
                }
            }
        }
    }
    false
}

/// `manageAttack`: lays the drop in hand on one of its best
/// spots; with none, a Generator makes for a spot that wants Energy and
/// (`ENCIRCLE_ENEMY_ISLAND`) bridges go out around the island.
fn manage_attack(w: &World, l: &Look, b: &mut Brain) -> Option<Command> {
    if b.cur.is_none() || b.done {
        pick_next_drop(w, l, b);
    }
    let r = b.cur.as_deref().and_then(|c| w.rules.get(c))?;
    if !b.scan_done && find_effective_spot(w, l, b, r) {
        b.scan_done = true;
    }
    if l.now < b.act_at || l.now < b.salvage_after || l.money < MONEY_TO_BUILD || b.need_full_scan && !b.scan_done {
        return None;
    }
    if !w.production_window(l.me).iter().any(|n| n.eq_ignore_ascii_case(&r.name)) || w.refresh_left(l.me, &r.name) > 0 {
        return None;
    }
    let mut laid = None;
    if !b.candidates.is_empty() {
        if r.cost <= l.money {
            while !b.candidates.is_empty() {
                let i = b.rand(b.candidates.len());
                let ((x, y), target) = b.candidates.remove(i);
                if w.can_build(l.me, &r.name, x, y).is_ok() {
                    // "Laying %s at (%d,%d)"
                    b.act(l);
                    b.succeeded = true;
                    b.last_target = target;
                    if l.can("CONCENTRATE_FIRE") {
                        b.focus = target;
                    }
                    laid = Some(Command { player: l.me, kind: CommandKind::Build { type_name: r.name.clone(), x, y, facing: b.rot } });
                    break;
                }
            }
        }
    } else if r.kind == Kind::Battery {
        add_fake_battery(w, l, b);
    } else if l.can("ENCIRCLE_ENEMY_ISLAND") {
        if let Some(e) = l.enemy_rect {
            let h = l.home;
            let (mx, my) = ((e.0 + e.2 + h.0 + h.2) / 4, (e.1 + e.3 + h.1 + h.3) / 4);
            let (hx, hy) = ((h.0 + h.2) / 2, (h.1 + h.3) / 2);
            let points = [(mx, h.1), (mx, h.3), (h.0, my), (h.2, my), (hx, h.1), (hx, h.3), (h.0, hy), (h.2, hy)];
            let p = points[b.rand(8)];
            b.pending = Some(p);
            if b.dry.len() < MAX_DRY && !b.dry.iter().any(|(s, _)| *s == p) {
                b.dry.push((p, String::new()));
            }
        }
    }
    b.done = true;
    laid
}

/// `addFakeBatteryToDrySpotList`: a Generator with nowhere
/// to go. Without Generators it wants Energy by the Temple; else the
/// bridges make for the spot that wants Energy nearest a Generator
/// (`getRightAngleOffIsland`), or a point around the enemy island
/// (`addGeneralGoalToDrySpotList`).
fn add_fake_battery(w: &World, l: &Look, b: &mut Brain) {
    if b.dry.len() >= MAX_DRY {
        b.dry.remove(0);
    }
    let gens: Vec<&Entity> = w.entities.values().filter(|e| e.owner == Some(l.me) && rules_of(w, e).is_some_and(|q| q.kind == Kind::Battery)).collect();
    if gens.is_empty() {
        if let Some(t) = l.temple {
            let c = cell_of(t);
            if !b.dry.iter().any(|(s, _)| *s == c) {
                b.dry.push((c, String::new()));
            }
        }
        return;
    }
    let near = gens
        .iter()
        .flat_map(|g| b.dry.iter().map(move |&(s, _)| (((s.0 - cell_of(g).0).abs() + (s.1 - cell_of(g).1).abs()) as i64, s)))
        .filter(|&(d, _)| d > 0)
        .min();
    if let Some((_, s)) = near {
        b.pending = Some(s);
        return;
    }
    if let Some((x0, y0, x1, y1)) = l.enemy_rect {
        let (x0, y0, x1, y1) = (x0 - 3, y0 - 3, x1 + 2, y1 + 2);
        let (mx, my) = ((x0 + x1) / 2, (y0 + y1) / 2);
        let points = [(x0, y0), (mx, y0), (x1, y0), (x1, my), (x1, y1), (mx, y1), (x0, y1), (x0, my)];
        let p = points[b.rand(8)];
        b.pending = Some(p);
        if !b.dry.iter().any(|(s, _)| *s == p) {
            b.dry.push((p, String::new()));
        }
    }
}

/// Own cells next to open sky still joined to home: where a bridge may
/// start.
fn launch_points(w: &World, me: PlayerId, target: (i32, i32)) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    for y in 0..w.height {
        for x in 0..w.width {
            if w.cell_owner(x, y) != Some(me) || !w.linked_home(me, x, y) {
                continue;
            }
            if DIRS.iter().any(|(dx, dy)| w.cell(x + dx, y + dy).is_some_and(|c| c.ground == Ground::Sky)) {
                v.push((x, y));
            }
        }
    }
    v.sort_by_key(|&c| (dist2(c, target), c.0, c.1));
    v.truncate(10);
    v
}

/// `guideBridge`: the piece in hand (at most `MaxInHand`)
/// that brings its ground nearest `target`, leaving the fewest open
/// ends. `None` when no piece fits.
fn guide_bridge(w: &World, l: &Look, b: &mut Brain, target: (i32, i32)) -> Option<Command> {
    let mut best: Option<(i64, i32, i32, u8, u8)> = None;
    let starts = launch_points(w, l.me, target);
    for slot in 0..w.pieces(l.me).len().min(l.params.max_in_hand as usize) {
        // A cracked piece lays cracked bridge, which transports shun.
        if !w.piece_solid(l.me, slot) {
            continue;
        }
        for &(fx, fy) in &starts {
            for rot in 0..4u8 {
                for oy in -4..=1 {
                    for ox in -4..=1 {
                        let (x, y) = (fx + ox, fy + oy);
                        if w.can_bridge(l.me, slot, x, y, rot).is_err() {
                            continue;
                        }
                        let near = w.bridge_cells(l.me, slot, x, y, rot).iter().map(|&c| dist2(c, target)).min().unwrap_or(i64::MAX);
                        let score = near.isqrt() * 2 + w.bridge_fit(l.me, slot, x, y, rot) as i64 * 6;
                        let key = (score, x, y, rot, slot as u8);
                        if best.is_none_or(|bb| key < bb) {
                            best = Some(key);
                        }
                    }
                }
            }
        }
    }
    let (_, x, y, rotation, slot) = best?;
    b.act(l);
    Some(Command { player: l.me, kind: CommandKind::Bridge { slot, x, y, rotation } })
}

/// `manageBridges`, by mode: at the enemy Temple, to a
/// geyser, out from a recent drop, or to a spot it wants.
fn manage_bridges(w: &World, l: &Look, b: &mut Brain) -> Option<Command> {
    l.temple?;
    if !l.can("BUILD_BRIDGES") {
        return None;
    }
    match b.mode {
        1 => {
            if l.now < b.act_at {
                return None;
            }
            let t = l.enemy_temple?;
            if w.linked_home(l.me, t.x, t.y) {
                return None;
            }
            guide_bridge(w, l, b, cell_of(t))
        }
        2 => attach_to_geyser(w, l, b),
        3 => attach_near_recent_drop(w, l, b),
        _ => {
            if l.now < b.act_late_at {
                return None;
            }
            let p = b.pending?;
            // `clearZone`: the spot and the cells round it must be open.
            let clear = (p.1 - 1..=p.1 + 1).all(|y| (p.0 - 1..=p.0 + 1).all(|x| w.cell(x, y).is_some_and(|c| c.occupant.is_none())));
            if !clear || w.cell(p.0, p.1).is_some_and(|c| c.ground != Ground::Sky && w.cell_owner(p.0, p.1) == Some(l.me)) {
                b.pending = None;
                return None;
            }
            let c = guide_bridge(w, l, b, p);
            if c.is_none() {
                b.pending = None;
            }
            c
        }
    }
}

/// `attachToGeyser`: bridges to the geyser with crystals
/// nearest home not yet joined; one it fails to reach is let be for a
/// while (two minutes, or 40 s when there is no other).
fn attach_to_geyser(w: &World, l: &Look, b: &mut Brain) -> Option<Command> {
    if l.now < b.act_at {
        return None;
    }
    let geyser = |g: &Entity| rules_of(w, g).is_some_and(|r| r.kind == Kind::Geyser) && w.geyser_left(g.id) > 0;
    if let Some(d) = b.dest {
        let joined = w.entities.get(&d).filter(|g| geyser(g)).map(|g| w.geyser_owner(g) == Some(l.me));
        match joined {
            Some(false) => {
                let g = w.entities.get(&d)?;
                let c = guide_bridge(w, l, b, cell_of(g));
                if c.is_some() {
                    return c;
                }
                // "Couldn't reach geyser"
                b.failed.push(d);
                let others = w.entities.values().any(|g| geyser(g) && w.geyser_owner(g).is_none() && g.id != d && !b.failed.contains(&g.id));
                b.retry_at = l.now + secs(if others { 120.0 } else { 40.0 });
                b.dest = None;
                return None;
            }
            _ => b.dest = None,
        }
    }
    if !b.failed.is_empty() && l.now >= b.retry_at {
        b.failed.remove(0);
        b.retry_at = l.now + secs(120.0);
    }
    let home = l.temple.map_or(((l.home.0 + l.home.2) / 2, (l.home.1 + l.home.3) / 2), cell_of);
    b.dest = w
        .entities
        .values()
        .filter(|g| geyser(g) && w.geyser_owner(g).is_none() && !b.failed.contains(&g.id))
        .min_by_key(|g| (dist2(cell_of(g), home), g.id))
        .map(|g| g.id);
    None
}

/// `attachNearRecentDrop`: with nothing better to do, a
/// bridge out from a random edge of home or of a recent Generator.
fn attach_near_recent_drop(w: &World, l: &Look, b: &mut Brain) -> Option<Command> {
    if l.now < b.act_late_at || l.enemy_temple.is_none() {
        return None;
    }
    let pick = b.rand(b.recent.len() + 1);
    let area: Rect = match b.recent.get(pick).and_then(|id| w.entities.get(id)) {
        Some(g) => (g.x - 3, g.y - 3, g.x + g.foot_x + 3, g.y + g.foot_y + 3),
        None => l.home,
    };
    let open = |x: i32, y: i32| DIRS.iter().any(|(dx, dy)| w.cell(x + dx, y + dy).is_some_and(|c| c.ground == Ground::Sky));
    for _ in 0..LAUNCH_TRIES {
        let x = area.0 + b.rand((area.2 - area.0).max(1) as usize) as i32;
        let y = area.1 + b.rand((area.3 - area.1).max(1) as usize) as i32;
        if w.cell_owner(x, y) != Some(l.me) || !w.linked_home(l.me, x, y) || !open(x, y) {
            continue;
        }
        // Outward, eight cells beyond.
        let (dx, dy) = DIRS.iter().copied().find(|&(dx, dy)| w.cell(x + dx, y + dy).is_some_and(|c| c.ground == Ground::Sky))?;
        return guide_bridge(w, l, b, (x + dx * 8, y + dy * 8));
    }
    None
}

/// `manageCarriers`: one transport a turn. One goes for a
/// fallen enemy Priest (`CAPTURE_ENEMY_PRIEST`) and takes him to the
/// Altar; the rest carry crystals from the geysers joined to home.
fn manage_carriers(w: &World, l: &Look, b: &mut Brain) -> Option<Command> {
    // The getter with its captive: to the Altar, else home.
    if let Some(g) = b.getter.and_then(|g| w.entities.get(&g)).filter(|g| !g.moving()) {
        if g.rider.and_then(|r| w.entities.get(&r)).is_some_and(|r| is_priest(w, r)) {
            if let Some(d) = l.dais {
                return order_onto(l, g, d, Job::Imprison(Some(d.id)));
            }
            if let Some(t) = l.temple.filter(|t| edge_dist(g, t) > NEAR) {
                return move_to(w, l, g, t);
            }
        } else if !matches!(g.job, Job::Capture(_)) {
            b.getter = None;
        }
    }
    let carriers: Vec<&Entity> = collectors_of(w, l.me).filter(|e| e.held_by.is_none()).collect();
    if carriers.is_empty() || l.now < b.act_at {
        return None;
    }
    b.carrier_idx = (b.carrier_idx + 1) % carriers.len();
    let c = carriers[b.carrier_idx];
    if c.moving() || matches!(c.job, Job::Capture(_)) || c.stunned {
        return None;
    }
    // A fallen enemy Priest: fetch him.
    if l.can("CAPTURE_ENEMY_PRIEST") && b.getter.is_none() && l.now >= b.getter_after {
        if let Some(ep) = l.enemy_priest.filter(|p| p.stunned && p.held_by.is_none()) {
            let reachable = rules_of(w, c).is_some_and(|r| r.flies) || w.graph_at(c.x, c.y) != 0 && w.graph_at(c.x, c.y) == w.graph_at(ep.x, ep.y);
            if reachable {
                b.getter = Some(c.id);
                return Some(Command { player: l.me, kind: CommandKind::Order { entity: c.id, x: ep.x, y: ep.y } });
            }
        }
    }
    if c.rider.and_then(|r| w.entities.get(&r)).is_some_and(|r| is_priest(w, r)) {
        if let Some(d) = l.dais {
            return order_onto(l, c, d, Job::Imprison(Some(d.id)));
        }
        let t = l.temple?;
        return (edge_dist(c, t) > NEAR).then(|| move_to(w, l, c, t)).flatten();
    }
    l.temple?;
    if c.cargo > 0 {
        return go_home(w, l, c);
    }
    if l.can("COLLECT_STORM_POWER") {
        let cg = w.graph_at(c.x, c.y);
        let from = l.temple.map_or(cell_of(c), cell_of);
        let g = w
            .entities
            .values()
            .filter(|g| rules_of(w, g).is_some_and(|r| r.kind == Kind::Geyser) && w.geyser_owner(g) == Some(l.me) && w.geyser_left(g.id) > 0 && !b.dangerous.contains(&g.id))
            .filter(|g| (g.y - 1..=g.y + g.foot_y).any(|y| (g.x - 1..=g.x + g.foot_x).any(|x| w.graph_at(x, y) == cg)))
            .min_by_key(|g| (dist2(cell_of(g), from), g.id));
        if let Some(g) = g {
            return order_onto(l, c, g, Job::Harvest(g.id));
        }
    }
    go_home(w, l, c)
}
