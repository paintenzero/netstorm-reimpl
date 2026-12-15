//! Deterministic NetStorm simulation: islands, bridges, storm power,
//! energy, weapons and priests. No rendering, no I/O: the same commands at
//! the same ticks give the same world on every machine.

pub mod ai;
pub mod brain;
pub mod bridge;
pub mod battlemap;
pub mod dudes;
pub mod fortmap;
pub mod mapgen;
pub mod rng;
pub mod rules;
pub mod world;

pub use fortmap::MissionMap;
pub use mapgen::{Kept, Knowledge, MatchSetup, PlayerSetup};
pub use rules::{Kind, Rules, UnitRules, TICK_HZ, UNIT};
pub use world::{Command, CommandKind, Event, Ground, PlayerId, World};

/// Compact binary encoding of commands for the network layer.
pub mod codec {
    use super::{Command, CommandKind};

    pub fn encode(c: &Command, out: &mut Vec<u8>) {
        out.push(c.player);
        match &c.kind {
            CommandKind::Build { type_name, x, y, facing } => {
                out.push(1);
                out.extend_from_slice(&(*x as i16).to_le_bytes());
                out.extend_from_slice(&(*y as i16).to_le_bytes());
                out.push(*facing);
                out.push(type_name.len() as u8);
                out.extend_from_slice(type_name.as_bytes());
            }
            CommandKind::Bridge { slot, x, y, rotation } => {
                out.push(2);
                out.push(*slot);
                out.extend_from_slice(&(*x as i16).to_le_bytes());
                out.extend_from_slice(&(*y as i16).to_le_bytes());
                out.push(*rotation);
            }
            CommandKind::Produce { type_name } => {
                out.push(5);
                out.push(type_name.len() as u8);
                out.extend_from_slice(type_name.as_bytes());
            }
            CommandKind::Sell { entity } => {
                out.push(3);
                out.extend_from_slice(&entity.to_le_bytes());
            }
            CommandKind::Surrender => out.push(4),
            CommandKind::Chat { to, text } => {
                out.push(6);
                out.extend_from_slice(&to.to_le_bytes());
                let mut n = text.len().min(255);
                while !text.is_char_boundary(n) {
                    n -= 1;
                }
                let b = &text.as_bytes()[..n];
                out.push(b.len() as u8);
                out.extend_from_slice(b);
            }
            CommandKind::Ally { with, on } => {
                out.push(7);
                out.push(*with);
                out.push(*on as u8);
            }
            CommandKind::Send { to, amount } => {
                out.push(8);
                out.push(*to);
                out.extend_from_slice(&(*amount as i32).to_le_bytes());
            }
            CommandKind::Draw { on } => {
                out.push(9);
                out.push(*on as u8);
            }
            CommandKind::Geysers => out.push(10),
            CommandKind::Order { entity, x, y } => {
                out.push(11);
                out.extend_from_slice(&entity.to_le_bytes());
                out.extend_from_slice(&(*x as i16).to_le_bytes());
                out.extend_from_slice(&(*y as i16).to_le_bytes());
            }
            CommandKind::Drop { entity } => {
                out.push(12);
                out.extend_from_slice(&entity.to_le_bytes());
            }
            CommandKind::Release { entity } => {
                out.push(13);
                out.extend_from_slice(&entity.to_le_bytes());
            }
            CommandKind::Raise { type_name, x, y } => {
                out.push(14);
                out.extend_from_slice(&(*x as i16).to_le_bytes());
                out.extend_from_slice(&(*y as i16).to_le_bytes());
                out.push(type_name.len() as u8);
                out.extend_from_slice(type_name.as_bytes());
            }
            CommandKind::Slot { workshop, type_name } => {
                out.push(15);
                out.extend_from_slice(&workshop.to_le_bytes());
                out.push(type_name.len() as u8);
                out.extend_from_slice(type_name.as_bytes());
            }
            CommandKind::Upgrade { workshop } => {
                out.push(16);
                out.extend_from_slice(&workshop.to_le_bytes());
            }
            CommandKind::Cast { entity } => {
                out.push(17);
                out.extend_from_slice(&entity.to_le_bytes());
            }
            CommandKind::Pray { entity } => {
                out.push(18);
                out.extend_from_slice(&entity.to_le_bytes());
            }
            CommandKind::Meltdown { entity } => {
                out.push(20);
                out.extend_from_slice(&entity.to_le_bytes());
            }
            CommandKind::Reward { tech } => {
                out.push(19);
                out.push(tech.len() as u8);
                out.extend_from_slice(tech.as_bytes());
            }
        }
    }

    pub fn decode(d: &[u8], at: &mut usize) -> Option<Command> {
        let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
            let s = d.get(*at..*at + n)?;
            *at += n;
            Some(s)
        };
        let player = take(at, 1)?[0];
        let tag = take(at, 1)?[0];
        let i16_ = |at: &mut usize| -> Option<i32> {
            let b = d.get(*at..*at + 2)?;
            *at += 2;
            Some(i16::from_le_bytes([b[0], b[1]]) as i32)
        };
        let kind = match tag {
            1 => {
                let x = i16_(at)?;
                let y = i16_(at)?;
                let facing = take(at, 1)?[0];
                let n = take(at, 1)?[0] as usize;
                let name = String::from_utf8(take(at, n)?.to_vec()).ok()?;
                CommandKind::Build { type_name: name, x, y, facing }
            }
            2 => {
                let slot = take(at, 1)?[0];
                let x = i16_(at)?;
                let y = i16_(at)?;
                CommandKind::Bridge { slot, x, y, rotation: take(at, 1)?[0] }
            }
            5 => {
                let n = take(at, 1)?[0] as usize;
                CommandKind::Produce { type_name: String::from_utf8(take(at, n)?.to_vec()).ok()? }
            }
            3 => {
                let b = take(at, 4)?;
                CommandKind::Sell { entity: u32::from_le_bytes([b[0], b[1], b[2], b[3]]) }
            }
            4 => CommandKind::Surrender,
            6 => {
                let b = take(at, 4)?;
                let to = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let n = take(at, 1)?[0] as usize;
                CommandKind::Chat { to, text: String::from_utf8_lossy(take(at, n)?).into_owned() }
            }
            7 => {
                let b = take(at, 2)?;
                CommandKind::Ally { with: b[0], on: b[1] != 0 }
            }
            8 => {
                let to = take(at, 1)?[0];
                let b = take(at, 4)?;
                CommandKind::Send { to, amount: i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64 }
            }
            9 => CommandKind::Draw { on: take(at, 1)?[0] != 0 },
            10 => CommandKind::Geysers,
            11 => {
                let b = take(at, 4)?;
                let entity = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                CommandKind::Order { entity, x: i16_(at)?, y: i16_(at)? }
            }
            12 | 13 => {
                let b = take(at, 4)?;
                let entity = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                if tag == 12 {
                    CommandKind::Drop { entity }
                } else {
                    CommandKind::Release { entity }
                }
            }
            14 => {
                let x = i16_(at)?;
                let y = i16_(at)?;
                let n = take(at, 1)?[0] as usize;
                let name = String::from_utf8(take(at, n)?.to_vec()).ok()?;
                CommandKind::Raise { type_name: name, x, y }
            }
            15 => {
                let b = take(at, 4)?;
                let workshop = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let n = take(at, 1)?[0] as usize;
                CommandKind::Slot { workshop, type_name: String::from_utf8(take(at, n)?.to_vec()).ok()? }
            }
            16 => {
                let b = take(at, 4)?;
                CommandKind::Upgrade { workshop: u32::from_le_bytes([b[0], b[1], b[2], b[3]]) }
            }
            19 => {
                let n = take(at, 1)?[0] as usize;
                CommandKind::Reward { tech: String::from_utf8(take(at, n)?.to_vec()).ok()? }
            }
            17 | 18 | 20 => {
                let b = take(at, 4)?;
                let entity = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                match tag {
                    17 => CommandKind::Cast { entity },
                    18 => CommandKind::Pray { entity },
                    _ => CommandKind::Meltdown { entity },
                }
            }
            _ => return None,
        };
        Some(Command { player, kind })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::Job;
    use std::sync::Arc;

    #[test]
    fn codec_round_trip() {
        let cmds = vec![
            Command { player: 1, kind: CommandKind::Build { type_name: "sunCannon".into(), x: 12, y: -3, facing: 0 } },
            Command { player: 2, kind: CommandKind::Bridge { slot: 1, x: 4, y: 5, rotation: 3 } },
            Command { player: 2, kind: CommandKind::Produce { type_name: "rainCannon".into() } },
            Command { player: 3, kind: CommandKind::Sell { entity: 77 } },
            Command { player: 4, kind: CommandKind::Surrender },
            Command { player: 2, kind: CommandKind::Chat { to: 0b1010, text: "allies: hold the line".into() } },
            Command { player: 3, kind: CommandKind::Ally { with: 1, on: true } },
            Command { player: 1, kind: CommandKind::Send { to: 3, amount: 1000 } },
            Command { player: 2, kind: CommandKind::Draw { on: true } },
            Command { player: 1, kind: CommandKind::Geysers },
            Command { player: 3, kind: CommandKind::Order { entity: 77, x: -3, y: 40 } },
            Command { player: 2, kind: CommandKind::Drop { entity: 9 } },
            Command { player: 2, kind: CommandKind::Release { entity: 10 } },
            Command { player: 1, kind: CommandKind::Raise { type_name: "altar".into(), x: 30, y: 2 } },
            Command { player: 2, kind: CommandKind::Slot { workshop: 77, type_name: "sunArcher".into() } },
            Command { player: 3, kind: CommandKind::Upgrade { workshop: 78 } },
            Command { player: 1, kind: CommandKind::Cast { entity: 79 } },
            Command { player: 4, kind: CommandKind::Pray { entity: 80 } },
            Command { player: 4, kind: CommandKind::Meltdown { entity: 81 } },
            Command { player: 2, kind: CommandKind::Reward { tech: "sunCannon".into() } },
        ];
        let mut buf = Vec::new();
        for c in &cmds {
            codec::encode(c, &mut buf);
        }
        let mut at = 0;
        let back: Vec<Command> = std::iter::from_fn(|| codec::decode(&buf, &mut at)).collect();
        assert_eq!(back, cmds);
    }

    #[test]
    fn ai_match_is_deterministic_and_finishes() {
        let rules = Arc::new(Rules::builtin());
        let run = || {
            let mut w = MatchSetup::skirmish(42, 0, 2).build(rules.clone());
            let mut sums = Vec::new();
            for _ in 0..(TICK_HZ as usize * 60 * 8) {
                w.step(&[]);
                if w.tick % 100 == 0 {
                    sums.push(w.checksum());
                }
                if w.winner.is_some() {
                    break;
                }
            }
            (sums, w.tick, w.winner)
        };
        let a = run();
        let b = run();
        assert_eq!(a, b, "identical inputs must give identical states");
    }

    #[test]
    fn ai_remembers_who_shoots_its_buildings() {
        let rules = Arc::new(Rules::builtin());
        let mut w = MatchSetup::skirmish(42, 0, 2).build(rules.clone());
        // Player 2's Priest stands in for a shooter at player 1's buildings.
        let shooter = w.entities.values().find(|e| e.owner == Some(2)).map(|e| e.id).unwrap();
        w.ai_reports.push((1, shooter));
        w.tick = 10_000;
        let _ = ai::think(&mut w);
        let a = w.player(1).unwrap().ai.as_ref().unwrap();
        assert_eq!(a.brain.hated, vec![shooter]);
        // Without the abilities, nothing is kept.
        let mut p = a.params.clone();
        p.set_abilities("!FOCUS_ON_THINGS_THAT_ATTACK_BUILDINGS;!BUILD_BLOCKERS_WHEN_BUILDINGS_HARMED");
        let mut w = MatchSetup::skirmish(42, 0, 2).build(rules.clone());
        w.set_ai_params(1, &p);
        w.ai_reports.push((1, shooter));
        w.tick = 10_000;
        let _ = ai::think(&mut w);
        let a = w.player(1).unwrap().ai.as_ref().unwrap();
        assert!(a.brain.hated.is_empty() && !a.brain.want_blocker);
        // Nor does it bridge to the enemy Temple without
        // ATTACH_TO_ENEMY_ISLAND (`attachedToEnemy` says it is joined).
        p.set_abilities("!ATTACH_TO_ENEMY_ISLAND");
        p.geyser_attachments = 0;
        let mut w = MatchSetup::skirmish(42, 0, 2).build(rules);
        w.set_ai_params(1, &p);
        for _ in 0..TICK_HZ as usize * 60 {
            w.step(&[]);
            assert_ne!(w.player(1).unwrap().ai.as_ref().unwrap().brain.mode, 1, "no bridges towards the enemy");
        }
    }

    #[test]
    fn alliances_gifts_and_chat() {
        let rules = Arc::new(Rules::builtin());
        let mut w = World::new(rules, 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 5000, false);
        let b = w.add_player("b", "red", 1, 500, false);
        let c = w.add_player("c", "green", 1, 0, false);
        assert!(w.allied(b, c), "one team starts allied");
        assert!(!w.allied(a, b));
        let cmd = |player, kind| Command { player, kind };
        let ev = w.step(&[cmd(a, CommandKind::Ally { with: b, on: true })]);
        assert!(ev.contains(&Event::AllianceRequested { from: a, to: b }), "{ev:?}");
        assert!(!w.is_enemy(a, b) && w.is_enemy(b, a), "one-way: only a holds fire");
        assert!(w.winner.is_none());
        let ev = w.step(&[cmd(b, CommandKind::Ally { with: a, on: true })]);
        assert!(ev.contains(&Event::AllianceComplete { a: b, b: a }), "{ev:?}");
        assert!(!w.allied(a, c), "c has not agreed");
        w.step(&[cmd(a, CommandKind::Ally { with: c, on: true }), cmd(c, CommandKind::Ally { with: a, on: true })]);
        assert!(w.winner.is_some() && w.victorious(a) && w.victorious(c), "everyone allied ends the battle");
        // Gifts move Storm Power; chat is an event only.
        let mut w2 = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w2.add_player("a", "blue", 0, 5000, false);
        let b = w2.add_player("b", "red", 1, 0, false);
        let sum = w2.checksum();
        let ev = w2.step(&[cmd(b, CommandKind::Chat { to: 0, text: "hello".into() })]);
        assert!(ev.contains(&Event::Chat { from: b, to: 0, text: "hello".into() }));
        let mut w3 = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        w3.add_player("a", "blue", 0, 5000, false);
        w3.add_player("b", "red", 1, 0, false);
        w3.step(&[]);
        assert_eq!(w2.checksum(), w3.checksum(), "chat leaves no trace in the state (was {sum})");
        w2.step(&[cmd(a, CommandKind::Send { to: b, amount: 1000 })]);
        assert_eq!((w2.player(a).unwrap().storm_power, w2.player(b).unwrap().storm_power), (4000, 1000));
        let ev = w2.step(&[cmd(b, CommandKind::Send { to: a, amount: 5000 })]);
        assert!(ev.iter().any(|e| matches!(e, Event::Rejected { .. })));
        // Breaking ends both sides; mission teams cannot break.
        w2.step(&[cmd(a, CommandKind::Ally { with: b, on: true }), cmd(b, CommandKind::Ally { with: a, on: true })]);
        let mut w4 = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a4 = w4.add_player("a", "blue", 0, 0, false);
        let b4 = w4.add_player("b", "red", 1, 0, false);
        let c4 = w4.add_player("c", "red", 1, 0, false);
        w4.step(&[cmd(a4, CommandKind::Ally { with: b4, on: true }), cmd(b4, CommandKind::Ally { with: a4, on: true })]);
        let ev = w4.step(&[cmd(a4, CommandKind::Ally { with: b4, on: false })]);
        assert!(ev.contains(&Event::AllianceBroken { a: a4, b: b4 }) && w4.is_enemy(b4, a4));
        w4.step(&[cmd(b4, CommandKind::Ally { with: c4, on: false })]);
        assert!(w4.allied(b4, c4), "team alliances are locked");
    }

    #[test]
    fn draw_needs_every_survivor() {
        let cmd = |player, kind| Command { player, kind };
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        let b = w.add_player("b", "red", 1, 0, false);
        let before = w.checksum();
        let ev = w.step(&[cmd(a, CommandKind::Draw { on: true })]);
        assert!(ev.contains(&Event::DrawOffered { from: a }) && w.winner.is_none());
        assert_ne!(w.checksum(), before, "offers are part of the state");
        let ev = w.step(&[cmd(a, CommandKind::Draw { on: false })]);
        assert!(ev.contains(&Event::DrawWithdrawn { from: a }));
        w.step(&[cmd(a, CommandKind::Draw { on: true })]);
        let ev = w.step(&[cmd(b, CommandKind::Draw { on: true })]);
        assert!(ev.contains(&Event::Draw));
        assert_eq!((w.winner, w.victors, w.drawn), (Some(world::DRAW), 0, true));
        assert!(!w.victorious(a) && !w.victorious(b));
    }

    /// A bridge does not join the island at an edge farm, which takes its
    /// cell (`dropBlocking`); at bare rim beside it, it does.
    #[test]
    fn no_bridge_joins_an_edge_farm() {
        let mut w = World::new(Arc::new(Rules::builtin()), 30, 20, 1);
        let p = w.add_player("a", "blue", 0, 5000, false);
        w.add_island(2, 2, 5, 5, Some(p));
        w.spawn("priest", Some(p), 3, 3);
        w.step(&[]);
        assert_eq!(w.pieces(p)[0], Some(bridge::SINGLE));
        assert_eq!(w.can_bridge(p, 0, 7, 4, 0), Ok(()));
        for y in 3..6 {
            w.cells[(y * w.width + 6) as usize].farm = true;
        }
        assert_eq!(w.can_bridge(p, 0, 7, 4, 0), Err("must touch your territory".into()));
        w.cells[(5 * w.width + 6) as usize].farm = false;
        assert_eq!(w.can_bridge(p, 0, 7, 4, 0), Ok(()), "the rim cell below is bare");
    }

    #[test]
    fn bridges_extend_and_collapse() {
        let rules = Arc::new(Rules::builtin());
        let mut w = World::new(rules, 30, 20, 1);
        let p = w.add_player("a", "blue", 0, 5000, false);
        w.add_island(2, 2, 5, 5, Some(p));
        w.spawn("priest", Some(p), 3, 3);
        w.step(&[]);
        // The first piece dealt is the single cell; find a rotation of the
        // second that fits to the right.
        assert_eq!(w.pieces(p)[0], Some(bridge::SINGLE));
        let mut placed = None;
        'outer: for rot in 0..4 {
            for y in 2..7 {
                if w.can_bridge(p, 1, 7, y, rot).is_ok() {
                    placed = Some((7, y, rot));
                    break 'outer;
                }
            }
        }
        let (x, y, rot) = placed.expect("a bridge fits next to the island");
        let ev = w.step(&[Command { player: p, kind: CommandKind::Bridge { slot: 1, x, y, rotation: rot } }]);
        assert!(ev.iter().any(|e| matches!(e, Event::BridgePlaced { .. })), "{ev:?}");
        let bridged: Vec<(i32, i32)> = (0..w.width)
            .flat_map(|x| (0..w.height).map(move |y| (x, y)))
            .filter(|&(x, y)| matches!(w.cell(x, y).unwrap().ground, Ground::Bridge(_)))
            .collect();
        assert!(bridged.len() >= 2, "{bridged:?}");
        // Cut the bridge where it meets the island: what is beyond stands
        // until the bridge scan finds it cut off, then falls.
        let root = *bridged.iter().find(|&&(bx, _)| bx == 7).unwrap();
        let i = (root.1 * w.width + root.0) as usize;
        w.cells[i].ground = Ground::Sky;
        w.mark_territory_dirty();
        let beyond = |w: &World| {
            (0..w.width)
                .flat_map(|x| (0..w.height).map(move |y| (x, y)))
                .filter(|&(x, y)| matches!(w.cell(x, y).unwrap().ground, Ground::Bridge(_)))
                .filter(|&(x, _)| x > 7)
                .count()
        };
        let before = beyond(&w);
        w.step(&[]);
        assert_eq!(beyond(&w), before, "not before the scan");
        for _ in 0..world::BRIDGE_SCAN * 8 {
            w.step(&[]);
        }
        assert_eq!(beyond(&w), 0, "disconnected bridge cells fall");
    }

    /// A Priest standing on a dangerous bridge (level 5, not yet cracked)
    /// moves to a safer cell; on a solid one he stays.
    #[test]
    fn a_priest_leaves_a_dangerous_bridge() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 12, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(1, 1, 7, 9, Some(a));
        w.spawn("altar", Some(a), 1, 2);
        for x in 8..20 {
            w.lay_bridge_cell(x, 5, a);
        }
        let p = w.spawn("priest", Some(a), 12, 5).unwrap();
        for _ in 0..TICK_HZ {
            w.step(&[]);
        }
        assert_eq!((w.entities[&p].x, w.entities[&p].y), (12, 5), "a solid bridge");
        w.cells[(5 * 40 + 12) as usize].bridge_hp = world::CRACKED;
        assert!(!w.cracked(12, 5) && w.dangerous(12, 5));
        for _ in 0..TICK_HZ * 3 {
            w.step(&[]);
        }
        assert_ne!(w.entities[&p].x, 12, "moved off");
        assert!(!w.dangerous(w.entities[&p].x, w.entities[&p].y));
    }

    /// Walkers cross a building's outermost ring but not its inside
    /// (`footprintFlags`), an Altar's lane to its centre,
    /// and take the side columns of a building on island ground only when
    /// no other way is as short (`ns_path_prefer_unbuilt`).
    #[test]
    fn walkers_cross_the_rings_of_buildings() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(1, 1, 30, 18, Some(a));
        let c = w.spawn("sunCannon", Some(a), 5, 3).unwrap();
        let altar = w.spawn("altar", Some(a), 15, 9).unwrap();
        let p = w.spawn("priest", Some(a), 2, 4).unwrap();
        for (x, y) in [(5, 3), (6, 3), (7, 3), (5, 4), (7, 4), (5, 5), (6, 5), (7, 5)] {
            assert!(w.walkable(x, y, p), "ring ({x},{y})");
        }
        assert!(!w.walkable(6, 4, p), "the cannon's middle");
        assert!(w.crossable(altar, 18, 9) && w.crossable(altar, 18, 12), "the Altar's lane, top to centre");
        assert!(!w.crossable(altar, 18, 13) && !w.crossable(altar, 17, 12), "its inside");
        let path = w.find_path(p, 2, 4, &|x, y| (x, y) == (10, 4)).unwrap();
        assert!(!path.contains(&(6, 4)));
        assert!(!path.contains(&(5, 4)) && !path.contains(&(7, 4)), "the cannon's sides only when no other way: {path:?}");
        w.step(&[Command { player: a, kind: CommandKind::Order { entity: p, x: 10, y: 4 } }]);
        let mut over = false;
        for _ in 0..TICK_HZ * 20 {
            w.step(&[]);
            let e = &w.entities[&p];
            if (5..8).contains(&e.x) && (3..6).contains(&e.y) {
                over = true;
                assert_eq!(w.walker_at(e.x, e.y), Some(p));
                assert_eq!(w.entity_at(e.x, e.y), Some(c), "the cannon keeps its cells");
            }
        }
        assert!(over, "walked over the ring");
        assert_eq!((w.entities[&p].x, w.entities[&p].y), (10, 4));
        assert!((5..8).all(|x| (3..6).all(|y| w.cell(x, y).unwrap().walker.is_none())));
    }

    /// The scan's chains: a tile with a dangling open side
    /// starts one. Next to a straight tile it is lowered alone; through a
    /// crossing the walk reaches another dangling end (one connection),
    /// and the whole chain drops one level below its weakest member.
    #[test]
    fn cut_bridge_chains_follow_the_junctions() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 16, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(30, 1, 5, 5, Some(a));
        let cells = [(10, 4), (9, 5), (10, 5), (11, 5), (12, 5), (10, 6), (10, 7)];
        for (x, y) in cells {
            w.lay_bridge_cell(x, y, a);
        }
        w.cells[(5 * 40 + 10) as usize].bridge_hp = 3 * world::BRIDGE_LEVEL;
        // The island's 25 cells took records 6000 to 6024, the tiles the
        // next seven: the scan's cursor passes them all in its first tick.
        assert_eq!(w.cell(10, 4).unwrap().laid, world::RECORD_LO + 25);
        w.step(&[]);
        let level = |x: i32, y: i32| {
            let c = w.cell(x, y).unwrap();
            matches!(c.ground, Ground::Bridge(_)).then(|| (c.bridge_hp + world::BRIDGE_LEVEL - 1) / world::BRIDGE_LEVEL)
        };
        // (10,4) walks through the crossing to (9,5), which has one
        // connection: 3 - 1; then (9,5) walks back to (10,4): 2 - 1.
        for (x, y) in [(10, 4), (10, 5), (9, 5)] {
            assert_eq!(level(x, y), Some(1), "({x},{y})");
        }
        // Dangling ends beside straight tiles, alone.
        assert_eq!(level(12, 5), Some(6));
        assert_eq!(level(10, 7), Some(6));
        // Joined both ways: nothing dangles, nothing starts.
        assert_eq!(level(11, 5), Some(7));
        assert_eq!(level(10, 6), Some(7));
    }

    /// Server records come off a queue, ascending at first, a freed one
    /// joining the back (`BaseSquid::allocate` and `free`); the bridge
    /// scan reaches a tile as its cursor passes the tile's record, 800 a
    /// second.
    #[test]
    fn records_come_off_a_queue_and_time_the_scan() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 16, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(0, 10, 40, 6, Some(a));
        w.add_island(30, 1, 5, 5, Some(a));
        // 265 island cells: 6000 to 6264.
        let c = w.spawn("sunCannon", Some(a), 31, 2).unwrap();
        assert_eq!(w.entities[&c].record, world::RECORD_LO + 265);
        w.remove_entity(c);
        // A lone tile, too small a fragment to stand: the next record in
        // line, not the one just freed.
        w.lay_bridge_cell(5, 3, a);
        assert_eq!(w.cell(5, 3).unwrap().laid, world::RECORD_LO + 266);
        // 6266 is in the cursor's seventh slice of forty.
        let mut fell = None;
        for t in 0..world::BRIDGE_SCAN {
            if w.step(&[]).iter().any(|e| matches!(e, Event::BridgeFell { .. })) {
                fell = Some(t);
                break;
            }
        }
        assert_eq!(fell, Some(6));
        // Its record went to the back of the queue.
        w.step(&[]);
        assert_eq!(w.free_records.back(), Some(&(world::RECORD_LO + 266)));
    }

    /// A blast leaves jagged ends: the straight
    /// tiles next to the hole turn into end pieces facing away from it,
    /// cracked; a piece laid turned keeps its canon's letters turned.
    #[test]
    fn blasts_leave_jagged_ends() {
        let mut w = World::new(Arc::new(Rules::builtin()), 30, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(1, 1, 5, 18, Some(a));
        for y in 2..13 {
            w.lay_bridge_cell(10, y, a);
        }
        let caster = w.spawn("priest", Some(a), 2, 2).unwrap();
        let mid = |c: i32| c as i64 * UNIT + UNIT / 2;
        w.cast(caster, "bombExplodeSmall", mid(10), mid(7));
        assert_eq!(w.cell(10, 7).unwrap().ground, Ground::Sky);
        assert_eq!(w.bridge_letter(10, 6), b'N', "keeps its north side");
        assert_eq!(w.bridge_letter(10, 8), b'L', "keeps its south side");
        assert_eq!(w.bridge_letter(10, 5), b'J', "still joined both ways");
        assert!(w.cracked(10, 6) && w.cracked(10, 8));
        // An end with nothing beyond its kept side falls.
        for y in 4..7 {
            w.lay_bridge_cell(20, y, a);
        }
        w.cast(caster, "bombExplodeSmall", mid(20), mid(5));
        assert!((4..7).all(|y| w.cell(20, y).unwrap().ground == Ground::Sky));
        assert_eq!(crate::bridge::rotate_letter(b'J', 1), b'K');
        assert_eq!(crate::bridge::rotate_letter(b'F', 1), b'G');
        assert_eq!(crate::bridge::rotate_letter(b'B', 2), b'D');
    }

    /// The bridge scan: a cut fragment of fewer than five cells falls at
    /// the next scan. In a larger one only a tile with a dangling open side
    /// starts a chain: a straight bridge crumbles from its cut end, a level
    /// a scan, cracked below level 5, gone at 0; then the next tile. A
    /// hardened end starts nothing.
    /// Walkers step only where the surfaces join (`buildSurfacePath`): along a bridge by its letters, never diagonally past
    /// a bridge tile; a weapon dropped over the sky stands on island-like
    /// ground (`noIsland`) that a bridge joins.
    #[test]
    fn walkers_follow_the_bridge_letters() {
        let mut w = World::new(Arc::new(Rules::builtin()), 30, 12, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(2, 3, 4, 4, Some(a));
        w.add_island(9, 3, 4, 4, None);
        for x in 6..9 {
            w.lay_bridge_cell(x, 4, a);
        }
        let priest = w.spawn("priest", Some(a), 3, 4).unwrap();
        let path = w.find_path(priest, 3, 4, &|x, y| (x, y) == (10, 4)).expect("across the bridge");
        assert!(path.contains(&(7, 4)));
        // Turned north-south, the middle tile joins neither neighbour.
        w.cell_mut(7, 4).letter = b'J';
        assert!(w.find_path(priest, 3, 4, &|x, y| (x, y) == (10, 4)).is_none());
        w.cell_mut(7, 4).letter = 0;
        // Platform ground joins a bridge as island ground does.
        w.cell_mut(9, 4).ground = Ground::Platform(a);
        assert!(w.find_path(priest, 3, 4, &|x, y| (x, y) == (10, 4)).is_some());
    }

    #[test]
    fn cut_bridges_weaken_and_fall() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 12, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(1, 1, 5, 9, Some(a));
        for x in 10..14 {
            w.lay_bridge_cell(x, 2, a);
        }
        for x in 10..20 {
            w.lay_bridge_cell(x, 6, a);
        }
        w.cells[(6 * 40 + 19) as usize].hardened = true;
        let row = |w: &World, y: i32| (0..40).filter(|&x| matches!(w.cell(x, y).unwrap().ground, Ground::Bridge(_))).count();
        let level = |w: &World, x: i32, y: i32| (w.cell(x, y).unwrap().bridge_hp + world::BRIDGE_LEVEL - 1) / world::BRIDGE_LEVEL;
        let scan = |w: &mut World| {
            for _ in 0..world::BRIDGE_SCAN {
                w.step(&[]);
            }
        };
        w.step(&[]);
        scan(&mut w);
        assert_eq!(row(&w, 2), 0, "four cells: too small a graph");
        assert_eq!(row(&w, 6), 10);
        assert_eq!(level(&w, 10, 6), 6, "the cut end");
        assert_eq!(level(&w, 11, 6), 7, "joined both ways");
        assert_eq!(level(&w, 19, 6), 7, "hardened");
        scan(&mut w);
        scan(&mut w);
        assert!(w.cracked(10, 6), "level 4 is cracked");
        assert!(!w.cracked(11, 6));
        for _ in 0..4 {
            scan(&mut w);
        }
        assert_eq!(row(&w, 6), 9, "level 0: fallen");
        // Handled after it in the same scan, (11,6) is now the cut end.
        assert_eq!(level(&w, 11, 6), 6);
        scan(&mut w);
        assert_eq!(level(&w, 11, 6), 5);
        assert_eq!(level(&w, 18, 6), 7);
    }

    #[test]
    fn cannons_immobilize_an_undefended_priest() {
        let rules = Arc::new(Rules::builtin());
        let mut w = World::new(rules, 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 5000, false);
        let b = w.add_player("b", "red", 1, 0, false);
        w.add_island(2, 5, 10, 8, Some(a));
        w.add_island(16, 5, 6, 6, Some(b));
        w.spawn("priest", Some(a), 3, 6);
        w.spawn("priest", Some(b), 17, 7);
        w.spawn("rainBattery", Some(a), 3, 9);
        // Without a Workshop nothing can be put into production.
        let drop = Command { player: a, kind: CommandKind::Build { type_name: "sunCannon".into(), x: 8, y: 6, facing: 0 } };
        assert!(w.can_produce(a, "sunCannon").unwrap_err().contains("Workshop"));
        let shop = w.spawn("sunFactory", Some(a), 7, 9).unwrap();
        // Putting Knowledge into production is free; the item stays in the
        // Production Window, and laying one down pays for it.
        let before = w.player(a).unwrap().storm_power;
        w.step(&[Command { player: a, kind: CommandKind::Produce { type_name: "sunCannon".into() } }]);
        assert_eq!(w.entities[&shop].work, vec!["sunCannon".to_string()]);
        assert!(w.production_window(a).contains(&"sunCannon".to_string()));
        assert_eq!(w.player(a).unwrap().storm_power, before);
        w.step(&[drop]);
        assert_eq!(w.player(a).unwrap().storm_power, before - w.rules.get("sunCannon").unwrap().cost);
        assert!(w.production_window(a).contains(&"sunCannon".to_string()), "still there, dimmed");
        let cannon = *w.entities.iter().find(|(_, e)| e.type_name == "sunCannon").unwrap().0;
        assert!(!w.entities[&cannon].complete(), "built on the spot");
        let mut stunned = false;
        for _ in 0..TICK_HZ * 120 {
            stunned |= w.step(&[]).iter().any(|e| matches!(e, Event::Stunned { .. }));
        }
        // Units cannot kill a Priest: at half health he is immobilized,
        // and his force field keeps him alive however long they fire.
        let priest = w.entities.values().find(|e| e.type_name == "priest" && e.owner == Some(b)).unwrap();
        assert!(stunned && priest.stunned);
        assert!(priest.hp > 0 && priest.hp * 2 <= 100 * crate::rules::MILLI);
        assert_eq!(w.winner, None);
        assert!(w.player(b).unwrap().alive);
    }

    #[test]
    fn unit_rate_geyser_yield_and_exclusions() {
        let rules = Arc::new(Rules::builtin());
        let mut w = World::new(rules, 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 5000, false);
        w.add_island(2, 5, 12, 10, Some(a));
        w.spawn("priest", Some(a), 3, 6);
        w.spawn("geyser", None, 9, 10);
        // Unit Rate Slow, 1000 Storm Power per Geyser, no Bulwarks.
        w.unit_refresh = 30 * TICK_HZ;
        w.geyser_yield = 30;
        w.excluded = vec!["sunblocker".into()];
        let shop = w.spawn("sunFactory", Some(a), 9, 5).unwrap();
        assert!(w.can_slot(a, shop, "sunBlocker").unwrap_err().contains("excluded"));
        w.players[0].stock = vec!["sunCannon".into(), "sunBlocker".into()];
        assert!(w.can_build(a, "sunBlocker", 4, 6).unwrap_err().contains("excluded"));
        // Laying a cannon down dims it for the refresh time.
        w.step(&[Command { player: a, kind: CommandKind::Build { type_name: "sunCannon".into(), x: 4, y: 6, facing: 0 } }]);
        assert_eq!(w.entities.values().filter(|e| e.type_name == "sunCannon").count(), 1);
        assert!(w.can_build(a, "sunCannon", 4, 10).unwrap_err().contains("refreshing"));
        for _ in 0..30 * TICK_HZ {
            w.step(&[]);
        }
        assert!(w.can_build(a, "sunCannon", 4, 10).is_ok(), "the cannon lights up again");
        assert_eq!(w.player(a).unwrap().storm_power, 5000 - 400, "laying it down paid for it");
    }

    /// The priest walks to a geyser, takes a crystal, carries it to the
    /// temple, and loops until the geyser runs dry; the geyser pays
    /// nothing by itself.
    #[test]
    fn priest_harvests_a_geyser() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        let b = w.add_player("b", "red", 1, 0, false);
        w.add_island(2, 3, 12, 12, Some(a));
        w.add_island(30, 3, 6, 6, Some(b));
        let priest = w.spawn("priest", Some(a), 3, 4).unwrap();
        w.spawn("priest", Some(b), 31, 4);
        // The temple: the builtin rules' altar.
        w.spawn("altar", Some(a), 6, 7);
        // The geyser on an islet of its own, which the bridge joins.
        w.add_island(16, 3, 4, 4, None);
        let g = w.spawn("geyser", None, 17, 4).unwrap();
        w.geyser_yield = 300;
        for _ in 0..TICK_HZ * 10 {
            w.step(&[]);
        }
        assert_eq!(w.player(a).unwrap().storm_power, 0, "an unattached, unvisited geyser pays nothing");
        // A bridge from the island to the geyser.
        for x in 14..16 {
            w.lay_bridge_cell(x, 5, a);
        }
        w.step(&[Command { player: a, kind: CommandKind::Order { entity: priest, x: 17, y: 5 } }]);
        assert_eq!(w.entities[&priest].job, Job::Harvest(g));
        let mut taken = 0;
        let mut delivered = Vec::new();
        for _ in 0..TICK_HZ * 120 {
            for e in w.step(&[]) {
                match e {
                    Event::CrystalTaken { .. } => taken += 1,
                    Event::CrystalDelivered { amount, .. } => delivered.push(amount),
                    _ => {}
                }
            }
        }
        assert_eq!(taken, 2);
        assert_eq!(delivered, vec![200, 100], "the second crystal is what was left");
        assert_eq!(w.player(a).unwrap().storm_power, 300);
        assert!(!w.entities.contains_key(&g), "the geyser ran dry");
        assert_eq!(w.entities[&priest].job, Job::Idle, "no geyser left");
        assert_eq!(w.entities[&priest].cargo, 0);
    }

    /// A Priest prays a minute for Divine Intervention (`handleRequestPray`:
    /// granted on the 60th once-a-second call); sending him off
    /// ends the prayer.
    #[test]
    fn a_priest_prays_a_minute_and_walking_ends_it() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        w.multiplayer = true;
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(2, 2, 16, 12, Some(a));
        let p = w.spawn("priest", Some(a), 4, 4).unwrap();
        let pray = |w: &mut World| w.step(&[Command { player: a, kind: CommandKind::Pray { entity: p } }]);
        pray(&mut w);
        assert_eq!(w.entities[&p].casting, crate::world::PRAYER - 1);
        for _ in 0..TICK_HZ * 30 {
            w.step(&[]);
        }
        order(&mut w, a, p, 8, 4);
        assert_eq!(w.entities[&p].casting, 0, "walking ends the prayer");
        for _ in 0..TICK_HZ * 5 {
            w.step(&[]);
        }
        pray(&mut w);
        let mut learned = None;
        for t in 1..=TICK_HZ * 61 {
            if w.step(&[]).iter().any(|e| matches!(e, Event::SpellLearned { id, .. } if *id == p)) {
                learned = Some(t);
                break;
            }
        }
        assert_eq!(learned, Some(TICK_HZ * 60 - 1), "a minute from the request");
        assert_eq!(w.entities[&p].spell.as_deref(), Some(crate::world::PRAYER_SPELL));
    }

    fn order(w: &mut World, player: u8, entity: u32, x: i32, y: i32) -> Vec<Event> {
        w.step(&[Command { player, kind: CommandKind::Order { entity, x, y } }])
    }

    /// Two players a bridge apart: a has a Priest, the builtin altar (its
    /// Temple and Altar) and a Golem; b has only a Priest.
    fn capture_board() -> (World, u8, u8, u32, u32, u32, u32) {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        let b = w.add_player("b", "red", 1, 0, false);
        w.add_island(2, 3, 14, 12, Some(a));
        w.add_island(22, 4, 6, 6, Some(b));
        let pa = w.spawn("priest", Some(a), 3, 4).unwrap();
        let altar = w.spawn("altar", Some(a), 6, 7).unwrap();
        let golem = w.spawn("sunwalker", Some(a), 4, 4).unwrap();
        let pb = w.spawn("priest", Some(b), 24, 6).unwrap();
        for x in 16..22 {
            w.lay_bridge_cell(x, 6, a);
        }
        w.step(&[]);
        (w, a, b, pa, altar, golem, pb)
    }

    /// A walker standing on the Altar's platform (its own Priest, say,
    /// after tending it) does not keep the captive out: walkers share
    /// cells, and the carrier walks in all the same.
    #[test]
    fn a_captive_is_chained_with_someone_on_the_platform() {
        let (mut w, a, _b, pa, altar, golem, pb) = capture_board();
        let (px, py) = w.platform(altar).unwrap();
        w.entities.get_mut(&pa).unwrap().job = Job::Go(px, py);
        for _ in 0..TICK_HZ * 30 {
            w.step(&[]);
        }
        assert_eq!((w.entities[&pa].x, w.entities[&pa].y), (px, py), "the Priest stands on the platform");
        assert_eq!(w.walker_at(px, py), Some(pa));
        let p = w.entities.get_mut(&pb).unwrap();
        p.hp = 40 * crate::rules::MILLI;
        p.stunned = true;
        order(&mut w, a, golem, 24, 6);
        let mut chained = false;
        for _ in 0..TICK_HZ * 60 {
            chained |= w.step(&[]).iter().any(|e| matches!(e, Event::Chained { .. }));
            if chained {
                break;
            }
        }
        assert!(chained, "the Golem brings him in past the Priest");
        assert_eq!(w.entities[&pb].held_by, Some(altar));
        // A click on the Altar's middle sends the Priest to the rite,
        // the Golem that brought the captive there or not.
        for _ in 0..TICK_HZ * 3 {
            w.step(&[]);
        }
        assert_ne!((w.entities[&golem].x, w.entities[&golem].y), (px, py), "the Golem walks back out");
        order(&mut w, a, pa, px, py);
        assert_eq!(w.entities[&pa].job, Job::Attend(altar));
    }

    /// A Golem holding a captive, sent by a click on the Altar where its
    /// own Priest stands, takes the captive there (the Altar was built
    /// after the capture, as in Tactical Combat).
    #[test]
    fn a_click_on_the_altar_brings_the_captive_past_whoever_stands_there() {
        let (mut w, a, _b, pa, altar, golem, pb) = capture_board();
        // The Altar is not there yet when the Priest is caught.
        let (ax, ay) = (w.entities[&altar].x, w.entities[&altar].y);
        let kept = w.entities[&altar].clone();
        w.remove_entity(altar);
        let p = w.entities.get_mut(&pb).unwrap();
        p.hp = 40 * crate::rules::MILLI;
        p.stunned = true;
        order(&mut w, a, golem, 24, 6);
        for _ in 0..TICK_HZ * 60 {
            w.step(&[]);
            if w.entities[&golem].rider.is_some() && w.entities[&golem].job == Job::Idle {
                break;
            }
        }
        assert_eq!(w.entities[&golem].rider, Some(pb), "caught");
        assert_eq!(w.entities[&golem].job, Job::Idle, "with nowhere to take him");
        let altar = w.spawn(&kept.type_name, Some(a), ax, ay).unwrap();
        w.entities.get_mut(&altar).unwrap().built_permille = 1000;
        // Its Priest stands on the Altar's middle.
        let (px, py) = w.platform(altar).unwrap();
        w.entities.get_mut(&pa).unwrap().job = Job::Go(px, py);
        for _ in 0..TICK_HZ * 30 {
            w.step(&[]);
        }
        assert_eq!(w.walker_at(px, py), Some(pa));
        order(&mut w, a, golem, px, py);
        assert_eq!(w.entities[&golem].job, Job::Imprison(Some(altar)));
        let mut chained = false;
        for _ in 0..TICK_HZ * 60 {
            chained |= w.step(&[]).iter().any(|e| matches!(e, Event::Chained { .. }));
            if chained {
                break;
            }
        }
        assert!(chained);
    }

    /// A walker sent onto an edge farm (inland it looks like any grass)
    /// goes to the nearest cell it may stand on instead of refusing.
    #[test]
    fn a_walker_sent_onto_a_farm_goes_beside_it() {
        let (mut w, a, _b, _pa, _altar, golem, _pb) = capture_board();
        for (x, y) in [(10, 4), (11, 4), (10, 5), (11, 5)] {
            w.cells[(y * w.width + x) as usize].farm = true;
        }
        let ev = order(&mut w, a, golem, 10, 4);
        assert!(!ev.iter().any(|e| matches!(e, Event::Rejected { .. })), "{ev:?}");
        let Job::Go(x, y) = w.entities[&golem].job else { panic!("{:?}", w.entities[&golem].job) };
        assert!(w.walkable(x, y, golem) && (x - 10).abs() <= 1 && (y - 4).abs() <= 1, "({x}, {y})");
    }

    /// Nothing is built on a bridge: on the island, or off the bridge's
    /// end over open sky.
    /// A bridge end with another bridge laid alongside it, not joined to
    /// it, is still an end: a weapon goes straight on off it.
    #[test]
    fn a_bridge_end_beside_another_bridge_holds_a_weapon() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(1, 1, 5, 5, Some(a));
        // An arm east off the island, open all round.
        for x in 6..13 {
            w.lay_bridge_cell(x, 2, a);
            w.cell_mut(x, 2).letter = b'A';
        }
        // A stub down from it, open only north, the arm's end.
        w.lay_bridge_cell(10, 3, a);
        w.cell_mut(10, 3).letter = b'N';
        // Another bridge down beside it, north-south.
        for y in 3..7 {
            w.lay_bridge_cell(9, y, a);
            w.cell_mut(9, y).letter = b'J';
        }
        w.step(&[]);
        let r = w.rules.get("sunBlocker").unwrap().clone();
        assert_eq!(w.can_rest(a, &r, 10, 4), Ok(()), "straight on off the stub");
        // Off the side of the north-south bridge, below the stub, no.
        assert!(w.can_rest(a, &r, 10, 5).is_err());
    }

    /// A weapon over open sky hangs off the island or a bridge's end; the
    /// ground another weapon made under itself is neither.
    #[test]
    fn a_weapon_does_not_hang_off_another_weapon() {
        let (mut w, a, ..) = capture_board();
        let r = w.rules.get("sunCannon").unwrap().clone();
        w.players[0].stock = vec!["sunCannon".into()];
        w.players[0].storm_power = 5000;
        // Off the island's east side (x 15), over the sky.
        assert_eq!(w.can_rest(a, &r, 16, 10), Ok(()));
        w.step(&[Command { player: a, kind: CommandKind::Build { type_name: "sunCannon".into(), x: 16, y: 10, facing: 0 } }]);
        assert!(w.cell(18, 11).unwrap().occupant.is_some(), "the first cannon is down");
        // Beside it, touching only its ground.
        assert_eq!(w.can_rest(a, &r, 19, 10), Err("Units go on an island or off the end of a bridge, not its side".into()));
        // Still beside the island, below it.
        assert_eq!(w.can_rest(a, &r, 16, 13), Ok(()));
    }

    #[test]
    fn nothing_is_built_on_a_bridge() {
        let (w, a, ..) = capture_board();
        let r = w.rules.get("sunCannon").unwrap().clone();
        assert!(r.creates_island);
        // Over the bridge (16..21, 6).
        assert_eq!(w.can_rest(a, &r, 17, 5), Err("can't build on a bridge".into()));
        // On the island, clear of the Altar.
        assert_eq!(w.can_rest(a, &r, 13, 11), Ok(()));
        // An edge farm's patch, which inland looks like any grass, does
        // not stop it; the building takes the patch, so none is left
        // unwalkable under it.
        let mut w = w;
        w.cells[(12 * w.width + 14) as usize].farm = true;
        assert_eq!(w.can_rest(a, &r, 13, 11), Ok(()));
        w.players[0].stock = vec!["sunCannon".into()];
        w.players[0].storm_power = 5000;
        w.step(&[Command { player: a, kind: CommandKind::Build { type_name: "sunCannon".into(), x: 13, y: 11, facing: 0 } }]);
        let c = w.cell(14, 12).unwrap();
        assert!(!c.farm && c.occupant.is_some_and(|o| w.entities[&o].type_name == "sunCannon"), "{c:?}");
    }

    #[test]
    fn a_golem_carries_off_an_immobilized_priest_to_be_sacrificed() {
        let (mut w, a, b, pa, altar, golem, pb) = capture_board();
        // Only an immobilized Priest can be carried off.
        let ev = order(&mut w, a, golem, 24, 6);
        assert!(ev.iter().any(|e| matches!(e, Event::Rejected { .. })));
        let p = w.entities.get_mut(&pb).unwrap();
        p.hp = 40 * crate::rules::MILLI;
        p.stunned = true;
        order(&mut w, a, golem, 24, 6);
        assert_eq!(w.entities[&golem].job, Job::Capture(pb));
        let mut chained = false;
        for _ in 0..TICK_HZ * 60 {
            chained |= w.step(&[]).iter().any(|e| matches!(e, Event::Chained { .. }));
            if chained {
                break;
            }
        }
        assert!(chained, "the Golem brings him to the Altar");
        assert_eq!(w.entities[&pb].held_by, Some(altar));
        assert_eq!(w.entities[&golem].rider, None);
        // On the platform, the middle of the Altar, up its way in.
        let (ax, ay, fx) = (w.entities[&altar].x, w.entities[&altar].y, w.entities[&altar].foot_x);
        assert_eq!(fx, 7);
        assert_eq!(w.platform(altar), Some((ax + 3, ay + 3)));
        assert_eq!((w.entities[&golem].x, w.entities[&golem].y), (ax + 3, ay + 3));
        assert_eq!((w.entities[&pb].x, w.entities[&pb].y), (ax + 3, ay + 3));
        // Nothing happens until a's own Priest stands by the Altar.
        for _ in 0..TICK_HZ * 5 {
            w.step(&[]);
        }
        assert_eq!(w.entities[&altar].ritual, 0);
        order(&mut w, a, pa, 7, 8);
        assert_eq!(w.entities[&pa].job, Job::Attend(altar));
        let (mut runes, mut sacrificed) = (0, None);
        // He chants each rune at its own place round the Altar's ring.
        let (ax, ay, fx, fy) = { let a = &w.entities[&altar]; (a.x, a.y, a.foot_x, a.foot_y) };
        let mut places = Vec::new();
        let mut fifth = 0;
        for t in 0..TICK_HZ * 120 {
            for e in w.step(&[]) {
                match e {
                    Event::Rune { .. } => {
                        runes += 1;
                        fifth = t;
                        places.push((w.entities[&pa].x, w.entities[&pa].y));
                    }
                    Event::Sacrificed { player, by } => sacrificed = Some((player, by)),
                    _ => {}
                }
            }
        }
        assert_eq!(runes, 5);
        let want: Vec<(i32, i32)> = crate::world::CHANT_CELLS.iter().map(|&(dx, dy)| (ax + dx * (fx - 1) / 6, ay + dy * (fy - 1) / 6)).collect();
        assert_eq!(places, want);
        // Each rune: his settling there, then ten seconds' raising (a
        // single-player battle), and the walks between.
        let least = (0..crate::world::RUNES).map(|k| crate::world::chant_ticks(k) + crate::world::RUNE_SECONDS * TICK_HZ).sum::<i64>();
        assert!(fifth > least && fifth < least + 20 * TICK_HZ, "fifth rune at {fifth}, {least} at least");
        assert_eq!(sacrificed, Some((b, a)));
        assert!(!w.player(b).unwrap().alive);
        assert!(!w.entities.contains_key(&pb));
        assert_eq!(w.winner, Some(0));
    }

    #[test]
    fn a_captive_escapes_when_the_altar_is_lost_or_the_carrier_lets_go() {
        let (mut w, a, _b, _pa, altar, golem, pb) = capture_board();
        let p = w.entities.get_mut(&pb).unwrap();
        p.hp = 40 * crate::rules::MILLI;
        p.stunned = true;
        order(&mut w, a, golem, 24, 6);
        for _ in 0..TICK_HZ * 60 {
            if w.entities[&golem].rider.is_some() {
                break;
            }
            w.step(&[]);
        }
        assert_eq!(w.entities[&pb].held_by, Some(golem));
        // Carried along: he moves with the Golem.
        for _ in 0..TICK_HZ * 2 {
            w.step(&[]);
        }
        assert_eq!((w.entities[&pb].x, w.entities[&pb].y), (w.entities[&golem].x, w.entities[&golem].y));
        // Released, he is healed and on his feet.
        while w.entities[&golem].moving() {
            w.step(&[]);
        }
        let ev = w.step(&[Command { player: a, kind: CommandKind::Release { entity: golem } }]);
        assert!(ev.iter().any(|e| matches!(e, Event::Freed { .. })));
        let p = &w.entities[&pb];
        assert!(p.held_by.is_none() && !p.stunned && p.hp == 100 * crate::rules::MILLI);
        assert_eq!(w.entity_at(p.x, p.y), Some(pb));
        // Chained, he escapes when his Altar is gone.
        let p = w.entities.get_mut(&pb).unwrap();
        p.stunned = true;
        let (px, py) = (w.entities[&pb].x, w.entities[&pb].y);
        order(&mut w, a, golem, px, py);
        for _ in 0..TICK_HZ * 90 {
            if w.entities[&pb].held_by == Some(altar) {
                break;
            }
            w.step(&[]);
        }
        assert_eq!(w.entities[&pb].held_by, Some(altar));
        w.entities.get_mut(&altar).unwrap().hp = 1;
        w.projectiles.push(crate::world::Projectile {
            owner: 2,
            kind: "bolt".into(),
            x: 0,
            y: 0,
            tx: 0,
            ty: 0,
            target: crate::world::Target::Entity(altar),
            damage: 5,
            age: 0,
            air: false,
            split: false,
            by: None,
        });
        w.step(&[]);
        assert!(!w.entities.contains_key(&altar));
        assert!(w.entities[&pb].held_by.is_none(), "free again");
    }

    #[test]
    fn the_computer_captures_and_sacrifices_on_its_own() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, true);
        let b = w.add_player("b", "red", 1, 0, false);
        w.add_island(2, 3, 14, 12, Some(a));
        w.add_island(22, 4, 6, 6, Some(b));
        w.spawn("priest", Some(a), 3, 4);
        w.spawn("altar", Some(a), 6, 7);
        w.spawn("sunwalker", Some(a), 4, 4);
        let pb = w.spawn("priest", Some(b), 24, 6).unwrap();
        for x in 16..22 {
            w.lay_bridge_cell(x, 6, a);
        }
        let p = w.entities.get_mut(&pb).unwrap();
        p.hp = crate::rules::MILLI;
        p.stunned = true;
        let mut seen = Vec::new();
        for _ in 0..TICK_HZ * 120 {
            for e in w.step(&[]) {
                match e {
                    Event::Captured { .. } => seen.push("captured"),
                    Event::Chained { .. } => seen.push("chained"),
                    Event::Sacrificed { .. } => seen.push("sacrificed"),
                    _ => {}
                }
            }
            if w.winner.is_some() {
                break;
            }
        }
        assert_eq!(seen, ["captured", "chained", "sacrificed"]);
        assert_eq!(w.winner, Some(0));
    }

    #[test]
    fn walkers_make_way_for_each_other() {
        let mut w = World::new(Arc::new(Rules::builtin()), 30, 12, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(2, 3, 14, 5, Some(a));
        let p = w.spawn("priest", Some(a), 3, 5).unwrap();
        let g = w.spawn("sunwalker", Some(a), 12, 5).unwrap();
        w.step(&[
            Command { player: a, kind: CommandKind::Order { entity: p, x: 12, y: 5 } },
            Command { player: a, kind: CommandKind::Order { entity: g, x: 3, y: 5 } },
        ]);
        for _ in 0..TICK_HZ * 30 {
            w.step(&[]);
            let (ep, eg) = (&w.entities[&p], &w.entities[&g]);
            assert_ne!((ep.x, ep.y), (eg.x, eg.y), "never on one cell");
        }
        assert_eq!((w.entities[&p].x, w.entities[&p].y), (12, 5));
        assert_eq!((w.entities[&g].x, w.entities[&g].y), (3, 5));
    }

    /// A walker sent off again mid-errand finishes the step under way and
    /// walks on from there: never more than a cell at a time.
    #[test]
    fn a_walker_ordered_again_walks_on_from_its_next_cell() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(2, 3, 20, 12, Some(a));
        w.spawn("priest", Some(a), 3, 4).unwrap();
        let g = w.spawn("sunwalker", Some(a), 4, 12).unwrap();
        order(&mut w, a, g, 20, 12);
        for k in 0..TICK_HZ * 6 {
            if k % 7 == 3 {
                let (x, y) = if k % 2 == 0 { (20, 4) } else { (4, 4) };
                order(&mut w, a, g, x, y);
            } else {
                let before = (w.entities[&g].x, w.entities[&g].y);
                w.step(&[]);
                let e = &w.entities[&g];
                assert!((e.x - before.0).abs() <= 1 && (e.y - before.1).abs() <= 1, "jumped from {before:?} to {:?}", (e.x, e.y));
                if let Some(&(nx, ny)) = e.path.last() {
                    assert!((nx - e.x).abs() <= 1 && (ny - e.y).abs() <= 1, "steps from {:?} to {:?}", (e.x, e.y), (nx, ny));
                }
            }
        }
    }

    /// Golems sharing a one-cell bridge to a geyser keep bringing crystals.
    #[test]
    fn golems_share_a_bridge_to_a_geyser() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(2, 3, 12, 12, Some(a));
        w.spawn("priest", Some(a), 3, 4).unwrap();
        w.spawn("altar", Some(a), 6, 7);
        w.add_island(18, 3, 4, 4, None);
        w.spawn("geyser", None, 19, 4).unwrap();
        w.geyser_yield = 1_000_000;
        for x in 14..18 {
            w.lay_bridge_cell(x, 5, a);
        }
        let golems: Vec<u32> = (0..4).map(|k| w.spawn("sunwalker", Some(a), 8 + k, 4).unwrap()).collect();
        for &g in &golems {
            order(&mut w, a, g, 20, 5);
        }
        let mut delivered = vec![0; golems.len()];
        for t in 0..TICK_HZ * 240 {
            // Sent again while on their way, as a player clicks the geyser
            // once more.
            if t % (TICK_HZ * 9) == TICK_HZ * 2 {
                for &g in &golems {
                    order(&mut w, a, g, 20, 5);
                }
            }
            for e in w.step(&[]) {
                if let Event::CrystalTaken { id } = e {
                    if let Some(k) = golems.iter().position(|&g| g == id) {
                        delivered[k] += 1;
                    }
                }
            }
        }
        assert!(delivered.iter().all(|&n| n >= 3), "crystals taken by each golem: {delivered:?}");
    }

    /// Many Golems crossing each other's way between a Temple and a geyser,
    /// sent off again now and then: none stands stuck with an errand.
    #[test]
    fn golems_crossing_paths_never_stick() {
        let mut w = World::new(Arc::new(Rules::builtin()), 50, 30, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(2, 2, 40, 24, Some(a));
        w.spawn("priest", Some(a), 3, 3).unwrap();
        w.spawn("altar", Some(a), 5, 12);
        let g = w.spawn("geyser", None, 34, 12).unwrap();
        w.geyser_yield = 1_000_000;
        let golems: Vec<u32> = (0..6).map(|k| w.spawn("sunwalker", Some(a), 16 + 2 * k, 6 + 3 * (k % 3)).unwrap()).collect();
        let mut last: Vec<((i32, i32), u64)> = golems.iter().map(|id| ((w.entities[id].x, w.entities[id].y), 0)).collect();
        let mut rng = 12345u64;
        for t in 0..TICK_HZ as u64 * 300 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            if t % 37 == 0 {
                let k = (rng >> 33) as usize % golems.len();
                order(&mut w, a, golems[k], 35, 13);
            } else {
                w.step(&[]);
            }
            assert!(w.entities.contains_key(&g));
            for (k, id) in golems.iter().enumerate() {
                let e = &w.entities[id];
                let here = (e.x, e.y);
                if here != last[k].0 || e.moving() && e.progress > 0 || e.wait > 0 || e.job == Job::Idle {
                    last[k] = (here, t);
                } else {
                    assert!(t - last[k].1 < TICK_HZ as u64 * 10, "golem {k} stuck at {here:?} since {}: {:?} next {:?} blocked {}", last[k].1, e.job, e.path.last(), e.blocked);
                }
            }
        }
    }

    #[test]
    fn the_priest_leaves_a_cracked_bridge_and_a_golem_walks_off_a_broken_one() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 12, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(1, 1, 7, 9, Some(a));
        w.spawn("altar", Some(a), 1, 2);
        for x in 8..20 {
            w.lay_bridge_cell(x, 5, a);
        }
        let p = w.spawn("priest", Some(a), 12, 5).unwrap();
        let i = (5 * 40 + 12) as usize;
        w.cells[i].bridge_hp = 100_000;
        for _ in 0..TICK_HZ * 3 {
            w.step(&[]);
        }
        assert_ne!(w.entities[&p].x, 12, "stepped off the cracked cell");
        assert!(!w.cracked(w.entities[&p].x, w.entities[&p].y));
        // A Golem keeps walking where the bridge has fallen.
        let g = w.spawn("sunwalker", Some(a), 15, 5).unwrap();
        order(&mut w, a, g, 18, 5);
        while w.entities[&g].progress == 0 {
            w.step(&[]);
        }
        w.cells[(5 * 40 + 16) as usize].ground = Ground::Sky;
        let mut fell = false;
        for _ in 0..TICK_HZ * 3 {
            fell |= w.step(&[]).iter().any(|e| matches!(e, Event::Destroyed { id, .. } if *id == g));
        }
        assert!(fell);
    }

    #[test]
    fn the_priest_raises_an_altar_and_transports_need_a_temple() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 1000, false);
        w.add_island(2, 3, 20, 12, Some(a));
        let p = w.spawn("priest", Some(a), 3, 4).unwrap();
        assert!(!w.production_window(a).iter().any(|n| n.eq_ignore_ascii_case("sunwalker")), "no Temple, no Golem");
        w.step(&[Command { player: a, kind: CommandKind::Raise { type_name: "altar".into(), x: 12, y: 6 } }]);
        let altar = *w.entities.iter().find(|(_, e)| e.type_name == "altar").unwrap().0;
        assert_eq!(w.entities[&p].job, Job::Construct(altar));
        assert!(!w.entities[&altar].complete());
        let mut built = None;
        for t in 0..TICK_HZ * 40 {
            if w.step(&[]).iter().any(|e| matches!(e, Event::Built { .. })) {
                built = Some(t);
                break;
            }
        }
        // He walks there first (some 8 cells at 1.8 a second), and it
        // grows only while he stands by.
        assert!(built.is_some_and(|t| t > 3 * TICK_HZ), "built at {built:?}");
        assert_eq!(w.entities[&p].job, Job::Idle);
        assert!(w.can_build(a, "sunwalker", 4, 12).is_ok(), "the Golem is free, once there is a Temple");
    }

    #[test]
    fn a_walker_puts_its_crystal_down_and_picks_it_up() {
        let mut w = World::new(Arc::new(Rules::builtin()), 30, 12, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(2, 2, 14, 8, Some(a));
        let p = w.spawn("priest", Some(a), 4, 4).unwrap();
        w.spawn("altar", Some(a), 8, 2);
        w.entities.get_mut(&p).unwrap().cargo = 150;
        let ev = w.step(&[Command { player: a, kind: CommandKind::Drop { entity: p } }]);
        assert!(ev.iter().any(|e| matches!(e, Event::CrystalDropped { .. })));
        let (n, nx, ny) = w.entities.values().find(|e| e.type_name == "nugget").map(|e| (e.id, e.x, e.y)).unwrap();
        assert_eq!(w.entities[&n].cargo, 150);
        assert_eq!(w.entities[&p].cargo, 0);
        order(&mut w, a, p, nx, ny);
        // The crystal lies beside him, so he may have it already.
        assert!(matches!(w.entities[&p].job, Job::Fetch(m) if m == n) || w.entities[&p].job == Job::Deliver);
        let mut delivered = 0;
        for _ in 0..TICK_HZ * 20 {
            for e in w.step(&[]) {
                if let Event::CrystalDelivered { amount, .. } = e {
                    delivered += amount;
                }
            }
        }
        assert_eq!(delivered, 150);
    }

    /// A Golem reads an Obelisk and learns its Spell; a cast costs the
    /// Spell's Storm Power, takes five seconds standing still and wrecks
    /// everything around but the caster (a Priest is only immobilized).
    #[test]
    fn a_golem_reads_an_obelisk_and_casts_its_spell() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 1000, false);
        let b = w.add_player("b", "red", 0, 0, false);
        w.add_island(2, 2, 16, 12, Some(a));
        w.add_island(18, 2, 20, 12, Some(b));
        w.spawn("priest", Some(a), 3, 3);
        w.spawn("altar", Some(a), 3, 5);
        w.spawn("priest", Some(b), 34, 12);
        let golem = w.spawn("sunwalker", Some(a), 10, 4).unwrap();
        let ob = w.spawn("buried", None, 16, 4).unwrap();
        w.entities.get_mut(&ob).unwrap().spell = Some("bombExplodeMedium".into());
        assert_eq!(w.step(&[Command { player: a, kind: CommandKind::Cast { entity: golem } }]).iter().filter(|e| matches!(e, Event::Rejected { .. })).count(), 1, "no Spell yet");
        order(&mut w, a, golem, 16, 4);
        let mut learned = false;
        for _ in 0..TICK_HZ * 10 {
            learned |= w.step(&[]).iter().any(|e| matches!(e, Event::SpellLearned { id, spell } if *id == golem && spell == "bombExplodeMedium"));
        }
        assert!(learned);
        assert!(!w.entities.contains_key(&ob), "the Obelisk is read");
        // An enemy cannon and Priest next to the Golem.
        assert_eq!(w.entities[&golem].x, 16, "on the Obelisk's cell, as the original walks to a pickup");
        let cannon = w.spawn("sunCannon", Some(b), 17, 5).unwrap();
        let priest = w.spawn("sunwalker", Some(b), 17, 3).unwrap();
        let far = w.spawn("sunBlocker", Some(b), 30, 6).unwrap();
        w.entities.get_mut(&cannon).unwrap().cooldown = 10_000;
        w.step(&[Command { player: a, kind: CommandKind::Cast { entity: golem } }]);
        assert_eq!(w.player(a).unwrap().storm_power, 600);
        assert!(w.can_cast(a, golem).is_err(), "already casting");
        let mut cast = false;
        for _ in 0..crate::world::CAST + 1 {
            cast |= w.step(&[]).iter().any(|e| matches!(e, Event::SpellCast { .. }));
        }
        assert!(cast);
        assert!(!w.entities.contains_key(&cannon));
        assert!(!w.entities.contains_key(&priest), "an enemy Golem too");
        let bp = w.entities.values().find(|e| e.owner == Some(b) && e.type_name == "priest").map(|e| e.id).unwrap();
        let (px, py) = w.entities[&bp].center();
        w.cast(golem, "bombSpecialOne", px, py);
        assert!(w.entities[&bp].stunned, "a Priest is only immobilized");
        // Down to his last Hit Point: he stays down while regenerating.
        assert_eq!(w.entities[&bp].hp, 1);
        for _ in 0..TICK_HZ * 10 {
            w.step(&[]);
        }
        assert!(w.entities[&bp].stunned, "still down ten seconds on");
        assert!(w.entities.contains_key(&golem), "the caster is spared");
        assert!(w.entities.contains_key(&far), "out of reach");
        assert_eq!(w.entities[&golem].spell.as_deref(), Some("bombExplodeMedium"), "kept for the next cast");
        // Paralysis stops the far blocker's neighbours; Heal lifts it.
        w.cast(golem, "bombParalyze", w.entities[&far].center().0, w.entities[&far].center().1);
        assert!(w.entities[&far].paralyzed_until > w.tick);
        w.cast(golem, "bombHeal", w.entities[&far].center().0, w.entities[&far].center().1);
        assert_eq!(w.entities[&far].paralyzed_until, 0);
    }

    /// A Sacrifice in multiplayer play is rewarded once: Knowledge of a
    /// unit of the Altar's level not yet known, or Storm Power.
    #[test]
    fn a_sacrifice_brings_knowledge_or_storm_power() {
        let mut w = World::new(Arc::new(Rules::builtin()), 30, 12, 3);
        w.multiplayer = true;
        let a = w.add_player("a", "blue", 0, 0, false);
        w.players[0].tech = vec!["suncannon".into()];
        let reward = |w: &mut World, t: &str| w.step(&[Command { player: a, kind: CommandKind::Reward { tech: t.into() } }]);
        reward(&mut w, "");
        assert_eq!(w.player(a).unwrap().storm_power, 0, "nothing owed yet");
        w.players[0].rewards = 2;
        let choices = w.knowledge_choices(a);
        assert!(choices.iter().any(|c| c == "rainBattery") && !choices.iter().any(|c| c == "sunCannon"), "{choices:?}");
        reward(&mut w, "rainBattery");
        assert!(w.player(a).unwrap().tech.contains(&"rainbattery".to_string()));
        reward(&mut w, "");
        assert_eq!(w.player(a).unwrap().storm_power, crate::world::SACRIFICE_POWER);
        assert_eq!(w.player(a).unwrap().rewards, 0);
    }

    /// The Altar a Sacrifice was made on: a gift of Knowledge consumes it,
    /// an Upgrade (on the home island only) holds for the next battle, and
    /// knowing everything offers the next Rank, which starts the Knowledge
    /// over.
    #[test]
    fn the_altar_upgrades_and_ranks_rise() {
        let mut w = World::new(Arc::new(Rules::builtin()), 40, 20, 3);
        w.multiplayer = true;
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(0, 0, 20, 20, Some(a));
        let altar = w.spawn("altar", Some(a), 2, 2).unwrap();
        w.players[0].tech = vec!["suncannon".into()];
        w.players[0].basics = vec!["suncannon".into()];
        let reward = |w: &mut World, t: &str| w.step(&[Command { player: a, kind: CommandKind::Reward { tech: t.into() } }]);
        w.players[0].rewards = 1;
        w.players[0].gift_altar = Some(altar);
        assert!(w.can_upgrade_altar(a));
        reward(&mut w, crate::world::REWARD_ALTAR);
        assert_eq!(w.player(a).unwrap().altar_level, 2, "for the next battle");
        assert_eq!(w.gift_altar_level(a), 1, "not this one");
        // Knowledge uses the Altar up.
        w.players[0].rewards = 1;
        reward(&mut w, "rainBattery");
        assert!(!w.entities.contains_key(&altar));
        assert!(w.player(a).unwrap().tech.contains(&"rainbattery".to_string()));
        // Everything known: the next Rank.
        w.players[0].tech = w.rules.buildable().map(|r| r.name.to_ascii_lowercase()).collect();
        assert!(w.all_known(a));
        w.players[0].rewards = 1;
        reward(&mut w, crate::world::REWARD_RANK);
        let p = w.player(a).unwrap();
        assert_eq!((p.rank, p.tech.clone()), (1, vec!["suncannon".to_string()]));
    }

    /// Walkers' routes as the original's: down the four-way distances,
    /// diagonally first, then straight on.
    #[test]
    fn walkers_go_diagonally_first() {
        let mut w = World::new(Arc::new(Rules::builtin()), 20, 12, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(0, 0, 20, 12, Some(a));
        let g = w.spawn("sunwalker", Some(a), 2, 2).unwrap();
        let mut path = w.find_path(g, 2, 2, &|x, y| (x, y) == (7, 4)).unwrap();
        path.reverse();
        assert_eq!(path, vec![(3, 3), (4, 4), (5, 4), (6, 4), (7, 4)]);
    }

    /// A walker's legs take their length over its speed, with no time lost
    /// at each cell (`TimedRoute::setTimes`).
    #[test]
    fn walkers_keep_the_route_clock() {
        let mut w = World::new(Arc::new(Rules::builtin()), 20, 20, 3);
        let a = w.add_player("a", "blue", 0, 0, false);
        w.add_island(0, 0, 20, 20, Some(a));
        let g = w.spawn("sunwalker", Some(a), 2, 2).unwrap();
        let e = w.entities.get_mut(&g).unwrap();
        e.facing = 3;
        e.path = (3..=12).rev().map(|i| (i, i)).collect();
        let speed = w.rules.get("sunwalker").unwrap().speed;
        let mut ticks = 0;
        while w.entities[&g].x != 12 && ticks < 1000 {
            w.step(&[]);
            ticks += 1;
        }
        let ideal = 10 * crate::rules::UNIT * 181 / 128 / speed;
        assert!(ticks <= ideal + 1, "{ticks} ticks for {ideal}");
    }

    /// `adjustDamageForRank`: (d + 8) / 8 up, 8 /
    /// (d + 8) down.
    #[test]
    fn ranks_scale_damage() {
        use crate::world::rank_damage;
        assert_eq!(rank_damage(800, 3, 3), 800);
        assert_eq!(rank_damage(800, 4, 0), 1200);
        assert_eq!(rank_damage(800, 8, 0), 1600);
        assert_eq!(rank_damage(1200, 0, 4), 800);
        assert_eq!(rank_damage(800, 0, 8), 400);
    }

    /// Outposts (multiplayer): the player with the most on an island
    /// holds it, a tie leaves it nobody's, and they take crystals in.
    #[test]
    fn outposts_decide_who_holds_an_island() {
        let mut w = World::new(Arc::new(Rules::builtin()), 60, 20, 3);
        w.multiplayer = true;
        let a = w.add_player("a", "blue", 0, 5000, false);
        let b = w.add_player("b", "red", 0, 5000, false);
        w.add_island(2, 2, 10, 10, Some(a));
        w.add_island(48, 2, 10, 10, Some(b));
        w.add_island(25, 2, 10, 10, None);
        w.spawn("altar", Some(a), 3, 3);
        w.spawn("altar", Some(b), 49, 3);
        for x in 12..25 {
            w.lay_bridge_cell(x, 6, a);
        }
        for x in 35..48 {
            w.lay_bridge_cell(x, 6, b);
        }
        w.step(&[]);
        let held = |w: &World| w.islands[2].owner;
        assert_eq!(held(&w), Some(a), "first come");
        let ob = w.spawn("outpost", Some(b), 30, 3).unwrap();
        w.step(&[]);
        assert_eq!(held(&w), Some(b), "the most Outposts");
        assert!(w.takes_crystals(b, &w.entities[&ob].clone()));
        assert!(w.spawn("outpost", Some(a), 26, 7).is_some());
        w.step(&[]);
        assert_eq!(held(&w), None, "a tie");
        w.spawn("outpost", Some(a), 30, 7);
        w.step(&[]);
        assert_eq!(held(&w), Some(a));
        // Not in a campaign mission.
        w.multiplayer = false;
        let ev = w.step(&[Command { player: a, kind: CommandKind::Raise { type_name: "outpost".into(), x: 6, y: 8 } }]);
        assert!(ev.iter().any(|e| matches!(e, Event::Rejected { reason, .. } if reason.contains("multiplayer"))));
    }

    /// A Workshop has two Production Slots, one more per Upgrade (twice at
    /// most, for its own cost); it takes Knowledge of its alignment only,
    /// for good, and its items leave the Production Window with it.
    #[test]
    fn workshops_put_knowledge_into_production() {
        let mut rules = Rules::builtin();
        let mut rain = rules.units["suncannon"].clone();
        rain.name = "rainCannon".into();
        rain.theme = Some(ns_formats::Theme::Rain);
        rules.units.insert("raincannon".into(), rain);
        let mut w = World::new(Arc::new(rules), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 5000, false);
        w.add_island(2, 3, 30, 14, Some(a));
        w.spawn("priest", Some(a), 3, 4);
        let shop = w.spawn("sunFactory", Some(a), 10, 5).unwrap();
        let slot = |w: &mut World, t: &str| {
            w.step(&[Command { player: a, kind: CommandKind::Slot { workshop: shop, type_name: t.into() } }])
                .into_iter()
                .find_map(|e| match e {
                    Event::Rejected { reason, .. } => Some(reason),
                    _ => None,
                })
        };
        assert!(slot(&mut w, "rainCannon").unwrap().contains("cannot make"), "a Sun Workshop makes Sun units");
        assert_eq!(w.can_slot(a, shop, "rainBattery"), Ok(()), "... and Generators of any kind");
        assert_eq!(slot(&mut w, "sunCannon"), None);
        assert!(slot(&mut w, "sunCannon").unwrap().contains("already"));
        assert_eq!(slot(&mut w, "sunBlocker"), None);
        w.rules = Arc::new({
            let mut r = (*w.rules).clone();
            let mut extra = r.units["suncannon"].clone();
            extra.name = "sunMortar".into();
            r.units.insert("sunmortar".into(), extra);
            r
        });
        assert!(slot(&mut w, "sunMortar").unwrap().contains("Slots"));
        // Upgrades: 800 each, twice.
        for _ in 0..3 {
            w.step(&[Command { player: a, kind: CommandKind::Upgrade { workshop: shop } }]);
        }
        assert_eq!(w.entities[&shop].upgrades, 2);
        assert_eq!(w.player(a).unwrap().storm_power, 5000 - 2 * 800);
        assert_eq!(slot(&mut w, "sunMortar"), None);
        assert_eq!(w.production_window(a), vec!["sunCannon".to_string(), "sunBlocker".into(), "sunMortar".into()]);
        // The Workshop lost, its Knowledge is out of production.
        w.remove_entity(shop);
        assert!(w.production_window(a).is_empty());
    }

    /// A unit takes Energy from a Temple or Generator in range only while
    /// it is built (`tutorial2.english`, "Energy, Part 4").
    #[test]
    fn energy_is_needed_to_build_not_to_run() {
        let mut rules = Rules::builtin();
        rules.units.get_mut("suncannon").unwrap().mana = "s".into();
        rules.units.get_mut("rainbattery").unwrap().theme = Some(ns_formats::Theme::Rain);
        let mut w = World::new(Arc::new(rules), 60, 20, 3);
        let a = w.add_player("a", "blue", 0, 5000, false);
        w.add_island(2, 2, 50, 14, Some(a));
        w.spawn("priest", Some(a), 3, 3);
        let gen = w.spawn("rainBattery", Some(a), 5, 5).unwrap();
        w.generator_range = 14;
        let cannon = w.rules.get("sunCannon").unwrap().clone();
        assert!(w.can_place(a, &cannon, 10, 5).is_ok(), "the Generator's Rain Energy serves a Sun need");
        assert_eq!(w.can_place(a, &cannon, 40, 5), Err("Not enough Energy here".into()));
        let mut thunder = cannon.clone();
        thunder.mana = "t".into();
        assert!(w.can_place(a, &thunder, 10, 5).is_err(), "Rain does not serve Thunder");
        thunder.mana = "ss".into();
        assert!(w.can_place(a, &thunder, 10, 5).is_err(), "one source, one unit of Energy");
        w.players[0].stock = vec!["sunCannon".into()];
        w.step(&[Command { player: a, kind: CommandKind::Build { type_name: "sunCannon".into(), x: 10, y: 5, facing: 0 } }]);
        let id = *w.entities.iter().find(|(_, e)| e.type_name == "sunCannon").unwrap().0;
        w.step(&[]);
        assert_eq!(w.energy_feeds()[&id], vec![gen]);
        // Without its Energy the construction waits ...
        w.remove_entity(gen);
        let at = w.entities[&id].built_permille;
        for _ in 0..TICK_HZ {
            w.step(&[]);
        }
        assert_eq!(w.entities[&id].built_permille, at);
        assert_eq!(w.player(a).unwrap().energy_demand, 1);
        // ... and goes on when a Generator is back.
        w.spawn("rainBattery", Some(a), 5, 5).unwrap();
        for _ in 0..3 * TICK_HZ {
            w.step(&[]);
        }
        assert!(w.entities[&id].complete());
        // A finished unit needs none.
        let g = *w.entities.iter().find(|(_, e)| e.type_name == "rainBattery").unwrap().0;
        w.remove_entity(g);
        w.step(&[]);
        assert!(w.entities[&id].complete() && w.entities[&id].energy == 1);
    }

    /// Energy reaches as the original's `manaReaches` has it:
    /// from the source's far cell less half its footprint, to the centre of
    /// the unit to build, under the range squared plus the square of its
    /// width less one times 0.7071.
    #[test]
    fn energy_reach_is_the_originals() {
        let mut rules = Rules::builtin();
        rules.units.get_mut("rainbattery").unwrap().theme = Some(ns_formats::Theme::Rain);
        let mut w = World::new(Arc::new(rules), 80, 20, 3);
        let a = w.add_player("a", "blue", 0, 5000, false);
        w.add_island(2, 2, 70, 14, Some(a));
        let gen = w.spawn("rainBattery", Some(a), 5, 5).unwrap();
        w.generator_range = 14;
        let (gx, gy) = w.entities[&gen].center();
        let (sx, sy) = (gx - UNIT / 2, gy - UNIT / 2);
        let reach = |dx: i64, foot: i32| w.energy_at(a, "r", sx + dx, sy, foot).is_some();
        assert!(reach(14 * UNIT - 1, 1));
        assert!(!reach(14 * UNIT, 1), "strictly inside the range");
        // A unit three wide reaches sqrt(14^2 + 2) cells.
        assert!(reach(14 * UNIT, 3));
        assert!(reach(14 * UNIT + 18, 3));
        assert!(!reach(14 * UNIT + 19, 3));
        // The source's point is half a cell up and left of its centre.
        assert!(!w.energy_at(a, "r", gx + 14 * UNIT - UNIT / 2, sy, 1).is_some());
        assert!(w.energy_at(a, "r", gx - 14 * UNIT, sy, 1).is_some());
    }

    /// `superAlly` (1 in the released `setup.cfg`): one who has allied with
    /// a player lends him the Energy of his Temples and Generators and the
    /// ground of his islands; without it, or without the alliance, neither.
    #[test]
    fn allies_share_energy_and_ground() {
        let make = |super_ally: bool| {
            let mut rules = Rules::builtin();
            rules.units.get_mut("suncannon").unwrap().mana = "s".into();
            rules.units.get_mut("rainbattery").unwrap().theme = Some(ns_formats::Theme::Rain);
            rules.super_ally = super_ally;
            let mut w = World::new(Arc::new(rules), 60, 20, 3);
            let a = w.add_player("a", "blue", 0, 0, false);
            let b = w.add_player("b", "red", 1, 0, false);
            w.add_island(2, 2, 20, 14, Some(a));
            w.add_island(22, 2, 20, 14, Some(b));
            w.spawn("priest", Some(a), 3, 3);
            w.spawn("priest", Some(b), 40, 14);
            w.spawn("rainBattery", Some(b), 24, 5).unwrap();
            (w, a, b)
        };
        let (mut w, a, b) = make(true);
        let cannon = w.rules.get("sunCannon").unwrap().clone();
        assert_eq!(w.can_place(a, &cannon, 16, 5), Err("Not enough Energy here".into()), "not allied");
        w.players.iter_mut().find(|p| p.id == b).unwrap().allies |= 1 << a;
        assert!(w.can_place(a, &cannon, 16, 5).is_ok(), "b's Generator serves a");
        assert!(w.can_place(a, &cannon, 26, 9).is_ok(), "on b's island");
        assert!(w.can_place(b, &cannon, 16, 5).is_err(), "a has not allied with b");
        let (mut w, a, b) = make(false);
        w.players.iter_mut().find(|p| p.id == b).unwrap().allies |= 1 << a;
        assert!(w.can_place(a, &cannon, 16, 5).is_err() && w.can_place(a, &cannon, 26, 9).is_err(), "no superAlly");
    }

    fn blast_rules() -> Arc<Rules> {
        let mut rules = Rules::builtin();
        rules.units.get_mut("suncannon").unwrap().group = "cannon".into();
        Arc::new(rules)
    }

    /// "When shooting units explode they also damage every other unit
    /// nearby! They may explode from that damage in a chain reaction."
    #[test]
    fn shooters_explode_in_a_chain() {
        let mut w = World::new(blast_rules(), 40, 20, 3);
        let a = w.add_player("a", "blue", 0, 5000, false);
        let b = w.add_player("b", "red", 1, 5000, false);
        w.add_island(2, 2, 30, 14, Some(a));
        w.spawn("priest", Some(a), 3, 3);
        w.spawn("priest", Some(b), 30, 14);
        let first = w.spawn("sunCannon", Some(a), 10, 5).unwrap();
        let second = w.spawn("sunCannon", Some(a), 13, 5).unwrap();
        let third = w.spawn("sunCannon", Some(a), 16, 5).unwrap();
        let wall = w.spawn("sunBlocker", Some(a), 8, 8).unwrap();
        for id in [first, second, third, wall] {
            let e = w.entities.get_mut(&id).unwrap();
            e.built_permille = 1000;
        }
        let full = w.entities[&third].hp;
        w.entities.get_mut(&second).unwrap().hp = 200 * rules::MILLI;
        assert!(w.harm(first, full, Some(b)));
        w.step(&[]);
        assert!(w.entities.contains_key(&second), "the blast lands a tick later");
        w.step(&[]);
        assert!(!w.entities.contains_key(&second), "the second goes up too");
        assert_eq!(w.entities[&wall].hp, full * 2000 / 600 - 301 * rules::MILLI, "half the hit points and one more");
        assert_eq!(w.entities[&third].hp, full);
        w.step(&[]);
        assert_eq!(w.entities[&third].hp, full - 301 * rules::MILLI, "... and so on down the line");
        // A Tower does not explode.
        w.entities.get_mut(&wall).unwrap().hp = 1;
        let near = w.spawn("sunCannon", Some(a), 10, 12).unwrap();
        let before = w.entities[&near].hp;
        assert!(w.harm(wall, 10 * rules::MILLI, Some(b)));
        w.step(&[]);
        w.step(&[]);
        assert_eq!(w.entities[&near].hp, before);
    }

    /// Salvage gives back a quarter, less for damage, nothing past half;
    /// it does not explode, but bridge is affected as if it had: cracked
    /// bridge crumbles, normal bridge cracks, hard bridge holds.
    #[test]
    fn salvage_spares_units_not_bridges() {
        let mut w = World::new(blast_rules(), 40, 24, 3);
        let a = w.add_player("a", "blue", 0, 5000, false);
        w.add_island(2, 2, 20, 14, Some(a));
        w.spawn("priest", Some(a), 3, 3);
        let cannon = w.spawn("sunCannon", Some(a), 10, 13).unwrap();
        let other = w.spawn("sunCannon", Some(a), 13, 13).unwrap();
        for id in [cannon, other] {
            w.entities.get_mut(&id).unwrap().built_permille = 1000;
        }
        let max = w.entities[&cannon].hp;
        assert_eq!(w.salvage_value(cannon), 100);
        w.entities.get_mut(&cannon).unwrap().hp = max * 2 / 3;
        assert_eq!(w.salvage_value(cannon), 66);
        w.entities.get_mut(&cannon).unwrap().hp = max / 2 - 1;
        assert_eq!(w.salvage_value(cannon), 0);
        w.entities.get_mut(&cannon).unwrap().hp = max;
        for x in 9..=13 {
            w.lay_bridge_cell(x, 16, a);
        }
        w.cells[(16 * w.width + 10) as usize].bridge_hp = world::CRACK;
        w.cells[(16 * w.width + 12) as usize].hardened = true;
        w.step(&[]);
        let power = w.player(a).unwrap().storm_power;
        let ev = w.step(&[Command { player: a, kind: CommandKind::Sell { entity: cannon } }]);
        assert_eq!(w.player(a).unwrap().storm_power, power + 100);
        assert!(ev.contains(&Event::BridgeFell { x: 10, y: 16 }), "{ev:?}");
        assert_eq!(w.cell(10, 16).unwrap().ground, Ground::Sky);
        assert!(w.cracked(11, 16) && w.cracked(9, 16) && w.cracked(13, 16));
        assert!(!w.cracked(12, 16), "hard bridge holds");
        w.step(&[]);
        assert_eq!(w.entities[&other].hp, max, "no explosion");
    }

    /// "When a bridge piece first appears in the Production Window it is
    /// cracked, but if the piece remains in the Window for a few seconds it
    /// becomes more solid."
    #[test]
    fn bridge_pieces_ripen_in_the_window() {
        let rules = Arc::new(Rules::builtin());
        let mut w = World::new(rules, 30, 20, 1);
        let p = w.add_player("a", "blue", 0, 5000, false);
        w.add_island(2, 2, 5, 5, Some(p));
        w.spawn("priest", Some(p), 3, 3);
        w.step(&[]);
        assert!(w.pieces(p)[0].is_some());
        assert!(!w.piece_solid(p, 0));
        let ev = w.step(&[Command { player: p, kind: CommandKind::Bridge { slot: 0, x: 7, y: 3, rotation: 0 } }]);
        assert!(ev.iter().any(|e| matches!(e, Event::BridgePlaced { .. })), "{ev:?}");
        assert!(w.cracked(7, 3), "a fresh piece lays cracked bridge");
        for _ in 0..world::RIPEN {
            w.step(&[]);
        }
        // The piece dealt with the first is ripe now.
        let slot = 1;
        assert!(w.pieces(p)[slot].is_some() && w.piece_solid(p, slot));
        let fit = (0..4).flat_map(|r| (2..8).map(move |y| (r, y))).find(|&(r, y)| w.can_bridge(p, slot, 7, y, r).is_ok() && !w.bridge_cells(p, slot, 7, y, r).contains(&(7, 3)));
        if let Some((r, y)) = fit {
            w.step(&[Command { player: p, kind: CommandKind::Bridge { slot: slot as u8, x: 7, y, rotation: r } }]);
            let cells = (0..w.width).flat_map(|x| (0..w.height).map(move |y| (x, y))).filter(|&(x, y)| matches!(w.cell(x, y).unwrap().ground, Ground::Bridge(_)) && (x, y) != (7, 3));
            assert!(cells.into_iter().all(|(x, y)| !w.cracked(x, y)), "a ripe piece lays solid bridge");
        }
    }
}
