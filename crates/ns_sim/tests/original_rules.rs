//! Simulation driven by the original unit definitions from the CD.

use std::sync::Arc;

use ns_formats::{find_game_dir, GameData};
use ns_sim::*;
use ns_sim::world::{Entity, Ground};

fn rules() -> Option<Arc<Rules>> {
    let dir = find_game_dir()?;
    Some(Arc::new(Rules::from_data(&GameData::load(dir, &[]).ok()?)))
}

#[test]
fn original_stats_compile() {
    let Some(r) = rules() else { return };
    let c = r.get("raincannon").unwrap();
    assert_eq!(c.kind, Kind::Shooter);
    assert_eq!(c.cost, 600);
    assert_eq!(c.max_hp_milli, 600_000);
    assert_eq!(c.range, 28 * UNIT);
    assert_eq!(c.damage_per_tick, 20 * 1000 / TICK_HZ);
    assert_eq!((c.min_usage, c.max_usage), (20, 200));
    // Energy: given letters, or defaults from theme and level; missing
    // costs from level (type finalize).
    assert_eq!(r.get("rainbattery").unwrap().energy_letter(), Some('r'));
    assert_eq!(r.get("rainbattery").unwrap().mana, "s");
    assert_eq!(r.get("windvortex").unwrap().energy_letter(), Some('w'));
    assert_eq!(r.get("raincannon").unwrap().mana, "rs");
    assert_eq!(r.get("thunderarcher").unwrap().mana, "tts");
    assert_eq!(r.get("suncannon").unwrap().mana, "s");
    let archer = r.get("sunarcher").unwrap();
    assert_eq!((archer.cost, archer.mana.as_str()), (200, "s"), "the Sun Disc Thrower");
    assert_eq!(r.get("thunderarcher").unwrap().cost, 600);
    assert_eq!(r.get("windwalker").unwrap().mana, "w");
    assert_eq!(r.get("sunwalker").unwrap().cost, 0, "the Golem is free");
    assert_eq!(r.get("sunfactory").unwrap().mana, "", "Workshops need no Energy");
    assert!(r.get("sunfactory").unwrap().priest_built());
    assert_eq!(r.get("priest").unwrap().kind, Kind::Priest);
    assert_eq!(r.get("altar").unwrap().foot_x, 7);
    // 19 units (with the five whose cost follows their level: the Sun
    // Disc Thrower, Whirligig, Sun Fence, Thunder Disc Thrower and Thunder
    // Fence) and the 7 transports (Golem, Crystal Crab, Sail Skater, Bulf,
    // Balloon, Cloud Floater, Air Ship).
    assert_eq!(r.buildable().count(), 26, "buildable types with sprites on the CD");
    let golem = r.get("sunwalker").unwrap();
    assert!(golem.transport() && golem.buildable() && golem.cost == 0 && !golem.careful);
    assert!(r.get("rainwalker").unwrap().careful);
    assert!(r.get("sunballoon").unwrap().flies);
    assert_eq!(r.get("bulf").unwrap().turn, 90 * 1000 / TICK_HZ);
    assert!(r.get("altar").unwrap().priest_built() && r.get("rainvortex").unwrap().priest_built());
    // Defined in sunbattery.type but absent from _shapes.shp.
    assert!(!r.get("sunbattery").unwrap().buildable());
}

#[test]
fn ai_skirmish_with_original_rules() {
    let Some(r) = rules() else { return };
    let mut w = MatchSetup::skirmish(2024, 0, 2).build(r);
    let mut bridges = 0;
    let mut placed = 0;
    let mut shots = 0;
    let mut destroyed = 0;
    let mut rejected = Vec::new();
    let (mut made, mut crystals, mut priests) = (Vec::new(), 0, Vec::new());
    // Forty minutes: under the original's bridge scan the open ends of a
    // bridge crumble, so the way across takes a while.
    for _ in 0..TICK_HZ * 60 * 40 {
        let events = w.step(&[]);
        // Two computer players may choose overlapping pieces from the same
        // board in one step: the second is refused, as it would be between
        // players over the network.
        let raced = |by: u8| events.iter().any(|e| matches!(e, Event::BridgePlaced { player, .. } if *player != by));
        for e in events.clone() {
            match e {
                Event::Rejected { player, ref reason } if reason == "bridges go over open sky" && raced(player) => {}
                Event::BridgePlaced { .. } => bridges += 1,
                Event::Placed { .. } => placed += 1,
                Event::Fired { .. } => shots += 1,
                Event::Destroyed { .. } => destroyed += 1,
                Event::Rejected { reason, .. } => rejected.push(reason),
                Event::Produced { type_name, .. } => made.push(type_name),
                Event::CrystalDelivered { .. } => crystals += 1,
                Event::Stunned { .. } | Event::Captured { .. } | Event::Chained { .. } | Event::Sacrificed { .. } | Event::Freed { .. } => {
                    priests.push(format!("{:?}@{}", e, w.tick))
                }
                _ => {}
            }
        }
        if w.winner.is_some() {
            break;
        }
    }
    eprintln!("made {made:?} crystals {crystals} priests {priests:?} rejected {rejected:?}");
    eprintln!(
        "tick {} winner {:?} bridges {bridges} placed {placed} shots {shots} destroyed {destroyed} rejected {} power {:?}",
        w.tick,
        w.winner,
        rejected.len(),
        w.players.iter().map(|p| (p.storm_power, p.energy_supply, p.energy_demand)).collect::<Vec<_>>()
    );
    assert!(bridges > 10, "AIs extend bridges");
    assert!(placed > 4, "AIs build");
    assert!(shots > 0, "weapons fire");
    assert!(rejected.is_empty(), "AI only issues legal commands: {rejected:?}");
}

/// Every mission on the disc, played by AIs in every seat, must replay
/// bit-identically: lockstep multiplayer depends on it.
#[test]
fn missions_replay_identically() {
    let Some(dir) = find_game_dir() else { return };
    let data = GameData::load(dir, &[]).unwrap();
    let rules = Arc::new(Rules::from_data(&data));
    for name in data.missions() {
        let m = data.mission(&name, "english").unwrap();
        let run = || {
            let fort = m.get("loadFort").map(|f| f.trim_matches('"').to_string()).unwrap_or_else(|| name.clone());
            let mut setup = match data.fort(&fort) {
                Some(f) => MatchSetup::from_mission_fort(7, &m, &f.unwrap()),
                None => MatchSetup::from_mission(7, &m),
            };
            setup.players[0].ai = true;
            let mut w = setup.build(rules.clone());
            while w.winner.is_none() && w.tick < TICK_HZ as u64 * 60 * 3 {
                w.step(&[]);
            }
            (w.tick, w.checksum())
        };
        let (a, b) = (run(), run());
        assert_eq!(a, b, "mission {name} diverged between two runs");
    }
}

/// Every mission's fort becomes a board: each player gets a home island
/// with their priest on it, and the geysers stand on ground.
#[test]
fn mission_forts_build_boards() {
    let Some(dir) = find_game_dir() else { return };
    let data = GameData::load(dir, &[]).unwrap();
    let rules = Arc::new(Rules::from_data(&data));
    for name in data.missions().into_iter().chain(["tutorial1".to_string()]) {
        let Some(m) = data.mission(&name, "english") else { continue };
        let fort = m.get("loadFort").map(|f| f.trim_matches('"').to_string()).unwrap_or_else(|| name.clone());
        let Some(f) = data.fort(&fort) else { continue };
        let setup = MatchSetup::from_mission_fort(7, &m, &f.unwrap());
        let w = setup.build(rules.clone());
        let geysers: Vec<_> = w.entities.values().filter(|e| e.type_name.eq_ignore_ascii_case("geyser")).collect();
        // "Bridge the Gap" has none until its tutorial makes them; the demo
        // and "Enemy Territory" none at all (no `randGeysers`, no
        // `moreGeysers`, no geyser in the fort).
        let bare = ["tutorial1", "demostormrages", "enemyterritory"].contains(&name.as_str());
        assert_eq!(geysers.is_empty(), bare, "{name}: geysers");
        for g in &geysers {
            for y in g.y..g.y + g.foot_y {
                for x in g.x..g.x + g.foot_x {
                    assert_ne!(w.cell(x, y).unwrap().ground, Ground::Sky, "{name}: geyser at {},{} over the sky", g.x, g.y);
                }
            }
        }
        let human = &w.players[0];
        assert_ne!(human.home_island, u16::MAX, "{name}: the player has no home");
        eprintln!("{name}: {}x{} islands {} entities {} geysers {}", w.width, w.height, w.islands.len(), w.entities.len(), geysers.len());
    }
}

/// "Bridge the Gap" starts without geysers; its tutorial's step C puts
/// three around the player's home, each on an islet a bridge away.
#[test]
fn tutorial_geysers_need_bridges() {
    let Some(dir) = find_game_dir() else { return };
    let data = GameData::load(dir, &[]).unwrap();
    let rules = Arc::new(Rules::from_data(&data));
    let m = data.mission("tutorial1", "english").unwrap();
    let f = data.fort("BridgeTheGap").unwrap().unwrap();
    let is_geyser = |e: &&Entity| e.type_name.eq_ignore_ascii_case("geyser");
    for seed in 0..32 {
        let mut w = MatchSetup::from_mission_fort(seed, &m, &f).build(rules.clone());
        w.step(&[Command { player: 1, kind: CommandKind::Geysers }]);
        assert_eq!(w.entities.values().filter(is_geyser).count(), 3, "seed {seed}");
    }
    let mut w = MatchSetup::from_mission_fort(7, &m, &f).build(rules);
    assert_eq!(w.entities.values().filter(is_geyser).count(), 0);
    w.step(&[Command { player: 1, kind: CommandKind::Geysers }]);
    let geysers: Vec<Entity> = w.entities.values().filter(is_geyser).cloned().collect();
    assert_eq!(geysers.len(), 3);
    let home = w.players[0].home_island;
    for g in &geysers {
        let Ground::Island(i) = w.cell(g.x, g.y).unwrap().ground else { panic!("geyser over the sky") };
        assert_ne!(i, home, "on an islet of its own");
        assert_eq!(w.geyser_owner(g), None, "not attached until bridged");
    }
    assert_eq!(w.attached_geysers(1), 0);
}

/// "Bridge the Gap", pages D-F: a bridge out to a geyser, the priest sent
/// to it, and Storm Power comes in crystal by crystal (200 each) as he
/// carries them to the Wind Temple. The geyser pays nothing by itself.
#[test]
fn priest_harvests_on_bridge_the_gap() {
    use std::collections::VecDeque;
    let Some(dir) = find_game_dir() else { return };
    let data = GameData::load(dir, &[]).unwrap();
    let rules = Arc::new(Rules::from_data(&data));
    let m = data.mission("tutorial1", "english").unwrap();
    let f = data.fort("BridgeTheGap").unwrap().unwrap();
    let mut w = MatchSetup::from_mission_fort(7, &m, &f).build(rules);
    w.step(&[Command { player: 1, kind: CommandKind::Geysers }]);
    let geyser = w.entities.values().find(|e| e.type_name.eq_ignore_ascii_case("geyser")).unwrap().clone();
    // The shortest run of sky from the home island to the geyser's side
    // (an edge, not a corner, so that its last tile joins the geyser's
    // ground).
    let home = w.players[0].home_island;
    let on_home = |w: &World, x: i32, y: i32| w.cell(x, y).is_some_and(|c| c.ground == Ground::Island(home));
    let beside = |x: i32, y: i32| {
        let corner = (x == geyser.x - 1 || x == geyser.x + 3) && (y == geyser.y - 1 || y == geyser.y + 3);
        x >= geyser.x - 1 && y >= geyser.y - 1 && x <= geyser.x + 3 && y <= geyser.y + 3 && !corner
    };
    let mut from = std::collections::BTreeMap::new();
    let mut q = VecDeque::new();
    for y in 0..w.height {
        for x in 0..w.width {
            if on_home(&w, x, y) {
                q.push_back((x, y));
                from.insert((x, y), None);
            }
        }
    }
    let mut end = None;
    while let Some((x, y)) = q.pop_front() {
        if w.cell(x, y).unwrap().ground == Ground::Sky && beside(x, y) {
            end = Some((x, y));
            break;
        }
        for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
            let n = (x + dx, y + dy);
            if !from.contains_key(&n) && w.cell(n.0, n.1).is_some_and(|c| c.ground == Ground::Sky) {
                from.insert(n, Some((x, y)));
                q.push_back(n);
            }
        }
    }
    let mut at = end.expect("a way to the geyser");
    while let Some(Some(prev)) = from.get(&at) {
        w.lay_bridge_cell(at.0, at.1, 1);
        at = *prev;
    }
    w.step(&[]);
    assert_eq!(w.attached_geysers(1), 1);
    for _ in 0..TICK_HZ * 10 {
        w.step(&[]);
    }
    assert_eq!(w.players[0].storm_power, 0, "an attached geyser pays nothing by itself");
    let priest = w.entities.values().find(|e| e.owner == Some(1) && e.type_name.eq_ignore_ascii_case("priest")).unwrap().id;
    w.step(&[Command { player: 1, kind: CommandKind::Order { entity: priest, x: geyser.x + 1, y: geyser.y + 1 } }]);
    let mut first = None;
    for _ in 0..TICK_HZ * 300 {
        w.step(&[]);
        if first.is_none() && w.players[0].storm_power >= 200 {
            first = Some(w.tick);
        }
        if w.players[0].storm_power >= 600 {
            break;
        }
    }
    eprintln!("first crystal home at tick {first:?}, 600 at tick {}", w.tick);
    assert!(first.is_some(), "the priest brought a crystal home");
    assert!(w.players[0].storm_power >= 600, "and goes on bringing them");
    assert_eq!(w.players[0].storm_power % 200, 0);
}


/// A Whirligig base makes its first attacker 9 seconds after it stands and
/// a new one 2.8 seconds after one is lost; a Man o' War base its first
/// after 2.2 seconds and a new one 10 to 14 whole seconds and 2.2 after a
/// loss (`SunAviaryProcess`, `RainAviaryProcess`).
#[test]
fn aviaries_rebuild_on_their_own_time() {
    use ns_sim::world::{RAIN_LAUNCH, SUN_FIRST_LAUNCH, SUN_RELAUNCH};
    let Some(r) = rules() else { return };
    for (base, first) in [("sunaviary", SUN_FIRST_LAUNCH), ("rainaviary", RAIN_LAUNCH)] {
        let mut w = World::new(r.clone(), 60, 30, 5);
        let a = w.add_player("a", "blue", 1, 0, false);
        let b = w.add_player("b", "red", 2, 0, false);
        w.add_island(2, 2, 20, 20, Some(a));
        w.add_island(30, 2, 20, 20, Some(b));
        w.spawn("priest", Some(a), 3, 3);
        w.spawn("priest", Some(b), 45, 18);
        // Energy of every kind to build it with.
        for (g, x) in [("rainbattery", 3), ("rainbattery", 7), ("windbattery", 11)] {
            w.spawn(g, Some(a), x, 15);
        }
        let av = w.spawn(base, Some(a), 14, 8).unwrap();
        // As if just raised: it stands on the next tick.
        w.entities.get_mut(&av).unwrap().built_permille = 999;
        let flyer = |w: &World| w.entities.values().find(|e| e.base == Some(av)).map(|e| e.id);
        let mut t = 0;
        while flyer(&w).is_none() && t < 60 * ns_sim::TICK_HZ as i64 {
            w.step(&[]);
            t += 1;
        }
        assert!((first..=first + 2).contains(&t), "{base}: first attacker after {t} ticks, not {first}");
        let f = flyer(&w).unwrap();
        if base == "sunaviary" {
            // Nothing to attack (a Priest is never a target): its minute
            // has not started.
            for _ in 0..10 * ns_sim::TICK_HZ {
                w.step(&[]);
            }
            assert_eq!(w.entities[&f].fuel, ns_sim::world::FUEL, "an idle Whirligig burns no fuel");
        }
        w.remove_entity(f);
        let mut t = 0;
        while flyer(&w).is_none() && t < 60 * ns_sim::TICK_HZ as i64 {
            w.step(&[]);
            t += 1;
        }
        let hz = ns_sim::TICK_HZ as i64;
        if base == "sunaviary" {
            assert!((SUN_RELAUNCH..=SUN_RELAUNCH + 1).contains(&t), "a new Whirligig after {t} ticks");
        } else {
            assert!((10 * hz + RAIN_LAUNCH..=14 * hz + RAIN_LAUNCH + 1).contains(&t), "a new Man o' War after {t} ticks");
        }
    }
}

/// "An Aerial Attack Base builds and refuels its Aerial Attacker, and
/// rebuilds it when lost": the Whirligig flies to targets in the base's
/// range (never a transport), bombs them, and needs its base each minute.
#[test]
fn aviaries_launch_flyers() {
    let Some(r) = rules() else { return };
    let base = r.get("sunaviary").unwrap();
    assert_eq!(base.launches.as_deref().map(str::to_ascii_lowercase).as_deref(), Some("sunflyer"));
    let flyer = r.get("sunflyer").unwrap();
    assert!(flyer.flyer && flyer.flies && !flyer.buildable());
    let mut w = World::new(r.clone(), 60, 30, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 20, 20, Some(a));
    w.add_island(30, 2, 20, 20, Some(b));
    w.spawn("priest", Some(a), 3, 3);
    w.spawn("priest", Some(b), 45, 18);
    let aviary = w.spawn("sunaviary", Some(a), 14, 8).unwrap();
    let golem = w.spawn("sunwalker", Some(b), 33, 4).unwrap();
    let blocker = w.spawn("sunblocker", Some(b), 33, 10).unwrap();
    let hp = w.entities[&blocker].hp;
    let mut launched = None;
    let mut flight = Vec::new();
    for _ in 0..TICK_HZ * 30 {
        w.step(&[]);
        launched = launched.or_else(|| w.entities.values().find(|e| e.base == Some(aviary)).map(|e| e.id));
        if let Some(e) = launched.and_then(|f| w.entities.get(&f)).filter(|e| e.target == Some(blocker)) {
            if let Some(p) = e.fine().filter(|&p| flight.last() != Some(&p)) {
                flight.push(p);
            }
        }
    }
    let f = launched.expect("a Whirligig is made");
    // It flies straight at its target (`BaseFlyerProcess::process`), not
    // cell by cell.
    assert!(flight.len() > 10, "{flight:?}");
    let (p0, pn) = (flight[0], *flight.last().unwrap());
    let (vx, vy) = (pn.0 - p0.0, pn.1 - p0.1);
    let len = ((vx * vx + vy * vy) as f64).sqrt();
    assert!(vx != 0 && vy != 0 && vx.abs() != vy.abs(), "an oblique flight: {p0:?} to {pn:?}");
    let off = flight.iter().map(|p| ((p.0 - p0.0) * vy - (p.1 - p0.1) * vx).abs() as f64 / len).fold(0.0, f64::max);
    assert!(off <= UNIT as f64 / 16.0, "{off} off the line {p0:?} to {pn:?}: {flight:?}");
    assert!(w.entities.contains_key(&golem), "transports are never targeted");
    assert!(w.entities.get(&blocker).is_none_or(|e| e.hp < hp), "the blocker is bombed");
    // Out of fuel it flies home, where its base holds it while it sways,
    // then lets it go with a fresh minute.
    w.entities.get_mut(&f).unwrap().fuel = 1;
    let mut t = 0;
    while w.entities[&f].cooldown >= 0 && t < TICK_HZ * 30 {
        w.step(&[]);
        t += 1;
    }
    let at = w.entities[&f].center();
    let mut held = 0;
    while w.entities[&f].cooldown < 0 {
        assert_eq!(w.entities[&f].center(), at, "held at its base");
        w.step(&[]);
        held += 1;
    }
    assert_eq!(held, ns_sim::world::SUN_CATCH, "caught for 6.2 seconds");
    assert!(w.entities[&f].fuel >= ns_sim::world::FUEL - 2, "refuelled");
    // Without its base the Whirligig falls once its fuel is gone.
    w.remove_entity(aviary);
    for _ in 0..TICK_HZ * 61 {
        w.step(&[]);
    }
    assert!(!w.entities.contains_key(&f), "no base, no fuel");
}

/// Cannons fire down straight lanes (the Sun Cannon turns to any of four,
/// the Thunder Cannon only down the one it was aimed), the Crossbow within
/// its arc, the Vander Tower only at what flies; a tower in the line of
/// fire takes the shot; the Wind Tower's back and the Bulwark against air
/// take no damage.
#[test]
fn weapons_keep_their_lines_of_fire() {
    let Some(r) = rules() else { return };
    assert!(r.get("suncannon").unwrap().lanes() && !r.get("suncannon").unwrap().fixed_lane());
    assert!(r.get("thundercannon").unwrap().fixed_lane() && r.get("raincannon").unwrap().fixed_lane());
    assert!(r.get("thundercannon").unwrap().aimed && r.get("windarcher").unwrap().aimed && r.get("windblocker").unwrap().aimed);
    assert!(!r.get("sunarcher").unwrap().lanes());
    let setup = |w: &mut World| {
        let a = w.add_player("a", "blue", 1, 0, false);
        let b = w.add_player("b", "red", 2, 0, false);
        w.add_island(2, 2, 60, 60, Some(a));
        w.spawn("priest", Some(a), 3, 3);
        w.spawn("priest", Some(b), 60, 60);
        (a, b)
    };
    let mut w = World::new(r.clone(), 70, 70, 5);
    let (a, b) = setup(&mut w);
    let cannon = w.spawn("suncannon", Some(a), 20, 20).unwrap();
    // Diagonal: out of every lane.
    let off = w.spawn("sunblocker", Some(b), 30, 30).unwrap();
    assert!(w.aim(cannon).is_none(), "nothing in a lane");
    // East, in the lane.
    let east = w.spawn("sunarcher", Some(b), 30, 20).unwrap();
    let (t, _, _, facing) = w.aim(cannon).unwrap();
    assert_eq!((t, facing), (ns_sim::world::Target::Entity(east), 2));
    w.remove_entity(east);
    w.remove_entity(off);
    // A Thunder Cannon aimed north ignores what is east.
    let tc = w.spawn("thundercannon", Some(a), 20, 40).unwrap();
    w.entities.get_mut(&tc).unwrap().facing = 0;
    let e2 = w.spawn("sunarcher", Some(b), 30, 40).unwrap();
    assert!(w.aim(tc).map(|t| t.0) != Some(ns_sim::world::Target::Entity(e2)));
    w.entities.get_mut(&tc).unwrap().facing = 2;
    assert_eq!(w.aim(tc).map(|t| t.0), Some(ns_sim::world::Target::Entity(e2)));
    w.remove_entity(e2);
    w.remove_entity(tc);
    // The Crossbow aimed south shoots south, not north.
    let xb = w.spawn("windarcher", Some(a), 40, 20).unwrap();
    w.entities.get_mut(&xb).unwrap().facing = 4;
    let north = w.spawn("sunarcher", Some(b), 40, 12).unwrap();
    assert!(w.aim(xb).is_none(), "behind the Crossbow");
    w.entities.get_mut(&xb).unwrap().facing = 0;
    assert_eq!(w.aim(xb).map(|t| t.0), Some(ns_sim::world::Target::Entity(north)));
    // The Vander Tower fires on what flies only.
    let vt = w.spawn("thunderarcher", Some(a), 40, 8).unwrap();
    assert!(w.aim(vt).is_none());
    let balloon = w.spawn("sunballoon", Some(b), 44, 9).unwrap();
    assert_eq!(w.aim(vt).map(|t| t.0), Some(ns_sim::world::Target::Entity(balloon)));
    // A Disc Thrower's shot goes to the tower standing in its way.
    let mut w = World::new(r.clone(), 70, 70, 5);
    let (a, b) = setup(&mut w);
    let disc = w.spawn("sunarcher", Some(a), 20, 20).unwrap();
    let behind = w.spawn("sunarcher", Some(b), 26, 21).unwrap();
    let tower = w.spawn("sunblocker", Some(b), 23, 20).unwrap();
    let _ = behind;
    assert_eq!(w.aim(disc).map(|t| t.0), Some(ns_sim::world::Target::Entity(tower)));
}

/// `delayBetweenShots` (`GunProcess::fire`): the Sun
/// Cannon waits five seconds between shots, the Lightning Tower one; other
/// guns have none and fire as their animation comes round.
#[test]
fn guns_pause_between_shots() {
    let Some(r) = rules() else { return };
    let hz = ns_sim::TICK_HZ as i64;
    assert_eq!(r.get("suncannon").unwrap().shot_delay, 5 * hz);
    assert_eq!(r.get("thunderarcher").unwrap().shot_delay, hz);
    assert_eq!(r.get("sunarcher").unwrap().shot_delay, 0);
    let mut w = World::new(r.clone(), 70, 70, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 30, 60, Some(a));
    w.add_island(34, 2, 30, 60, Some(b));
    w.spawn("priest", Some(a), 3, 3);
    w.spawn("priest", Some(b), 60, 60);
    let cannon = w.spawn("suncannon", Some(a), 20, 20).unwrap();
    let disc = w.spawn("sunarcher", Some(a), 28, 40).unwrap();
    w.spawn("sunblocker", Some(b), 35, 20).unwrap();
    w.spawn("sunblocker", Some(b), 35, 40).unwrap();
    // Facing east, its target's way.
    w.entities.get_mut(&cannon).unwrap().facing = 2;
    w.step(&[]);
    // The Sun Cannon lets go at once, ends a frame (0.07 s) later, then
    // waits its five seconds.
    assert_eq!(w.entities[&cannon].cooldown, 1 + 5 * hz);
    // The Disc Thrower is still spinning up.
    assert_eq!(w.entities[&disc].cooldown, 0);
    assert!(w.entities[&disc].windup > 2 * hz);
    let shots = |w: &World| w.projectiles.iter().filter(|p| p.by == Some(disc)).count();
    let mut t = 1;
    while shots(&w) == 0 && t < 10 * hz {
        w.step(&[]);
        t += 1;
    }
    assert!((5 * hz / 2..=7 * hz / 2).contains(&t), "the disc leaves after {t} ticks");
    // Facing north, it first turns east: eleven steps of 0.2 seconds.
    let c2 = w.spawn("suncannon", Some(a), 20, 40).unwrap();
    w.entities.get_mut(&c2).unwrap().facing = 0;
    let fired = |w: &World| w.projectiles.iter().any(|p| p.by == Some(c2));
    let mut t = 0;
    while !fired(&w) && t < 10 * hz {
        w.step(&[]);
        t += 1;
    }
    assert_eq!(t, 11 * hz / 5 + 1, "turned and fired");
    // Each class's own pace.
    use ns_sim::world::{disc_spin, fire_animation};
    use ns_sim::world::DISC_REST;
    assert_eq!(fire_animation("thunderCannon", 0, -1, DISC_REST, hz), (70, 3, None));
    assert_eq!(fire_animation("windArcher", 0, -1, DISC_REST, hz), (16, 0, None));
    assert_eq!(fire_animation("thunderArcher", 0, -1, DISC_REST, hz), (0, 0, None));
    // An icicle every 0.24 seconds: five in 24 ticks.
    let mut carry = 0;
    let mut gaps = vec![];
    for _ in 0..5 {
        let (l, d, end) = fire_animation("rainCannon", 0, -1, carry, hz);
        gaps.push(l + d);
        carry = end.unwrap();
    }
    assert_eq!((gaps.iter().sum::<i64>(), carry), (24, 0), "{gaps:?}");
    for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1), (3, -2)] {
        let (l, d, end) = disc_spin(dx, dy, DISC_REST);
        assert!((54..=66).contains(&l) && (30..=120).contains(&d), "{dx},{dy}: {l} {d}");
        assert!((end - DISC_REST).abs() < 30_000, "comes to rest near 270: {end}");
        // Its arm: curled as it starts, flung out for the last half turn
        // and at the throw, 30 degrees short of the target's bearing,
        // curled again after, and at rest where the disc stops.
        use ns_sim::world::{angle_of, disc_pose};
        assert_eq!(disc_pose(dx, dy, DISC_REST, 0), (DISC_REST, false));
        assert!(!disc_pose(dx, dy, DISC_REST, 1).1);
        let (at, flung) = disc_pose(dx, dy, DISC_REST, l);
        assert!(flung, "{dx},{dy}: flung out at the throw");
        let off = (angle_of(dx, -dy) - 30_000 - at).rem_euclid(360_000);
        // Within the tick's turn it lets go on.
        assert!(off < 5_000 || off > 300_000, "{dx},{dy}: thrown at {at}");
        let flung_ticks = (1..=l).filter(|&t| disc_pose(dx, dy, DISC_REST, t).1).count() as i64;
        assert!((2..=l / 2).contains(&flung_ticks), "{dx},{dy}: flung {flung_ticks} of {l}");
        assert!(!disc_pose(dx, dy, DISC_REST, l + 1).1);
        assert_eq!(disc_pose(dx, dy, DISC_REST, l + d + 50), (end, false));
    }
}

/// A gun with nothing to shoot looks again in 0.4 to 0.6 seconds
/// (`GunProcess::process` state 1).
#[test]
fn idle_guns_look_again_shortly() {
    let Some(r) = rules() else { return };
    let hz = ns_sim::TICK_HZ as i64;
    let mut w = World::new(r.clone(), 70, 70, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 30, 60, Some(a));
    w.add_island(34, 2, 30, 60, Some(b));
    w.spawn("priest", Some(a), 3, 3);
    w.spawn("priest", Some(b), 60, 60);
    let guns: Vec<_> = (0..6).map(|i| w.spawn("sunarcher", Some(a), 4 + 4 * i, 20).unwrap()).collect();
    w.step(&[]);
    let waits: Vec<i64> = guns.iter().map(|g| w.entities[g].cooldown).collect();
    assert!(waits.iter().all(|c| (2 * hz / 5..3 * hz / 5).contains(c)), "{waits:?}");
    assert!(waits.iter().any(|&c| c != waits[0]), "drawn at random: {waits:?}");
}

/// The Crossbow swings through its twenty orientations, 0.1 seconds each,
/// the shorter way to its target, then winds back for 0.8 seconds
/// (`WindArcherRotateAnimProcess`).
#[test]
fn crossbow_turns_to_its_target() {
    use ns_sim::world::{compass, crossbow_orientation};
    assert_eq!(compass(0, -1), 0);
    assert_eq!(compass(1, 0), 90_000);
    assert_eq!(compass(0, 1), 180_000);
    assert_eq!(compass(-1, 0), 270_000);
    assert_eq!(crossbow_orientation(0), 0);
    assert_eq!(crossbow_orientation(80_000), 4);
    assert_eq!(crossbow_orientation(90_000), 5);
    assert_eq!(crossbow_orientation(350_000), 0);
    assert_eq!(crossbow_orientation(340_000), 19);
    assert_eq!(crossbow_orientation(compass(3, 1)), 6);
    let Some(r) = rules() else { return };
    let hz = ns_sim::TICK_HZ as i64;
    for (facing, turns) in [(2u8, 1), (0, 6)] {
        let mut w = World::new(r.clone(), 70, 70, 5);
        let a = w.add_player("a", "blue", 1, 0, false);
        let b = w.add_player("b", "red", 2, 0, false);
        w.add_island(2, 2, 30, 60, Some(a));
        w.add_island(34, 2, 30, 60, Some(b));
        w.spawn("priest", Some(a), 3, 3);
        w.spawn("priest", Some(b), 60, 60);
        let bow = w.spawn("windarcher", Some(a), 24, 48).unwrap();
        w.entities.get_mut(&bow).unwrap().facing = facing;
        let tower = w.spawn("sunblocker", Some(b), 35, 52).unwrap();
        let fired = |w: &World| w.projectiles.iter().any(|p| p.by == Some(bow));
        let mut t = 0;
        while !fired(&w) && t < 10 * hz {
            w.step(&[]);
            t += 1;
        }
        let aimed = w.entities[&bow].shot_at.clone();
        if facing == 2 {
            assert_eq!(aimed, Some(ns_sim::world::Target::Entity(tower)));
            assert_eq!(t, turns * hz / 10 + 4 * hz / 5 + 1, "turned {turns} and let go");
        } else {
            // Facing north, the tower is out of its arc.
            assert!(!fired(&w), "fired at {aimed:?}");
        }
    }
}

/// A tower placed nearer than what a gun is shooting at draws its fire
/// (`newBlocker`): a Disc Thrower that can reach it, a
/// cannon only if its lane already points that way. A tower farther off
/// than the target draws nothing.
#[test]
fn a_new_tower_draws_fire() {
    use ns_sim::world::Target;
    let Some(r) = rules() else { return };
    let mut w = World::new(r.clone(), 80, 80, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 70, 70, Some(a));
    w.spawn("priest", Some(a), 3, 3);
    w.spawn("priest", Some(b), 70, 70);
    let cannon = w.spawn("thundercannon", Some(a), 20, 50).unwrap();
    w.entities.get_mut(&cannon).unwrap().facing = 0;
    let far = w.spawn("sunarcher", Some(b), 20, 20).unwrap();
    let disc = w.spawn("sunarcher", Some(a), 50, 20).unwrap();
    let near = w.spawn("sunarcher", Some(b), 55, 20).unwrap();
    for g in [cannon, disc] {
        let t = w.aim(g).unwrap().0;
        w.entities.get_mut(&g).unwrap().shot_at = Some(t);
    }
    assert_eq!(w.entities[&cannon].shot_at, Some(Target::Entity(far)));
    assert_eq!(w.entities[&disc].shot_at, Some(Target::Entity(near)));
    // A tower in reach but farther than the Disc Thrower's target.
    let wide = w.spawn("sunblocker", Some(b), 54, 24).unwrap();
    w.new_blocker(wide);
    assert_eq!(w.entities[&disc].shot_at, Some(Target::Entity(near)));
    // Within four cells of it (`maxArcherRange`, 16, against the squared
    // distance), a tower draws an archer off anything but an Aerial
    // Attacker, even a little farther than its target.
    let close = w.spawn("sunblocker", Some(b), 48, 23).unwrap();
    w.new_blocker(close);
    assert_eq!(w.entities[&disc].shot_at, Some(Target::Entity(close)));
    w.remove_entity(close);
    w.remove_entity(wide);
    // An archer takes an Aerial Attacker in reach before what is nearer.
    let whirligig = w.spawn("sunflyer", Some(b), 56, 24).unwrap();
    assert_eq!(w.aim(disc).map(|t| t.0), Some(Target::Entity(whirligig)));
    // And a tower does not draw it off one nearer than itself.
    w.entities.get_mut(&disc).unwrap().shot_at = Some(Target::Entity(whirligig));
    let close = w.spawn("sunblocker", Some(b), 48, 23).unwrap();
    w.new_blocker(close);
    assert_eq!(w.entities[&disc].shot_at, Some(Target::Entity(close)), "13 < 26.5");
    w.entities.get_mut(&disc).unwrap().shot_at = Some(Target::Entity(whirligig));
    w.remove_entity(close);
    let w2 = w.spawn("sunflyer", Some(b), 52, 23).unwrap();
    w.entities.get_mut(&disc).unwrap().shot_at = Some(Target::Entity(w2));
    let close = w.spawn("sunblocker", Some(b), 48, 23).unwrap();
    w.new_blocker(close);
    assert_eq!(w.entities[&disc].shot_at, Some(Target::Entity(w2)));
    for e in [close, w2, whirligig] {
        w.remove_entity(e);
    }
    // In the Thunder Cannon's lane, nearer than its target.
    let t = w.spawn("sunblocker", Some(b), 20, 35).unwrap();
    w.new_blocker(t);
    assert_eq!(w.entities[&cannon].shot_at, Some(Target::Entity(t)));
    // Not a cannon whose lane points elsewhere.
    w.entities.get_mut(&cannon).unwrap().shot_at = Some(Target::Entity(far));
    w.entities.get_mut(&cannon).unwrap().facing = 2;
    w.new_blocker(t);
    assert_eq!(w.entities[&cannon].shot_at, Some(Target::Entity(far)));
}

/// Two fence posts in line make a field: the Barricade's stops enemy
/// shots, the Arc Spire's burns what stands in it, the Acid Barricade's
/// dissolves what moves into it.
#[test]
fn fence_posts_make_fields() {
    let Some(r) = rules() else { return };
    let mut w = World::new(r.clone(), 70, 70, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 60, 60, Some(a));
    w.spawn("priest", Some(a), 3, 3);
    w.spawn("priest", Some(b), 60, 60);
    w.spawn("sunfence", Some(a), 10, 10).unwrap();
    w.spawn("sunfence", Some(a), 10, 20).unwrap();
    // Out of line: no field.
    w.spawn("sunfence", Some(a), 20, 14).unwrap();
    let fields = w.fence_fields();
    assert_eq!(fields.len(), 1, "{fields:?}");
    // An enemy cannon east of the field fires at a target west of it.
    let target = w.spawn("sunblocker", Some(a), 2 + 3, 15).unwrap();
    let hp = w.entities[&target].hp;
    let (tx, ty) = w.entities[&target].center();
    w.projectiles.push(ns_sim::world::Projectile {
        owner: b,
        kind: "bolt".into(),
        x: 16 * UNIT,
        y: ty,
        tx,
        ty,
        target: ns_sim::world::Target::Entity(target),
        damage: 100_000,
        age: 0,
        air: false,
        split: false,
        by: None,
    });
    for _ in 0..TICK_HZ * 3 {
        w.step(&[]);
    }
    assert_eq!(w.entities[&target].hp, hp, "the field stopped the shot");
    // Arc Spires burn an enemy between them; Acid dissolves a walker.
    w.spawn("thunderfence", Some(a), 30, 30).unwrap();
    w.spawn("thunderfence", Some(a), 40, 30).unwrap();
    // (A walker: an enemy building on this island would fall.)
    let victim = w.spawn("bulf", Some(b), 35, 31).unwrap();
    let hp = w.entities[&victim].hp;
    w.step(&[]);
    assert!(w.entities[&victim].hp < hp, "the Arc Spire's pulse");
    w.spawn("rainfence", Some(a), 30, 45).unwrap();
    w.spawn("rainfence", Some(a), 30, 55).unwrap();
    let crab = w.spawn("rainwalker", Some(b), 31, 50).unwrap();
    w.step(&[]);
    assert!(!w.entities.contains_key(&crab), "dissolved");
}

/// The Ice Tower stands up again; the Crystal Crab on the move steals a
/// crystal; a Generator's Meltdown (multiplayer) hurts what is near and
/// drops bridges; a Dust Devil lasts ten seconds.
#[test]
fn unit_specialties() {
    let Some(r) = rules() else { return };
    let mut w = World::new(r.clone(), 70, 70, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 30, 30, Some(a));
    w.add_island(40, 2, 28, 30, Some(b));
    w.spawn("priest", Some(a), 3, 3);
    w.spawn("priest", Some(b), 60, 25);
    w.multiplayer = true;
    // Ice Tower.
    let tower = w.spawn("rainblocker", Some(a), 10, 10).unwrap();
    w.projectiles.push(ns_sim::world::Projectile {
        owner: b,
        kind: "bolt".into(),
        x: 0,
        y: 0,
        tx: 0,
        ty: 0,
        target: ns_sim::world::Target::Entity(tower),
        damage: i64::MAX / 4,
        age: 0,
        air: false,
        split: false,
        by: None,
    });
    w.step(&[]);
    assert!(!w.entities.contains_key(&tower));
    assert!(
        w.entities.values().any(|e| e.type_name.eq_ignore_ascii_case(ns_sim::world::GROWING_ICE_TOWER) && (e.x, e.y) == (10, 10)),
        "a Growing Ice Tower stands in its place"
    );
    for _ in 0..ns_sim::world::REGROW + 2 {
        w.step(&[]);
    }
    assert!(w.entities.values().any(|e| e.type_name.eq_ignore_ascii_case("rainBlocker") && (e.x, e.y) == (10, 10)), "it regrew");
    // Crab.
    let golem = w.spawn("sunwalker", Some(a), 20, 20).unwrap();
    w.entities.get_mut(&golem).unwrap().cargo = 200;
    let crab = w.spawn("rainwalker", Some(b), 21, 21).unwrap();
    w.entities.get_mut(&crab).unwrap().path = vec![(22, 22)];
    w.step(&[]);
    assert_eq!((w.entities[&crab].cargo, w.entities[&golem].cargo), (200, 0), "stolen");
    // Meltdown: 100 hit points to whatever is within
    // four cells plus half its width; not at half health or less.
    let gen = w.spawn("windbattery", Some(b), 50, 10).unwrap();
    let near = w.spawn("sunblocker", Some(b), 53, 10).unwrap();
    let far = w.spawn("sunblocker", Some(b), 57, 10).unwrap();
    let (hp, far_hp) = (w.entities[&near].hp, w.entities[&far].hp);
    let full = w.entities[&gen].hp;
    w.entities.get_mut(&gen).unwrap().hp = full / 2;
    assert!(!w.can_meltdown(gen), "at half health");
    w.step(&[Command { player: b, kind: CommandKind::Meltdown { entity: gen } }]);
    assert!(w.entities.contains_key(&gen));
    w.entities.get_mut(&gen).unwrap().hp = full;
    w.step(&[Command { player: b, kind: CommandKind::Meltdown { entity: gen } }]);
    assert!(!w.entities.contains_key(&gen));
    assert_eq!(hp - w.entities[&near].hp, ns_sim::world::MELTDOWN_DAMAGE.min(hp));
    assert_eq!(w.entities[&far].hp, far_hp, "out of reach");
    // Dust Devil.
    let maker = w.spawn("windaviary", Some(a), 15, 25).unwrap();
    let devil_of = |w: &World| w.entities.values().find(|e| e.base == Some(maker)).map(|e| e.id);
    w.step(&[]);
    let devil = devil_of(&w).expect("a Dust Devil");
    let mut lived = 1;
    while w.entities.contains_key(&devil) && lived < TICK_HZ * 30 {
        w.step(&[]);
        lived += 1;
    }
    let life = ns_sim::world::DEVIL_LIFE as u64;
    assert!((life..=life + 1).contains(&(lived as u64)), "a Dust Devil lasts twenty seconds ({lived})");
    // The next follows at once.
    w.step(&[]);
    w.step(&[]);
    let devil = devil_of(&w).filter(|d| *d != devil).expect("the next Dust Devil");
    // It has no hit points: nothing aims at it or harms it.
    assert!(!w.has_hp(&w.entities[&devil]));
    // It harms what it stands over, its own side's too.
    let own = w.spawn("sunblocker", Some(a), 20, 26).unwrap();
    let hp = w.entities[&own].hp;
    let mut hit = false;
    for _ in 0..ns_sim::world::DEVIL_CALL {
        let d = w.entities.get_mut(&devil).unwrap();
        (d.x, d.y) = (21, 27);
        w.step(&[]);
        hit |= w.entities[&own].hp < hp;
    }
    assert!(hit, "the Dust Devil harms what is under it");
}

/// The missions' ground is grown as the original grows it: every bridge
/// saved with a fort that reaches ground stands. (A few forts also hold
/// bridges hanging in the open sky; those fall.)
#[test]
fn mission_bridges_stand() {
    let Some(dir) = find_game_dir() else { return };
    let data = GameData::load(dir, &[]).unwrap();
    let rules = Arc::new(Rules::from_data(&data));
    for name in data.missions() {
        let Some(m) = data.mission(&name, "english") else { continue };
        let fort = m.get("loadFort").map(|f| f.trim_matches('"').to_string()).unwrap_or_else(|| name.clone());
        let Some(f) = data.fort(&fort) else { continue };
        let mut w = MatchSetup::from_mission_fort(7, &m, &f.unwrap()).build(rules.clone());
        let is_bridge = |w: &ns_sim::world::World, x: i32, y: i32| matches!(w.cell(x, y).map(|c| c.ground), Some(Ground::Bridge(_)));
        // The saved bridge cells joined to ground.
        let mut held = std::collections::BTreeSet::new();
        let mut q: Vec<(i32, i32)> = (0..w.height)
            .flat_map(|y| (0..w.width).map(move |x| (x, y)))
            .filter(|&(x, y)| matches!(w.cell(x, y).unwrap().ground, Ground::Island(_)))
            .collect();
        while let Some((x, y)) = q.pop() {
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                if is_bridge(&w, x + dx, y + dy) && held.insert((x + dx, y + dy)) {
                    q.push((x + dx, y + dy));
                }
            }
        }
        for _ in 0..40 {
            w.step(&[]);
        }
        let fell = held.iter().filter(|&&(x, y)| !is_bridge(&w, x, y)).count();
        assert_eq!(fell, 0, "{name}: {fell} of {} saved bridge cells fell", held.len());
    }
}

/// `cargo test --release -p ns_sim --test original_rules battle_speed -- --ignored --nocapture`
#[test]
#[ignore]
fn battle_speed() {
    let Some(r) = rules() else { return };
    let mut w = MatchSetup::skirmish(4, 0, 4).build(r);
    let t = std::time::Instant::now();
    for _ in 0..(TICK_HZ * 300) {
        w.step(&[]);
    }
    let bridges = w.cells.iter().filter(|c| matches!(c.ground, Ground::Bridge(..))).count();
    println!("300 s of a 4-AI battle in {:?}; {} entities, {} bridge cells, winner {:?}", t.elapsed(), w.entities.len(), bridges, w.winner);
}

/// A fallen Priest heals a sixth of his Hit Points every eight seconds
/// (`PriestType::regularCall`), but gets up at half
/// only while his side has a Temple.
#[test]
fn a_fallen_priest_heals_and_rises_by_his_temple() {
    let Some(r) = rules() else { return };
    let mut w = World::new(r, 40, 40, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 20, 20, Some(a));
    w.add_island(30, 30, 8, 8, Some(b));
    w.spawn("priest", Some(b), 31, 31);
    let p = w.spawn("priest", Some(a), 5, 5).unwrap();
    let e = w.entities.get_mut(&p).unwrap();
    e.hp = 20 * ns_sim::rules::MILLI;
    e.stunned = true;
    let period = 8 * TICK_HZ as usize;
    for _ in 0..period * 3 {
        w.step(&[]);
    }
    // 20, 36, then 52 would raise him: without a Temple he stays down.
    assert_eq!(w.entities[&p].hp, 36 * ns_sim::rules::MILLI);
    assert!(w.entities[&p].stunned);
    w.spawn("windVortex", Some(a), 10, 10).unwrap();
    for _ in 0..period {
        w.step(&[]);
    }
    assert_eq!(w.entities[&p].hp, 52 * ns_sim::rules::MILLI);
    assert!(!w.entities[&p].stunned, "up again past half");
}

/// Nimbians (`dude.type`): a Workshop destroyed by damage lets five out
/// (`populateOrFlee`), a tenth of a second apart; they
/// walk to the cell above the middle of their Temple (`getTopCenter`)
/// and go in. One Salvaged lets none out. An explosion within four cells
/// sets them alight; they burn out 7.2 seconds later. With no home
/// they look five times, two seconds apart, and are gone.
#[test]
fn nimbians_run_home_from_a_wreck() {
    let Some(r) = rules() else { return };
    assert_eq!(r.get("sunfactory").unwrap().dudes, 5);
    assert_eq!(r.get("windvortex").unwrap().dudes, 5);
    assert_eq!(r.get("suncannon").unwrap().dudes, 1);
    assert_eq!(r.get("sunballoon").unwrap().dudes, 2);
    assert_eq!(r.get("bulf").unwrap().dudes, 3);
    assert_eq!(r.get("sunwalker").unwrap().dudes, 0, "not the Golem");
    assert_eq!(r.get("windflyer").unwrap().dudes, 0);
    assert_eq!(r.get("sunflyer").unwrap().dudes, 1);
    assert!(r.get("rainvortex").unwrap().home && r.get("outpost").unwrap().home && r.get("residence").unwrap().home);
    assert!(!r.get("sunfactory").unwrap().home);
    let hz = TICK_HZ as u64;
    let setup = || {
        let mut w = World::new(r.clone(), 70, 70, 5);
        let a = w.add_player("a", "blue", 1, 0, false);
        let b = w.add_player("b", "red", 2, 0, false);
        w.add_island(2, 2, 50, 50, Some(a));
        w.add_island(56, 56, 10, 10, Some(b));
        w.spawn("priest", Some(a), 3, 3);
        w.spawn("priest", Some(b), 60, 60);
        (w, a, b)
    };
    let (mut w, a, b) = setup();
    let temple = w.spawn("rainvortex", Some(a), 10, 10).unwrap();
    assert_eq!(w.door_of(temple), Some((14, 9)), "above the middle column");
    let shop = w.spawn("sunfactory", Some(a), 30, 30).unwrap();
    w.harm(shop, i64::MAX / 4, Some(b));
    assert!(!w.entities.contains_key(&shop));
    assert_eq!(w.dudes.len(), 5);
    for d in &w.dudes {
        let (x, y) = d.cell();
        assert!((30..37).contains(&x) && (30..36).contains(&y), "out of its footprint: {:?}", (x, y));
    }
    w.step(&[]);
    assert_eq!(w.dudes.iter().filter(|d| d.moving()).count(), 1, "one at a time");
    let mut t = 0;
    while !w.dudes.is_empty() && t < 60 * hz {
        w.step(&[]);
        t += 1;
    }
    assert!(w.dudes.is_empty(), "all home");
    // Some thirty cells of way at a cell and a half a second.
    assert!(t > 15 * hz && t < 30 * hz, "home in {t} ticks");

    // Burning: they run, and burn out at seven seconds.
    let shop = w.spawn("sunfactory", Some(a), 30, 30).unwrap();
    w.harm(shop, i64::MAX / 4, Some(b));
    w.step(&[]);
    w.kaboom(33, 33);
    assert!(w.dudes.iter().all(|d| d.burning()));
    let mut t = 0;
    while !w.dudes.is_empty() && t < 20 * hz {
        w.step(&[]);
        t += 1;
    }
    assert!(w.dudes.is_empty());
    // Five seconds, then eleven looks a fifth of a second apart; at
    // twice the pace they are still short of home.
    assert_eq!(t, 5 * hz + 11 * hz / 5 + 1, "burned {t} ticks");

    // Far off, an explosion does nothing.
    let shop = w.spawn("sunfactory", Some(a), 30, 30).unwrap();
    w.harm(shop, i64::MAX / 4, Some(b));
    w.kaboom(40, 40);
    assert!(w.dudes.iter().all(|d| !d.burning()));
    w.dudes.clear();

    // No home: five looks, two seconds apart.
    let (mut w, a, b) = setup();
    let shop = w.spawn("sunfactory", Some(a), 30, 30).unwrap();
    w.harm(shop, i64::MAX / 4, Some(b));
    let mut t = 0;
    while !w.dudes.is_empty() && t < 30 * hz {
        w.step(&[]);
        t += 1;
    }
    assert_eq!(t, 5 * 2 * hz + 4 * hz / 10 + 1, "the last out looked five times, and went");

    // More than twenty about: half as many; one from a cannon becomes
    // none. At most thirty.
    let (mut w, a, b) = setup();
    for k in 0..6 {
        let s = w.spawn("sunfactory", Some(a), 5 + 8 * k, 30).unwrap();
        w.harm(s, i64::MAX / 4, Some(b));
    }
    assert_eq!(w.dudes.len(), 27, "five at a time up to 25, then half of five");
    let c = w.spawn("suncannon", Some(a), 30, 5).unwrap();
    w.harm(c, i64::MAX / 4, Some(b));
    assert_eq!(w.dudes.len(), 27);
    for k in 0..2 {
        let s = w.spawn("sunfactory", Some(a), 5 + 8 * k, 40).unwrap();
        w.harm(s, i64::MAX / 4, Some(b));
    }
    assert_eq!(w.dudes.len(), ns_sim::dudes::DUDE_CAP);
}

/// A carrier sent to a geyser or home walks to the middle of the side of
/// its footprint that faces it (`CarrierType::goToGeyser` and `goToHome`
/// with `BoardCoordRect::getClosestPoint`), a cell of its walkable edge.
#[test]
fn carriers_make_for_the_facing_side() {
    let Some(r) = rules() else { return };
    let mut w = World::new(r.clone(), 60, 60, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    w.add_island(2, 2, 50, 50, Some(a));
    let temple = w.spawn("rainvortex", Some(a), 10, 10).unwrap();
    // Eight by six: columns 10..=17, rows 10..=15.
    assert_eq!(w.facing_side(temple, 13, 2), Some((14, 10)), "from the north, the top's middle");
    assert_eq!(w.facing_side(temple, 30, 12), Some((17, 13)), "from the east");
    assert_eq!(w.facing_side(temple, 2, 12), Some((10, 13)), "from the west");
    assert_eq!(w.facing_side(temple, 13, 30), Some((14, 15)), "from the south");
    // On a tie the north or south side.
    assert_eq!(w.facing_side(temple, 30, 30), Some((14, 15)));
    let geyser = w.spawn("geyser", None, 30, 30).unwrap();
    let g = &w.entities[&geyser];
    assert_eq!(w.facing_side(geyser, 31, 20), Some((g.x + g.foot_x / 2, g.y)));
}

/// No fort on the disc holds a badge (the original's only means of adding
/// an island, in the mission editor): each `Badges` section is one zero
/// byte, so every fort keeps the territory it was made with.
#[test]
fn disc_forts_hold_no_badges() {
    let Some(dir) = find_game_dir() else { return };
    let data = GameData::load(dir, &[]).unwrap();
    let names: Vec<String> = data.vfs.list().into_iter().filter_map(|p| p.strip_prefix("d/").and_then(|n| n.strip_suffix(".fort")).map(str::to_string)).collect();
    assert_eq!(names.len(), 23, "{names:?}");
    for name in names {
        let fort = data.fort(&name).unwrap().unwrap();
        assert_eq!(fort.section("Badges"), &[0u8][..], "{name}");
    }
}

/// The released `setup.cfg` has `superAlly = 1`: allies share Energy and
/// ground.
#[test]
fn the_disc_turns_super_ally_on() {
    let Some(dir) = find_game_dir() else { return };
    let data = GameData::load(dir, &[]).unwrap();
    assert_eq!(data.setup_value("superAlly").as_deref(), Some("1"));
    assert_eq!(data.setup_value("cursorSnapToGrid").as_deref(), Some("1"), "quotes taken off");
    assert!(Rules::from_data(&data).super_ally);
}

/// "You may Salvage any unit": a Workshop (Tutorial 4 salvages one to make
/// room for the Altar) and a Temple go too, a quarter back; the Priest and
/// his Altar stay.
#[test]
fn workshops_and_temples_can_be_salvaged() {
    let Some(r) = rules() else { return };
    for t in ["sunfactory", "rainfactory", "windfactory", "thunderfactory", "outpost", "windvortex", "suncannon"] {
        assert!(r.get(t).unwrap().salvageable(), "{t}");
    }
    for t in ["priest", "altar", "dais"] {
        assert!(r.get(t).is_none_or(|u| !u.salvageable()), "{t}");
    }
    let mut w = World::new(r.clone(), 70, 70, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    w.add_island(2, 2, 50, 50, Some(a));
    let priest = w.spawn("priest", Some(a), 3, 3).unwrap();
    let shop = w.spawn("sunfactory", Some(a), 30, 30).unwrap();
    let temple = w.spawn("windvortex", Some(a), 10, 10).unwrap();
    for id in [shop, temple] {
        w.entities.get_mut(&id).unwrap().built_permille = 1000;
    }
    w.step(&[]);
    for (id, gain) in [(shop, r.get("sunfactory").unwrap().cost / 4), (temple, r.get("windvortex").unwrap().cost / 4)] {
        assert_eq!(w.salvage_value(id), gain);
        let before = w.player(a).unwrap().storm_power;
        w.step(&[Command { player: a, kind: CommandKind::Sell { entity: id } }]);
        assert!(!w.entities.contains_key(&id));
        assert_eq!(w.player(a).unwrap().storm_power, before + gain);
    }
    w.step(&[Command { player: a, kind: CommandKind::Sell { entity: priest } }]);
    assert!(w.entities.contains_key(&priest), "the Priest is not for sale");
}

/// A captive chained on an Altar, its Priest sent there by a click on it:
/// he walks round to his places and the runes are raised.
#[test]
fn a_priest_sent_to_his_altar_begins_the_rite() {
    let Some(r) = rules() else { return };
    let mut w = World::new(r.clone(), 70, 70, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 50, 50, Some(a));
    w.add_island(56, 56, 10, 10, Some(b));
    let pa = w.spawn("priest", Some(a), 30, 24).unwrap();
    let pb = w.spawn("priest", Some(b), 60, 60).unwrap();
    let altar = w.spawn("altar", Some(a), 20, 20).unwrap();
    w.entities.get_mut(&altar).unwrap().built_permille = 1000;
    let (px, py) = w.platform(altar).unwrap();
    {
        let c = w.entities.get_mut(&pb).unwrap();
        c.stunned = true;
        c.held_by = Some(altar);
        c.x = px;
        c.y = py;
    }
    w.step(&[]);
    for (x, y) in [(px, py), (px, py - 2), (20, 20), (26, 26)] {
        let mut t = w.clone();
        t.step(&[Command { player: a, kind: CommandKind::Order { entity: pa, x, y } }]);
        assert_eq!(t.entities[&pa].job, ns_sim::world::Job::Attend(altar), "a click at ({x}, {y})");
        let mut began = false;
        for _ in 0..TICK_HZ * 30 {
            t.step(&[]);
            if t.entities[&altar].ritual > 0 {
                began = true;
                break;
            }
        }
        let p = &t.entities[&pa];
        assert!(began, "the rite begins (click at ({x}, {y}); Priest at ({}, {}), chant cell {:?})", p.x, p.y, t.chant_cell(altar));
    }
}

/// Nothing invisible on the board: every cell that names a unit has that
/// unit on it, through a long AI battle.
#[test]
fn no_cell_names_a_unit_not_there() {
    let Some(r) = rules() else { return };
    for seed in [2024u64, 7, 99] {
        let mut w = MatchSetup::skirmish(seed, 0, 2).build(r.clone());
        let mut first: Option<(u64, Vec<(i32, i32, u32, &'static str)>)> = None;
        for _ in 0..TICK_HZ * 60 * 25 {
            w.step(&[]);
            if w.tick % 10 == 0 && first.is_none() {
                let bad = w.stale_cells();
                if !bad.is_empty() {
                    let info: Vec<_> = bad.iter().take(5).map(|&(x, y, id, why)| (x, y, id, why)).collect();
                    for &(x, y, id, why) in &info {
                        let e = w.entities.get(&id).map(|e| format!("{} at ({}, {}) job {:?} held {:?} path {:?}", e.type_name, e.x, e.y, e.job, e.held_by, e.path.iter().rev().take(3).collect::<Vec<_>>()));
                        eprintln!("seed {seed} tick {}: ({x}, {y}) {why}: {id} {e:?}", w.tick);
                    }
                    first = Some((w.tick, info));
                }
            }
            if w.winner.is_some() {
                break;
            }
        }
        assert!(first.is_none(), "seed {seed}: {first:?}");
    }
}

/// A tower still going up neither takes a shot across it nor draws fire:
/// only a finished one does.
#[test]
fn an_unfinished_tower_shields_nothing() {
    use ns_sim::world::Target;
    let Some(r) = rules() else { return };
    let mut w = World::new(r.clone(), 80, 80, 5);
    let a = w.add_player("a", "blue", 1, 0, false);
    let b = w.add_player("b", "red", 2, 0, false);
    w.add_island(2, 2, 70, 70, Some(a));
    w.spawn("priest", Some(a), 3, 3);
    w.spawn("priest", Some(b), 70, 70);
    let disc = w.spawn("sunarcher", Some(a), 50, 20).unwrap();
    // An Aerial Attacker, which an archer takes before what is nearer.
    let target = w.spawn("sunflyer", Some(b), 58, 21).unwrap();
    let tower = w.spawn("sunblocker", Some(b), 54, 20).unwrap();
    w.entities.get_mut(&tower).unwrap().built_permille = 0;
    assert_eq!(w.aim(disc).map(|t| t.0), Some(Target::Entity(target)), "shot past the tower going up");
    w.entities.get_mut(&disc).unwrap().shot_at = Some(Target::Entity(target));
    w.new_blocker(tower);
    assert_eq!(w.entities[&disc].shot_at, Some(Target::Entity(target)));
    w.entities.get_mut(&tower).unwrap().built_permille = 1000;
    assert_eq!(w.aim(disc).map(|t| t.0), Some(Target::Entity(tower)), "finished, it takes the shot");
}
