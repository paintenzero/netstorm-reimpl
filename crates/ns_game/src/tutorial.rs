//! The tutorials' scripted steps.
//!
//! A tutorial's pages are its mission file's sections `A.`, `B.`, ... The
//! original's `LevelState` keeps the current letter. Every
//! command, and every frame, is passed to the tutorial's step function,
//! which moves to the next letter once the
//! player has done what the page asked. After a short delay `update` opens
//! the new letter's page ("B."). Advancing waits while a page is still due
//! (`pending`).
//!
//! All six tutorials are scripted here. "Bridge the Gap":
//!
//! | page | leaves when                                                    |
//! |------|----------------------------------------------------------------|
//! | A    | `ViewHome` (F4), or a bridge is down                           |
//! | B    | more than 7 bridge cells                                       |
//! | C    | more than 18 bridge cells; then the geysers appear  |
//! | D    | a geyser is attached to the player's ground                    |
//! | E    | 200 Storm Power: the Priest's first crystal |
//! | F    | 600 Storm Power: his third                          |
//!
//! While on A, picking a bridge piece (`CanonGumpSelected`) is refused
//! with the `NoBridgeYet` page.
//!
//! "Secret Workshop", counting types as the original's
//! per-type tallies do (by type flag):
//!
//! | page | leaves when                                                    |
//! |------|----------------------------------------------------------------|
//! | A    | a Temple stands (flag 0x200); the page sets Unit Rate to fast and Generator Range to short (options 1 and 3) |
//! | B    | a Workshop stands (flag 0x4000)                                |
//! | C    | the Sun Disc Thrower is in the Production Window; selecting the Temple meanwhile opens `NotVortex` |
//! | D    | one Sun Disc Thrower                                           |
//! | E    | two                                                            |
//! | F    | 4 seconds after the Temple is selected (its Energy range) |
//! | G    | four Sun Disc Throwers                                         |
//! | H    | 2 seconds after a Salvage                           |
//!
//! "Capture The Priest", its enemy idle and without a Temple
//! (`aiOff`, `aiNoTemple`), so bridging to his island takes it:
//!
//! | page | leaves when                                                    |
//! |------|----------------------------------------------------------------|
//! | A    | a Storm Crystal is delivered (`StormCrystalEaten`)              |
//! | B    | the player holds the enemy's home island  |
//! | C    | the Sun Disc Thrower is in the Production Window               |
//! | D    | the page teaches the Wind Generator; a Generator is in the window |
//! | E    | a Sun Disc Thrower stands off the home island, not on a bridge (`PieceDropped`) |
//! | F    | the enemy Priest is incapacitated                   |
//! | G    | a transport of the player picks him up (`CarrierAboutToPickup`) |
//!
//! "Tactical Combat"; the Altar (`dais`) is denied until F:
//!
//! | page | leaves when                                                    |
//! |------|----------------------------------------------------------------|
//! | A    | the Sun Disc Thrower and the Wind Generator are in the Production Window |
//! | B    | no enemy Sun Cannon is left            |
//! | C    | the page teaches the Sun Cannon; it is in the window |
//! | D    | no enemy Sun Disc Thrower is left                              |
//! | E    | a Golem picks up the enemy Priest (`CarrierAboutToPickup`)      |
//! | F    | the Altar is allowed and one stands                 |
//! | G    | the Priest is bound to it (`PriestDropOnAltar`)                |
//! | H    | the Sacrifice is done (`SacrificeDone`)                        |
//!
//! "Subtle Defense"; while it runs, losing the Temple opens
//! `VortexDestroyed`, and from C on losing a Workshop item opens
//! `FactoryDestroyed`, once each:
//!
//! | page | leaves when                                                    |
//! |------|----------------------------------------------------------------|
//! | A    | a Thunder Cannon's missile hits a Stone Tower (`MissileHitTarget`) |
//! | B    | Disc Thrower, Sun Cannon, Stone Tower and Wind Generator are in the window |
//! | C    | a few seconds after the Whirligig Base is selected, or once it and the Thunder Cannon are gone |
//! | D    | the Thunder Cannon and the Whirligig Base are destroyed        |
//! | E    | a Golem learns a Spell from an Obelisk                         |
//! | F    | the enemy Priest is Sacrificed                                 |
//!
//! "Air Transport" (inline in the dispatcher):
//!
//! | page | leaves when                                                    |
//! |------|----------------------------------------------------------------|
//! | A    | an Air Ship and a Wind Generator stand                         |
//! | B    | a Storm Crystal is delivered                                   |
//! | C    | the page teaches the Crossbow; it is in the window  |
//! | D    | one Crossbow stands                                            |
//! | E    | no Sun Disc Thrower, Whirligig Base or Thunder Cannon is left  |

use crate::session::Game;
use ns_sim::{CommandKind, Ground, PlayerId, TICK_HZ};

/// Seconds from finishing a step to its next page (the step's alarm).
const INTERVAL: f64 = 1.0;

/// Something the player did that a step listens for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    /// "View Home Temple" (F4 or H).
    ViewHome,
    /// A bridge piece was picked up from the Production Window.
    PickBridge,
    /// One of the player's Temples was selected (left-click: its range).
    SelectTemple,
    /// Something was salvaged.
    Salvage,
    /// A Whirligig Base was selected.
    SelectAviary,
}

/// What the board looks like to a step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub bridges: usize,
    pub attached: usize,
    pub power: i64,
    /// Finished Temples and Workshops of the player.
    pub temples: usize,
    pub workshops: usize,
    /// The Sun Disc Thrower is in the Production Window ...
    pub archer_ready: bool,
    /// ... and so many are laid down.
    pub archers: usize,
    /// The step's alarm has gone off.
    pub alarm: bool,
    /// A Storm Crystal reached the player's Temple.
    pub delivered: bool,
    /// The player holds another player's home island.
    pub enemy_island: bool,
    /// A Generator is in the Production Window.
    pub battery_ready: bool,
    /// A Sun Disc Thrower stands off the home island, not on a bridge.
    pub archer_abroad: bool,
    /// An enemy Priest is incapacitated ...
    pub priest_down: bool,
    /// ... or carried off by one of the player's transports ...
    pub captured: bool,
    /// ... by a Golem ...
    pub golem_captured: bool,
    /// ... and bound to the player's Altar.
    pub chained: bool,
    /// The player Sacrificed a Priest.
    pub sacrificed: bool,
    /// Finished Altars of the player.
    pub altars: usize,
    /// Enemy Sun Cannons, Sun Disc Throwers, Thunder Cannons and
    /// Whirligig Bases still standing.
    pub enemy_cannons: usize,
    pub enemy_archers: usize,
    pub enemy_thunder: usize,
    pub enemy_aviaries: usize,
    /// In the Production Window: the Sun Cannon, the Wind Generator, the
    /// Stone Tower, the Crossbow.
    pub cannon_ready: bool,
    pub wind_battery_ready: bool,
    pub blocker_ready: bool,
    pub crossbow_ready: bool,
    /// Standing: Air Ships, Wind Generators, Crossbows of the player.
    pub balloons: usize,
    pub wind_batteries: usize,
    pub crossbows: usize,
    /// A Thunder Cannon's missile hit a Stone Tower.
    pub blocker_hit: bool,
    /// A Golem of the player learned a Spell.
    pub spell_learned: bool,
}

/// What a step decided.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub advance: bool,
    /// The cue is refused (a bridge piece during A).
    pub refuse: bool,
    /// Make the geysers.
    pub geysers: bool,
    /// Open a correction page.
    pub page: Option<&'static str>,
    /// Set the step's alarm, in seconds.
    pub alarm: Option<u32>,
}

/// "Bridge the Gap".
pub fn first(letter: u8, p: Progress, cue: Option<Cue>) -> Step {
    let mut s = Step::default();
    match letter {
        b'A' => {
            s.advance = cue == Some(Cue::ViewHome) || p.bridges > 0;
            s.refuse = cue == Some(Cue::PickBridge);
        }
        b'B' => s.advance = p.bridges > 7,
        b'C' => {
            s.advance = p.bridges > 18;
            s.geysers = s.advance;
        }
        b'D' => s.advance = p.attached > 0,
        b'E' => s.advance = p.power >= 200,
        b'F' => s.advance = p.power >= 600,
        _ => {}
    }
    s
}

/// "Secret Workshop".
pub fn second(letter: u8, p: Progress, cue: Option<Cue>) -> Step {
    let mut s = Step::default();
    match letter {
        b'A' => s.advance = p.temples > 0,
        b'B' => s.advance = p.workshops > 0,
        b'C' => {
            s.advance = p.archer_ready;
            if cue == Some(Cue::SelectTemple) && !s.advance {
                s.page = Some("NotVortex");
            }
        }
        b'D' => s.advance = p.archers >= 1,
        b'E' => s.advance = p.archers >= 2,
        b'F' => {
            s.advance = p.alarm;
            if cue == Some(Cue::SelectTemple) {
                s.alarm = Some(4);
            }
        }
        b'G' => s.advance = p.archers >= 4,
        b'H' => {
            s.advance = p.alarm;
            if cue == Some(Cue::Salvage) {
                s.alarm = Some(2);
            }
        }
        _ => {}
    }
    s
}

/// "Capture The Priest".
pub fn third(letter: u8, p: Progress) -> Step {
    let advance = match letter {
        b'A' => p.delivered,
        b'B' => p.enemy_island,
        b'C' => p.archer_ready,
        b'D' => p.battery_ready,
        b'E' => p.archer_abroad,
        b'F' => p.priest_down || p.captured,
        b'G' => p.captured,
        _ => false,
    };
    Step { advance, ..Default::default() }
}

/// "Tactical Combat".
pub fn fourth(letter: u8, p: Progress) -> Step {
    let advance = match letter {
        b'A' => p.archer_ready && p.wind_battery_ready,
        b'B' => p.enemy_cannons == 0,
        b'C' => p.cannon_ready,
        b'D' => p.enemy_archers == 0,
        b'E' => p.golem_captured,
        b'F' => p.altars > 0,
        b'G' => p.chained,
        b'H' => p.sacrificed,
        _ => false,
    };
    Step { advance, ..Default::default() }
}

/// "Subtle Defense".
pub fn fifth(letter: u8, p: Progress, cue: Option<Cue>) -> Step {
    let mut s = Step::default();
    match letter {
        b'A' => s.advance = p.blocker_hit,
        b'B' => s.advance = p.archer_ready && p.cannon_ready && p.blocker_ready && p.wind_battery_ready,
        b'C' => {
            s.advance = p.alarm || p.enemy_thunder == 0 && p.enemy_aviaries == 0;
            if cue == Some(Cue::SelectAviary) {
                s.alarm = Some(3);
            }
        }
        b'D' => s.advance = p.enemy_thunder == 0 && p.enemy_aviaries == 0,
        b'E' => s.advance = p.spell_learned,
        b'F' => s.advance = p.sacrificed,
        _ => {}
    }
    s
}

/// "Air Transport".
pub fn sixth(letter: u8, p: Progress) -> Step {
    let advance = match letter {
        b'A' => p.balloons > 0 && p.wind_batteries > 0,
        b'B' => p.delivered,
        b'C' => p.crossbow_ready,
        b'D' => p.crossbows >= 1,
        b'E' => p.enemy_archers == 0 && p.enemy_aviaries == 0 && p.enemy_thunder == 0,
        _ => false,
    };
    Step { advance, ..Default::default() }
}

#[derive(Clone, Debug)]
pub struct Tutorial {
    /// `tutorialNumber`.
    pub number: i64,
    /// The page the player is on ('A'...).
    pub letter: u8,
    /// When the current letter's page opens, while it is due.
    due: Option<f64>,
    /// When the step's alarm goes off.
    alarm: Option<f64>,
    /// A crystal was delivered while on this letter ...
    delivered: bool,
    /// ... a Priest Sacrificed, a Stone Tower hit by a Thunder Cannon, a
    /// Spell learned by a Golem.
    sacrificed: bool,
    blocker_hit: bool,
    spell_learned: bool,
    /// `VortexDestroyed` and `FactoryDestroyed` were told.
    told: [bool; 2],
}

impl Tutorial {
    /// The tutorial of a mission (`tutorialNumber`), if it is scripted.
    pub fn new(number: i64) -> Option<Self> {
        matches!(number, 1..=6).then_some(Tutorial {
            number,
            letter: b'A',
            due: None,
            alarm: None,
            delivered: false,
            sacrificed: false,
            blocker_hit: false,
            spell_learned: false,
            told: [false; 2],
        })
    }

    /// The page of the current letter (`F8` shows it again).
    pub fn page(&self) -> String {
        format!("{}.", self.letter as char)
    }

    /// Runs the step for this frame (`cue` is what the player just did).
    /// Returns whether the cue is refused, and a correction page to open.
    pub fn step(&mut self, game: &mut Game, cue: Option<Cue>, now: f64) -> (bool, Option<&'static str>) {
        let me = game.me;
        if self.number == 2 && self.letter == b'A' {
            // Unit Rate fast (8 seconds), Generator Range short (14).
            game.world.unit_refresh = 8 * TICK_HZ;
            game.world.generator_range = 14;
        }
        // Page B lets the Sun Workshop be built.
        if self.number == 2 && self.letter == b'B' {
            if let Some(p) = game.world.players.iter_mut().find(|p| p.id == me) {
                if !p.allowed.is_empty() && !p.allowed.iter().any(|t| t == "sunfactory") {
                    p.allowed.push("sunfactory".into());
                }
            }
        }
        // Pages that teach or allow a type, and the
        // fast Unit Rate of the later tutorials (option 1 set to 2).
        let teach = match (self.number, self.letter) {
            (3, b'D') => Some("windbattery"),
            (4, b'C') => Some("suncannon"),
            (6, b'C') => Some("windarcher"),
            _ => None,
        };
        if let Some(t) = teach {
            if let Some(p) = game.world.players.iter_mut().find(|p| p.id == me) {
                if !p.tech.is_empty() && !p.tech.iter().any(|n| n == t) {
                    p.tech.push(t.into());
                }
                if !p.allowed.is_empty() && !p.allowed.iter().any(|n| n == t) {
                    p.allowed.push(t.into());
                }
            }
        }
        if self.number == 4 && self.letter >= b'F' {
            if let Some(p) = game.world.players.iter_mut().find(|p| p.id == me) {
                for t in ["altar", "dais"] {
                    if !p.allowed.is_empty() && !p.allowed.iter().any(|n| n == t) {
                        p.allowed.push(t.into());
                    }
                }
            }
        }
        if matches!(self.number, 4..=6) && self.letter == b'A' {
            game.world.unit_refresh = 8 * TICK_HZ;
        }
        for e in std::mem::take(&mut game.seen) {
            match e {
                ns_sim::Event::CrystalDelivered { player, .. } => self.delivered |= player == me,
                ns_sim::Event::Sacrificed { by, .. } => self.sacrificed |= by == me,
                ns_sim::Event::SpellLearned { id, .. } => {
                    let w = &game.world;
                    self.spell_learned |= w.entities.get(&id).is_some_and(|e| {
                        e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.kind != ns_sim::Kind::Priest)
                    });
                }
                ns_sim::Event::Hit { x, y, .. } => {
                    let w = &game.world;
                    self.blocker_hit |= w.entities.values().any(|e| {
                        let (x0, y0, x1, y1) = e.rect();
                        e.type_name.eq_ignore_ascii_case("sunBlocker") && (x0..=x1).contains(&x) && (y0..=y1).contains(&y)
                    });
                }
                _ => {}
            }
        }
        let w = &game.world;
        let archer = |n: &str| n.eq_ignore_ascii_case("sunArcher");
        let home = w.player(me).map_or(u16::MAX, |p| p.home_island);
        let rule = |e: &ns_sim::world::Entity| w.rules.get(&e.type_name);
        let enemy_priest = |e: &&ns_sim::world::Entity| e.owner.is_some_and(|o| o != me) && rule(e).is_some_and(|r| r.kind == ns_sim::Kind::Priest);
        let mine = |id: Option<ns_sim::world::EntityId>| id.and_then(|i| w.entities.get(&i)).is_some_and(|c| c.owner == Some(me));
        let window = w.production_window(me);
        let ready = |t: &str| window.iter().any(|n| n.eq_ignore_ascii_case(t));
        let count = |t: &str, f: &dyn Fn(Option<PlayerId>) -> bool| {
            w.entities.values().filter(|e| e.complete() && f(e.owner) && e.type_name.eq_ignore_ascii_case(t)).count()
        };
        let enemy_count = |t: &str| count(t, &|o| o.is_some_and(|o| o != me));
        let my_count = |t: &str| count(t, &|o| o == Some(me));
        let p = Progress {
            bridges: w.cells.iter().filter(|c| c.ground == Ground::Bridge(me)).count(),
            attached: w.attached_geysers(me),
            power: w.player(me).map_or(0, |p| p.storm_power),
            temples: w.entities.values().filter(|e| w.is_temple_of(me, e)).count(),
            workshops: w.entities.values().filter(|e| w.is_workshop_of(me, e)).count(),
            archer_ready: w.production_window(me).iter().any(|n| archer(n)),
            archers: w.entities.values().filter(|e| e.owner == Some(me) && archer(&e.type_name)).count(),
            alarm: self.alarm.is_some_and(|t| now >= t),
            delivered: self.delivered,
            enemy_island: w.islands.iter().any(|i| i.owner == Some(me) && i.home_of.is_some_and(|o| o != me)),
            battery_ready: w.production_window(me).iter().any(|n| w.rules.get(n).is_some_and(|r| r.kind == ns_sim::Kind::Battery)),
            archer_abroad: w.entities.values().filter(|e| e.owner == Some(me) && archer(&e.type_name)).any(|e| {
                matches!(w.cell(e.x, e.y).map(|c| c.ground), Some(Ground::Island(i)) if i != home)
            }),
            priest_down: w.entities.values().filter(enemy_priest).any(|e| e.stunned),
            captured: w.entities.values().filter(enemy_priest).any(|e| mine(e.held_by)),
            golem_captured: w.entities.values().filter(enemy_priest).any(|e| {
                e.held_by.and_then(|c| w.entities.get(&c)).is_some_and(|c| c.owner == Some(me) && c.type_name.eq_ignore_ascii_case("sunWalker"))
            }),
            chained: w.entities.values().filter(enemy_priest).any(|e| w.chained_to(e).and_then(|a| w.entities.get(&a)).is_some_and(|a| a.owner == Some(me))),
            sacrificed: self.sacrificed,
            altars: w.entities.values().filter(|e| w.is_altar_of(me, e)).count(),
            enemy_cannons: enemy_count("sunCannon"),
            enemy_archers: enemy_count("sunArcher"),
            enemy_thunder: enemy_count("thunderCannon"),
            enemy_aviaries: enemy_count("sunAviary"),
            cannon_ready: ready("sunCannon"),
            wind_battery_ready: ready("windBattery"),
            blocker_ready: ready("sunBlocker"),
            crossbow_ready: ready("windArcher"),
            balloons: my_count("windBalloon"),
            wind_batteries: my_count("windBattery"),
            crossbows: my_count("windArcher"),
            blocker_hit: self.blocker_hit,
            spell_learned: self.spell_learned,
        };
        // "Subtle Defense" warns once of a lost Temple, and from C on of
        // a lost Workshop item.
        let mut warn = None;
        if self.number == 5 {
            if !self.told[0] && my_count("windVortex") == 0 {
                self.told[0] = true;
                warn = Some("VortexDestroyed");
            } else if !self.told[1] && self.letter >= b'C' && !(p.archer_ready && p.cannon_ready && p.blocker_ready && p.wind_battery_ready) {
                self.told[1] = true;
                warn = Some("FactoryDestroyed");
            }
        }
        let mut s = match self.number {
            2 => second(self.letter, p, cue),
            3 => third(self.letter, p),
            4 => fourth(self.letter, p),
            5 => fifth(self.letter, p, cue),
            6 => sixth(self.letter, p),
            _ => first(self.letter, p, cue),
        };
        s.page = s.page.or(warn);
        if let (Some(secs), None) = (s.alarm, self.alarm) {
            self.alarm = Some(now + secs as f64);
        }
        // `advance_if_ready`: not while the last page is still due.
        if s.advance && self.due.is_none() {
            self.letter += 1;
            self.due = Some(now + INTERVAL);
            self.alarm = None;
            self.delivered = false;
            self.sacrificed = false;
            self.blocker_hit = false;
            self.spell_learned = false;
            if s.geysers {
                game.issue(CommandKind::Geysers);
            }
        }
        (s.refuse, s.page)
    }
    /// The page to open now, once its delay is over and the player is not
    /// holding anything.
    pub fn page_due(&mut self, now: f64, busy: bool) -> Option<String> {
        match self.due {
            Some(t) if now >= t && !busy => {
                self.due = None;
                Some(self.page())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(bridges: usize, attached: usize, power: i64) -> Progress {
        Progress { bridges, attached, power, ..Default::default() }
    }

    #[test]
    fn bridge_the_gap() {
        // A: scrolling; F4 goes on, a bridge piece is refused.
        assert!(!first(b'A', at(0, 0, 0), None).advance);
        assert!(first(b'A', at(0, 0, 0), Some(Cue::ViewHome)).advance);
        let pick = first(b'A', at(0, 0, 0), Some(Cue::PickBridge));
        assert!(pick.refuse && !pick.advance);
        assert!(!first(b'B', at(0, 0, 0), Some(Cue::PickBridge)).refuse);
        // B and C count bridge cells; C makes the geysers.
        assert!(!first(b'B', at(7, 0, 0), None).advance);
        assert!(first(b'B', at(8, 0, 0), None).advance);
        assert!(!first(b'C', at(18, 0, 0), None).advance);
        assert_eq!(first(b'C', at(19, 0, 0), None), Step { advance: true, geysers: true, ..Default::default() });
        // D: a geyser attached; E and F: Storm Power.
        assert!(first(b'D', at(19, 1, 0), None).advance);
        assert!(!first(b'E', at(19, 1, 199), None).advance);
        assert!(first(b'E', at(19, 1, 200), None).advance);
        assert!(!first(b'F', at(19, 1, 599), None).advance);
        assert!(first(b'F', at(19, 1, 600), None).advance);
        assert!(!first(b'G', at(99, 9, 9999), None).advance);
    }

    #[test]
    fn secret_workshop() {
        let p = |f: &dyn Fn(&mut Progress)| {
            let mut p = Progress::default();
            f(&mut p);
            p
        };
        assert!(!second(b'A', p(&|_| {}), None).advance);
        assert!(second(b'A', p(&|p| p.temples = 1), None).advance);
        assert!(second(b'B', p(&|p| p.workshops = 1), None).advance);
        assert_eq!(second(b'C', p(&|_| {}), Some(Cue::SelectTemple)).page, Some("NotVortex"));
        assert!(second(b'C', p(&|p| p.archer_ready = true), None).advance);
        assert!(second(b'D', p(&|p| p.archers = 1), None).advance);
        assert!(!second(b'E', p(&|p| p.archers = 1), None).advance);
        assert!(second(b'E', p(&|p| p.archers = 2), None).advance);
        assert_eq!(second(b'F', p(&|_| {}), Some(Cue::SelectTemple)).alarm, Some(4));
        assert!(second(b'F', p(&|p| p.alarm = true), None).advance);
        assert!(!second(b'G', p(&|p| p.archers = 3), None).advance);
        assert!(second(b'G', p(&|p| p.archers = 4), None).advance);
        assert_eq!(second(b'H', p(&|_| {}), Some(Cue::Salvage)).alarm, Some(2));
        assert!(second(b'H', p(&|p| p.alarm = true), None).advance);
    }

    /// "Bridge the Gap" on the real map: F4 leaves page A, bridges lead
    /// through B and C, and C brings the geysers.
    #[test]
    fn bridge_the_gap_on_its_map() {
        use std::sync::Arc;
        let Some(dir) = ns_formats::find_game_dir() else { return };
        let data = ns_formats::GameData::load(dir, &[]).unwrap();
        let rules = Arc::new(ns_sim::Rules::from_data(&data));
        let m = data.mission("tutorial1", "english").unwrap();
        let fort = data.fort("BridgeTheGap").unwrap().unwrap();
        let setup = ns_sim::MatchSetup::from_mission_fort(7, &m, &fort);
        let mut game = Game::new(&setup, rules, 1, crate::session::Net::Local);
        let mut t = Tutorial::new(m.int("tutorialNumber").unwrap()).unwrap();
        // Page A: scrolling about does nothing; a bridge piece is refused.
        assert!(!t.step(&mut game, None, 0.0).0);
        assert!(t.step(&mut game, Some(Cue::PickBridge), 0.0).0);
        assert_eq!(t.letter, b'A');
        t.step(&mut game, Some(Cue::ViewHome), 1.0);
        assert_eq!(t.letter, b'B');
        assert_eq!(t.page_due(1.5, false), None);
        assert_eq!(t.page_due(2.0, true), None, "not while a piece is held");
        assert_eq!(t.page_due(2.0, false).as_deref(), Some("B."));
        // Bridges out of the home island.
        let w = &game.world;
        let isl = w.islands[w.players[0].home_island as usize].clone();
        let sky: Vec<(i32, i32)> = (isl.y - 3..isl.y + isl.h + 3)
            .flat_map(|y| (isl.x - 3..isl.x + isl.w + 3).map(move |x| (x, y)))
            .filter(|&(x, y)| w.cell(x, y).is_some_and(|c| c.ground == Ground::Sky))
            .collect();
        for &(x, y) in &sky[..8] {
            game.world.lay_bridge_cell(x, y, 1);
        }
        t.step(&mut game, None, 3.0);
        assert_eq!(t.page_due(4.0, false).as_deref(), Some("C."));
        assert!(game.outbox.is_empty());
        for &(x, y) in &sky[8..19] {
            game.world.lay_bridge_cell(x, y, 1);
        }
        t.step(&mut game, None, 5.0);
        assert_eq!(t.letter, b'D');
        let cmds = std::mem::take(&mut game.outbox);
        assert_eq!(cmds.len(), 1);
        game.world.step(&cmds);
        let geysers = game.world.entities.values().filter(|e| e.type_name.eq_ignore_ascii_case("geyser")).count();
        assert_eq!(geysers, 3);
        assert_eq!(t.page_due(6.0, false).as_deref(), Some("D."));
    }

    /// "Secret Workshop" played through on its map: the Priest raises a
    /// Wind Temple and a Sun Workshop, the Disc Thrower goes into
    /// production, and the Temple's Energy (14 cells here) decides where
    /// it may be laid.
    #[test]
    fn secret_workshop_on_its_map() {
        use ns_sim::{Command, World};
        use std::sync::Arc;
        let Some(dir) = ns_formats::find_game_dir() else { return };
        let data = ns_formats::GameData::load(dir, &[]).unwrap();
        let rules = Arc::new(ns_sim::Rules::from_data(&data));
        let m = data.mission("tutorial2", "english").unwrap();
        let fort = data.fort("SecretWorkshop").unwrap().unwrap();
        let setup = ns_sim::MatchSetup::from_mission_fort(7, &m, &fort);
        let mut game = Game::new(&setup, rules, 1, crate::session::Net::Local);
        let mut t = Tutorial::new(2).unwrap();
        let me = game.me;
        let mut now = 0.0;
        let run = |game: &mut Game, t: &mut Tutorial, now: &mut f64, cmds: Vec<CommandKind>, secs: i64| {
            let cmds: Vec<Command> = cmds.into_iter().map(|kind| Command { player: me, kind }).collect();
            let mut ev = game.world.step(&cmds);
            for _ in 0..secs * TICK_HZ {
                ev.extend(game.world.step(&[]));
                *now += 1.0 / TICK_HZ as f64;
                t.step(game, None, *now);
                t.page_due(*now, false);
            }
            ev
        };
        let spot = |w: &World, name: &str| -> (i32, i32) {
            let r = w.rules.get(name).unwrap().clone();
            let home = &w.islands[w.players[0].home_island as usize];
            let (hx, hy) = (home.x + home.w / 2, home.y + home.h / 2);
            (home.y..home.y + home.h)
                .flat_map(|y| (home.x..home.x + home.w).map(move |x| (x, y)))
                .filter(|&(x, y)| w.can_place(me, &r, x, y).is_ok())
                .min_by_key(|&(x, y)| ((x - hx).pow(2) + (y - hy).pow(2), x, y))
                .unwrap_or_else(|| panic!("no room for {name}"))
        };
        t.step(&mut game, None, now);
        assert_eq!(game.world.generator_range, 14);
        let (x, y) = spot(&game.world, "windVortex");
        let ev = run(&mut game, &mut t, &mut now, vec![CommandKind::Raise { type_name: "windVortex".into(), x, y }], 60);
        assert!(!ev.iter().any(|e| matches!(e, ns_sim::Event::Rejected { .. })), "{ev:?}");
        assert_eq!(t.letter, b'B', "the Temple stands");
        let (x, y) = spot(&game.world, "sunFactory");
        run(&mut game, &mut t, &mut now, vec![CommandKind::Raise { type_name: "sunFactory".into(), x, y }], 60);
        assert_eq!(t.letter, b'C', "the Workshop stands");
        run(&mut game, &mut t, &mut now, vec![CommandKind::Produce { type_name: "sunArcher".into() }], 2);
        assert_eq!(t.letter, b'D', "the Disc Thrower is in production");
        assert!(game.world.can_place(me, game.world.rules.get("sunArcher").unwrap(), 0, 0).is_err());
        let (x, y) = spot(&game.world, "sunArcher");
        let before = game.world.player(me).unwrap().storm_power;
        run(&mut game, &mut t, &mut now, vec![CommandKind::Build { type_name: "sunArcher".into(), x, y, facing: 0 }], 10);
        assert_eq!(game.world.player(me).unwrap().storm_power, before - 200);
        assert_eq!(t.letter, b'E');
        // On to the end: a second Disc Thrower; the Temple selected (its
        // Energy range shows); four in all; one Salvaged.
        let build = |game: &mut Game, t: &mut Tutorial, now: &mut f64| {
            let w = &game.world;
            let refresh = w.refresh_left(me, "sunArcher") as i64;
            let (x, y) = spot(w, "sunArcher");
            run(game, t, now, vec![], refresh / TICK_HZ + 1);
            run(game, t, now, vec![CommandKind::Build { type_name: "sunArcher".into(), x, y, facing: 0 }], 10);
        };
        build(&mut game, &mut t, &mut now);
        assert_eq!(t.letter, b'F', "two Disc Throwers");
        t.step(&mut game, Some(Cue::SelectTemple), now);
        run(&mut game, &mut t, &mut now, vec![], 5);
        assert_eq!(t.letter, b'G', "the Temple's range was shown");
        build(&mut game, &mut t, &mut now);
        build(&mut game, &mut t, &mut now);
        assert_eq!(t.letter, b'H', "four Disc Throwers");
        let archer = game.world.entities.values().find(|e| e.owner == Some(me) && e.type_name == "sunArcher").unwrap().id;
        game.issue(CommandKind::Sell { entity: archer });
        t.step(&mut game, Some(Cue::Salvage), now);
        let cmds = std::mem::take(&mut game.outbox);
        run(&mut game, &mut t, &mut now, cmds.into_iter().map(|c| c.kind).collect(), 3);
        assert_eq!(t.letter, b'I', "a Salvage ends it");
    }

    /// "Capture The Priest" on its map: the enemy is idle and has no
    /// Temple, so a bridge to his island takes it; the Wind Generator is
    /// taught on page D.
    #[test]
    fn capture_the_priest_on_its_map() {
        use ns_sim::{Command, Event};
        use std::collections::VecDeque;
        use std::sync::Arc;
        let Some(dir) = ns_formats::find_game_dir() else { return };
        let data = ns_formats::GameData::load(dir, &[]).unwrap();
        let rules = Arc::new(ns_sim::Rules::from_data(&data));
        let m = data.mission("tutorial3", "english").unwrap();
        let fort = data.fort("CaptureThePriest").unwrap().unwrap();
        let setup = ns_sim::MatchSetup::from_mission_fort(7, &m, &fort);
        let mut game = Game::new(&setup, rules, 1, crate::session::Net::Local);
        let me = game.me;
        let w = &game.world;
        let enemy = w.players.iter().find(|p| p.id != me).expect("an enemy").clone();
        assert!(enemy.ai.is_none(), "aiOff");
        assert!(!w.entities.values().any(|e| e.owner == Some(enemy.id) && w.rules.get(&e.type_name).is_some_and(|r| r.temple)), "aiNoTemple");
        assert!(w.entities.values().any(|e| w.is_temple_of(me, e)));
        assert!(w.entities.values().any(|e| w.is_workshop_of(me, e)));
        let mut t = Tutorial::new(3).unwrap();
        let mut now = 0.0;
        let mut tick = |game: &mut Game, t: &mut Tutorial, cmds: Vec<CommandKind>, secs: f64| {
            let cmds: Vec<Command> = cmds.into_iter().map(|kind| Command { player: me, kind }).collect();
            let mut first = Some(cmds);
            for _ in 0..(secs * TICK_HZ as f64) as i64 {
                let ev = game.world.step(&first.take().unwrap_or_default());
                game.seen.extend(ev);
                now += 1.0 / TICK_HZ as f64;
                t.step(game, None, now);
                t.page_due(now, false);
            }
        };
        tick(&mut game, &mut t, vec![], 2.0);
        assert_eq!(t.letter, b'A');
        game.seen.push(Event::CrystalDelivered { player: me, amount: 100 });
        tick(&mut game, &mut t, vec![], 2.0);
        assert_eq!(t.letter, b'B', "a crystal was delivered");
        // A bridge over the sky to the enemy's island takes it.
        let w = &game.world;
        let (mine, theirs) = (w.player(me).unwrap().home_island, enemy.home_island);
        let wd = w.width;
        let start = w.islands[mine as usize].anchor;
        let mut prev = vec![None; w.cells.len()];
        let mut q = VecDeque::from([start]);
        prev[(start.1 * wd + start.0) as usize] = Some(start);
        let mut end = None;
        while let Some((x, y)) = q.pop_front() {
            if matches!(w.cell(x, y).map(|c| c.ground), Some(Ground::Island(i)) if i == theirs) {
                end = Some((x, y));
                break;
            }
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                let ok = w.cell(nx, ny).is_some_and(|c| match c.ground {
                    Ground::Sky => true,
                    Ground::Island(i) => i == mine || i == theirs,
                    _ => false,
                });
                if ok && prev[(ny * wd + nx) as usize].is_none() {
                    prev[(ny * wd + nx) as usize] = Some((x, y));
                    q.push_back((nx, ny));
                }
            }
        }
        let mut c = end.expect("a way to the enemy");
        while c != start {
            if game.world.cell(c.0, c.1).is_some_and(|k| k.ground == Ground::Sky) {
                game.world.lay_bridge_cell(c.0, c.1, me);
            }
            c = prev[(c.1 * wd + c.0) as usize].unwrap();
        }
        game.world.mark_territory_dirty();
        tick(&mut game, &mut t, vec![], 3.0);
        assert_eq!(game.world.islands[theirs as usize].owner, Some(me), "his unwarded island is taken");
        // C: the Disc Thrower is already in production (`myProd`).
        tick(&mut game, &mut t, vec![], 3.0);
        assert_eq!(t.letter, b'D');
        tick(&mut game, &mut t, vec![], 1.0);
        assert!(game.world.player(me).unwrap().tech.iter().any(|n| n == "windbattery"), "page D teaches the Generator");
        tick(&mut game, &mut t, vec![CommandKind::Produce { type_name: "windBattery".into() }], 2.0);
        assert_eq!(t.letter, b'E', "the Generator is in production");
        // F, G: the enemy Priest falls and a transport picks him up.
        let priest = game.world.entities.values().find(|e| e.owner == Some(enemy.id) && game.world.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Priest)).unwrap().id;
        assert_eq!(third(b'F', Progress { priest_down: true, ..Default::default() }).advance, true);
        assert!(!third(b'G', Progress { priest_down: true, ..Default::default() }).advance);
        assert!(third(b'G', Progress { captured: true, ..Default::default() }).advance);
        assert!(!game.world.entities[&priest].stunned);
    }

    #[test]
    fn tactical_combat_subtle_defense_air_transport() {
        let p = |f: &dyn Fn(&mut Progress)| {
            let mut p = Progress::default();
            f(&mut p);
            p
        };
        // Tutorial 4.
        assert!(!fourth(b'A', p(&|p| p.archer_ready = true)).advance);
        assert!(fourth(b'A', p(&|p| (p.archer_ready, p.wind_battery_ready) = (true, true))).advance);
        assert!(!fourth(b'B', p(&|p| p.enemy_cannons = 1)).advance);
        assert!(fourth(b'B', p(&|_| {})).advance);
        assert!(fourth(b'C', p(&|p| p.cannon_ready = true)).advance);
        assert!(!fourth(b'D', p(&|p| p.enemy_archers = 6)).advance);
        assert!(!fourth(b'E', p(&|p| p.captured = true)).advance, "a Golem must carry him");
        assert!(fourth(b'E', p(&|p| p.golem_captured = true)).advance);
        assert!(fourth(b'F', p(&|p| p.altars = 1)).advance);
        assert!(fourth(b'G', p(&|p| p.chained = true)).advance);
        assert!(fourth(b'H', p(&|p| p.sacrificed = true)).advance);
        // Tutorial 5.
        let busy = |p: &mut Progress| (p.enemy_thunder, p.enemy_aviaries) = (1, 1);
        assert!(fifth(b'A', p(&|p| p.blocker_hit = true), None).advance);
        assert!(!fifth(b'B', p(&|p| (p.archer_ready, p.cannon_ready, p.blocker_ready) = (true, true, true)), None).advance);
        assert!(fifth(b'B', p(&|p| (p.archer_ready, p.cannon_ready, p.blocker_ready, p.wind_battery_ready) = (true, true, true, true)), None).advance);
        assert_eq!(fifth(b'C', p(&busy), Some(Cue::SelectAviary)), Step { alarm: Some(3), ..Default::default() });
        assert!(fifth(b'C', p(&|p| { busy(p); p.alarm = true }), None).advance);
        assert!(!fifth(b'D', p(&|p| (p.enemy_thunder, p.enemy_aviaries) = (0, 1)), None).advance);
        assert!(fifth(b'D', p(&|_| {}), None).advance);
        assert!(fifth(b'E', p(&|p| p.spell_learned = true), None).advance);
        assert!(fifth(b'F', p(&|p| p.sacrificed = true), None).advance);
        // Tutorial 6.
        assert!(!sixth(b'A', p(&|p| p.balloons = 1)).advance);
        assert!(sixth(b'A', p(&|p| (p.balloons, p.wind_batteries) = (1, 1))).advance);
        assert!(sixth(b'B', p(&|p| p.delivered = true)).advance);
        assert!(sixth(b'C', p(&|p| p.crossbow_ready = true)).advance);
        assert!(sixth(b'D', p(&|p| p.crossbows = 1)).advance);
        assert!(!sixth(b'E', p(&|p| p.enemy_aviaries = 1)).advance);
        assert!(sixth(b'E', p(&|_| {})).advance);
    }

    /// Tutorials 4 to 6 start as their missions say: an idle enemy, the
    /// player's Temple and Workshop standing, and in "Subtle Defense" two
    /// Obelisks holding Devastation.
    #[test]
    fn later_tutorials_on_their_maps() {
        use std::sync::Arc;
        let Some(dir) = ns_formats::find_game_dir() else { return };
        let data = ns_formats::GameData::load(dir, &[]).unwrap();
        let rules = Arc::new(ns_sim::Rules::from_data(&data));
        for (n, mission, fort) in [(4, "tutorial4", "TacticalCombat"), (5, "tutorial5", "SubtleDefense"), (6, "tutorial6", "RawPower")] {
            let m = data.mission(mission, "english").unwrap();
            assert_eq!(m.int("tutorialNumber"), Some(n));
            let fort = data.fort(fort).unwrap().unwrap();
            let setup = ns_sim::MatchSetup::from_mission_fort(7, &m, &fort);
            let mut game = Game::new(&setup, rules.clone(), 1, crate::session::Net::Local);
            let me = game.me;
            let w = &game.world;
            assert!(w.players.iter().filter(|p| p.id != me).all(|p| p.ai.is_none()), "{mission}: aiOff");
            assert!(w.entities.values().any(|e| w.is_temple_of(me, e)), "{mission}: a Temple");
            let enemy_temple = w.entities.values().any(|e| e.owner.is_some_and(|o| o != me) && w.rules.get(&e.type_name).is_some_and(|r| r.temple));
            assert_eq!(enemy_temple, n != 4, "{mission}: aiNoTemple");
            if n == 5 {
                let spells: Vec<_> = w.entities.values().filter(|e| e.type_name.eq_ignore_ascii_case("buried")).map(|e| e.spell.clone()).collect();
                assert_eq!(spells, vec![Some("bombExplodeMedium".to_string()); 2]);
            }
            let mut t = Tutorial::new(n).unwrap();
            let (_, page) = t.step(&mut game, None, 0.0);
            assert_eq!(page, None, "{mission}: nothing lost at the start");
            assert_eq!(game.world.unit_refresh, 8 * TICK_HZ);
            if n == 4 {
                assert!(!game.world.is_allowed(me, "altar"), "no Altar before page F");
            }
        }
    }

    /// A legal bridge for `me` from a solid piece, its cells as near
    /// `target` as can be.
    fn lay_toward(w: &ns_sim::World, me: PlayerId, target: (i32, i32)) -> Option<ns_sim::Command> {
        lay_toward_fit(w, me, target, 6)
    }

    /// `lay_toward`, an open end weighed as `fit` cells of way.
    fn lay_toward_fit(w: &ns_sim::World, me: PlayerId, target: (i32, i32), fit: i32) -> Option<ns_sim::Command> {
        let own: Vec<(i32, i32)> = (0..w.height).flat_map(|y| (0..w.width).map(move |x| (x, y))).filter(|&(x, y)| w.cell_owner(x, y) == Some(me) && w.linked_home(me, x, y)).collect();
        let d2 = |(x, y): (i32, i32)| (x - target.0).pow(2) + (y - target.1).pow(2);
        let sky = |x: i32, y: i32| w.cell(x, y).is_some_and(|c| c.ground == Ground::Sky);
        let mut edge: Vec<(i32, i32)> = own.iter().copied().filter(|&(x, y)| w.cell(x, y).is_some_and(|c| c.occupant.is_none() && !c.farm) && (sky(x + 1, y) || sky(x - 1, y) || sky(x, y + 1) || sky(x, y - 1))).collect();
        edge.sort_by_key(|&c| (d2(c), c));
        edge.truncate(12);
        let mut best: Option<(i32, ns_sim::CommandKind)> = None;
        for slot in 0..w.pieces(me).len() {
            if w.pieces(me)[slot].is_none() || !w.piece_solid(me, slot) {
                continue;
            }
            for &(ex, ey) in &edge {
                for rotation in 0..4u8 {
                    for y in ey - 4..=ey + 4 {
                        for x in ex - 4..=ex + 4 {
                            if w.can_bridge(me, slot, x, y, rotation).is_err() {
                                continue;
                            }
                            let cells = w.bridge_cells(me, slot, x, y, rotation);
                            // Joined to ground a walker can stand on.
                            let free = |x: i32, y: i32| w.cell_owner(x, y) == Some(me) && w.cell(x, y).is_some_and(|c| c.occupant.is_none() && c.ground != Ground::Sky);
                            if !cells.iter().any(|&(cx, cy)| free(cx + 1, cy) || free(cx - 1, cy) || free(cx, cy + 1) || free(cx, cy - 1)) {
                                continue;
                            }
                            // Open ends crumble: fewer of them is worth a
                            // few cells of way.
                            let score = cells.into_iter().map(d2).min().unwrap_or(i32::MAX).isqrt() * 2 + w.bridge_fit(me, slot, x, y, rotation) * fit;
                            if best.as_ref().is_none_or(|b| score < b.0) {
                                best = Some((score, CommandKind::Bridge { slot: slot as u8, x, y, rotation }));
                            }
                        }
                    }
                }
            }
        }
        best.map(|(_, kind)| ns_sim::Command { player: me, kind })
    }

    /// "Bridge the Gap" played through with commands only: bridges laid
    /// from the bar (waiting for each piece to turn solid) towards the
    /// geysers the tutorial raises, then the Priest sent to the one
    /// attached; the pages run A to G as his crystals come in.
    #[test]
    fn bridge_the_gap_played_with_commands() {
        use std::sync::Arc;
        let Some(dir) = ns_formats::find_game_dir() else { return };
        let data = ns_formats::GameData::load(dir, &[]).unwrap();
        let rules = Arc::new(ns_sim::Rules::from_data(&data));
        let m = data.mission("tutorial1", "english").unwrap();
        let fort = data.fort("BridgeTheGap").unwrap().unwrap();
        let setup = ns_sim::MatchSetup::from_mission_fort(7, &m, &fort);
        let mut game = Game::new(&setup, rules, 1, crate::session::Net::Local);
        let me = game.me;
        let mut t = Tutorial::new(1).unwrap();
        let mut sent = false;
        let mut letters = vec![b'A'];
        for tick in 0..TICK_HZ * 60 * 8 {
            let now = tick as f64 / TICK_HZ as f64;
            t.step(&mut game, None, now);
            let _ = t.page_due(now, false);
            if letters.last() != Some(&t.letter) {
                letters.push(t.letter);
            }
            if t.letter == b'G' {
                break;
            }
            if tick % TICK_HZ == 0 {
                let w = &game.world;
                let home = &w.islands[w.player(me).unwrap().home_island as usize];
                let centre = (home.x + home.w / 2, home.y + home.h / 2);
                let geyser = w
                    .entities
                    .values()
                    .filter(|e| e.type_name.eq_ignore_ascii_case("geyser"))
                    .min_by_key(|e| ((e.x - centre.0).pow(2) + (e.y - centre.1).pow(2), e.id))
                    .map(|e| (e.id, e.x + 1, e.y + 1, w.geyser_owner(e) == Some(me)));
                match geyser {
                    Some((_, x, y, true)) => {
                        // Sent again while he stands idle short of it (the
                        // way may have been finished after he set off).
                        let priest = w.entities.values().find(|e| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Priest)).unwrap();
                        let idle = priest.path.is_empty() && (priest.x - x).abs() + (priest.y - y).abs() > 1;
                        if !sent || (idle && tick % (TICK_HZ * 5) == 0) {
                            game.issue(CommandKind::Order { entity: priest.id, x, y });
                            sent = true;
                        }
                    }
                    Some((_, x, y, false)) => {
                        if let Some(c) = lay_toward(w, me, (x, y)) {
                            game.outbox.push(c);
                        }
                    }
                    None => {
                        if let Some(c) = lay_toward(w, me, (w.width / 2, w.height / 2)) {
                            game.outbox.push(c);
                        }
                    }
                }
            }
            let cmds = std::mem::take(&mut game.outbox);
            game.step(&cmds);
        }
        let shown: String = letters.iter().map(|&l| l as char).collect();
        eprintln!("pages {shown} at tick {} power {}", game.world.tick, game.world.player(me).unwrap().storm_power);
        assert_eq!(shown, "ABCDEFG", "power {}", game.world.player(me).unwrap().storm_power);
    }

    /// The spot nearest `near` where `me` may lay `name`, among `cells`.
    fn place_near(w: &ns_sim::World, me: PlayerId, name: &str, near: (i32, i32), cells: &[(i32, i32)]) -> Option<(i32, i32)> {
        let r = w.rules.get(name)?.clone();
        cells.iter().copied().filter(|&(x, y)| w.can_place(me, &r, x, y).is_ok()).min_by_key(|&(x, y)| ((x - near.0).pow(2) + (y - near.1).pow(2), x, y))
    }

    /// "Capture The Priest" played through with commands only: the Priest
    /// harvests a geyser bridged to, bridges reach the idle enemy's island,
    /// a Generator and a Disc Thrower go up on it, the Disc Thrower brings
    /// the enemy Priest down and a Golem carries him off.
    #[test]
    fn capture_the_priest_played_with_commands() {
        use std::sync::Arc;
        let Some(dir) = ns_formats::find_game_dir() else { return };
        let data = ns_formats::GameData::load(dir, &[]).unwrap();
        let rules = Arc::new(ns_sim::Rules::from_data(&data));
        let m = data.mission("tutorial3", "english").unwrap();
        let fort = data.fort("CaptureThePriest").unwrap().unwrap();
        let setup = ns_sim::MatchSetup::from_mission_fort(7, &m, &fort);
        let mut game = Game::new(&setup, rules, 1, crate::session::Net::Local);
        let me = game.me;
        let enemy = game.world.players.iter().find(|p| p.id != me).unwrap().clone();
        let mut t = Tutorial::new(3).unwrap();
        let mut letters = vec![b'A'];
        let mut harvesting = false;
        let mut produced = std::collections::BTreeSet::new();
        for tick in 0..TICK_HZ * 60 * 15 {
            let now = tick as f64 / TICK_HZ as f64;
            t.step(&mut game, None, now);
            let _ = t.page_due(now, false);
            if letters.last() != Some(&t.letter) {
                letters.push(t.letter);
            }
            if t.letter == b'H' {
                break;
            }
            if tick % TICK_HZ == 0 {
                let w = &game.world;
                let mine = |e: &ns_sim::world::Entity, k: ns_sim::Kind| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == k);
                let priest = w.entities.values().find(|e| mine(e, ns_sim::Kind::Priest)).map(|e| e.id);
                let their_priest = w.entities.values().find(|e| e.owner == Some(enemy.id) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Priest)).cloned();
                let theirs = &w.islands[enemy.home_island as usize];
                let their_cells: Vec<(i32, i32)> = (theirs.y..theirs.y + theirs.h).flat_map(|y| (theirs.x..theirs.x + theirs.w).map(move |x| (x, y))).filter(|&(x, y)| w.cell(x, y).is_some_and(|c| c.ground == Ground::Island(enemy.home_island))).collect();
                let target = their_priest.as_ref().map(|p| (p.x, p.y)).unwrap_or(theirs.anchor);
                let geyser = w.entities.values().filter(|e| e.type_name.eq_ignore_ascii_case("geyser")).find(|e| w.geyser_owner(e) == Some(me)).map(|e| (e.x + 1, e.y + 1));
                let mut out = Vec::new();
                match (geyser, harvesting, priest) {
                    (Some((x, y)), false, Some(p)) => {
                        out.push(CommandKind::Order { entity: p, x, y });
                        harvesting = true;
                    }
                    (None, _, _) if t.letter == b'A' => {
                        let g = w.entities.values().filter(|e| e.type_name.eq_ignore_ascii_case("geyser")).map(|e| (e.x + 1, e.y + 1)).min_by_key(|&(x, y)| (x - theirs.anchor.0).abs() + (y - theirs.anchor.1).abs());
                        if let Some(c) = g.and_then(|g| lay_toward(w, me, g)) {
                            game.outbox.push(c);
                        }
                    }
                    _ => {}
                }
                if t.letter >= b'B' && theirs.owner != Some(me) {
                    if let Some(c) = lay_toward(w, me, target) {
                        game.outbox.push(c);
                    }
                }
                if t.letter == b'D' && produced.insert("windBattery") {
                    out.push(CommandKind::Produce { type_name: "windBattery".into() });
                }
                if t.letter >= b'E' {
                    let reach = w.rules.get("sunArcher").map_or(0, |r| r.range / ns_sim::UNIT) as i32 - 2;
                    let near = |&(x, y): &(i32, i32)| (x - target.0).pow(2) + (y - target.1).pow(2) <= reach * reach;
                    let archer = w.entities.values().any(|e| e.owner == Some(me) && e.type_name == "sunArcher" && their_cells.contains(&(e.x, e.y)) && (t.letter == b'E' || near(&(e.x, e.y))));
                    let spots: Vec<(i32, i32)> = their_cells.iter().copied().filter(|c| t.letter == b'E' || near(c)).collect();
                    if !archer && w.refresh_left(me, "sunArcher") == 0 {
                        if let Some((x, y)) = place_near(w, me, "sunArcher", target, &spots) {
                            out.push(CommandKind::Build { type_name: "sunArcher".into(), x, y, facing: 0 });
                        } else if w.refresh_left(me, "windBattery") == 0 && w.production_window(me).iter().any(|n| n == "windBattery") {
                            let ground: Vec<(i32, i32)> = (0..w.height).flat_map(|y| (0..w.width).map(move |x| (x, y))).filter(|&(x, y)| w.cell_owner(x, y) == Some(me) && w.cell(x, y).is_some_and(|c| matches!(c.ground, Ground::Island(_)))).collect();
                            // Not on a bridge, where it would bar the way.
                            if let Some((x, y)) = place_near(w, me, "windBattery", target, &ground) {
                                out.push(CommandKind::Build { type_name: "windBattery".into(), x, y, facing: 0 });
                            }
                        }
                    }
                }
                if t.letter == b'G' {
                    let golem = w.entities.values().find(|e| e.owner == Some(me) && e.type_name.eq_ignore_ascii_case("sunWalker")).map(|e| e.id);
                    match (golem, &their_priest) {
                        (Some(g), Some(p)) if p.held_by.is_none() => out.push(CommandKind::Order { entity: g, x: p.x, y: p.y }),
                        (None, _) if w.production_window(me).iter().any(|n| n.eq_ignore_ascii_case("sunWalker")) => {
                            let home = &w.islands[w.player(me).unwrap().home_island as usize];
                            let cells: Vec<(i32, i32)> = (home.y..home.y + home.h).flat_map(|y| (home.x..home.x + home.w).map(move |x| (x, y))).collect();
                            if let Some((x, y)) = place_near(w, me, "sunWalker", target, &cells) {
                                out.push(CommandKind::Build { type_name: "sunWalker".into(), x, y, facing: 0 });
                            }
                        }
                        _ => {}
                    }
                }
                for k in out {
                    game.issue(k);
                }
            }
            let cmds = std::mem::take(&mut game.outbox);
            game.step(&cmds);
        }
        let shown: String = letters.iter().map(|&l| l as char).collect();
        eprintln!("pages {shown} at tick {} power {}", game.world.tick, game.world.player(me).unwrap().storm_power);
        assert_eq!(shown, "ABCDEFGH");
    }

    /// Plays tutorial `n` with commands only, for up to `minutes`, the way
    /// a player would: everything allowed goes into production; the
    /// nearest enemy weapon (then the enemy Priest) is fought with the
    /// longest-reaching weapon at hand, Generators and bridges carrying
    /// the front; the Priest harvests; a fallen enemy Priest is carried to
    /// an Altar and Sacrificed; a Golem reads an Obelisk. Returns the
    /// pages seen.
    fn play(n: i64, mission: &str, fort: &str, minutes: i64) -> Option<String> {
        use ns_sim::Kind;
        use std::sync::Arc;
        let dir = ns_formats::find_game_dir()?;
        let data = ns_formats::GameData::load(dir, &[]).unwrap();
        let rules = Arc::new(ns_sim::Rules::from_data(&data));
        let m = data.mission(mission, "english").unwrap();
        let fort = data.fort(fort).unwrap().unwrap();
        let setup = ns_sim::MatchSetup::from_mission_fort(7, &m, &fort);
        let mut game = Game::new(&setup, rules, 1, crate::session::Net::Local);
        let me = game.me;
        let mut t = Tutorial::new(n).unwrap();
        let mut letters = vec![b'A'];
        let mut harvesting = false;
        let mut selected = false;
        for tick in 0..TICK_HZ * 60 * minutes {
            let now = tick as f64 / TICK_HZ as f64;
            let cue = if n == 5 && t.letter == b'C' && !selected {
                selected = true;
                Some(Cue::SelectAviary)
            } else {
                None
            };
            t.step(&mut game, cue, now);
            let _ = t.page_due(now, false);
            if letters.last() != Some(&t.letter) {
                letters.push(t.letter);
            }
            if game.world.winner.is_some() || game.world.player(me).is_some_and(|p| !p.alive) {
                break;
            }
            if tick % TICK_HZ != 0 {
                let cmds = std::mem::take(&mut game.outbox);
                game.step(&cmds);
                // Nothing on the board a walker would run into unseen.
                let bad = game.world.stale_cells();
                if !bad.is_empty() {
                    for &(x, y, id, why) in bad.iter().take(4) {
                        let e = game.world.entities.get(&id).map(|e| format!("{} at ({}, {}) job {:?} held {:?} rider {:?} path {:?}", e.type_name, e.x, e.y, e.job, e.held_by, e.rider, e.path.iter().rev().take(3).collect::<Vec<_>>()));
                        let c = game.world.cell(x, y).map(|c| (c.occupant, c.walker));
                        eprintln!("STALE tut {n} tick {}: ({x}, {y}) {why}: {id} {e:?} cell {c:?}", game.world.tick);
                    }
                    panic!("stale cells");
                }
                continue;
            }
            let w = &game.world;
            let kind = |e: &ns_sim::world::Entity| w.rules.get(&e.type_name).map(|r| r.kind);
            let enemy = |e: &ns_sim::world::Entity| e.owner.is_some_and(|o| o != me && w.is_enemy(me, o));
            let home = w.islands[w.player(me).unwrap().home_island as usize].clone();
            let hc = (home.x + home.w / 2, home.y + home.h / 2);
            let d2 = |(x, y): (i32, i32), (a, b): (i32, i32)| (x - a).pow(2) + (y - b).pow(2);
            let own_island: Vec<(i32, i32)> = (0..w.height)
                .flat_map(|y| (0..w.width).map(move |x| (x, y)))
                .filter(|&(x, y)| w.cell_owner(x, y) == Some(me) && w.cell(x, y).is_some_and(|c| matches!(c.ground, Ground::Island(_))))
                // Not where a bridge leaves the island.
                .filter(|&(x, y)| !(y - 1..=y + 3).any(|cy| (x - 1..=x + 3).any(|cx| w.cell(cx, cy).is_some_and(|c| matches!(c.ground, Ground::Bridge(_))))))
                .collect();
            // Off a bridge's end, a unit stands on a platform of its own;
            // one that would close the gap to an island bars the way.
            let island_at = |x: i32, y: i32| w.cell(x, y).is_some_and(|c| matches!(c.ground, Ground::Island(_)));
            let own_ground: Vec<(i32, i32)> = (0..w.height)
                .flat_map(|y| (0..w.width).map(move |x| (x, y)))
                .filter(|&(x, y)| w.cell_owner(x, y) == Some(me) || w.cell(x, y).is_some_and(|c| c.ground == Ground::Sky))
                .filter(|&(x, y)| {
                    let ring: Vec<(i32, i32)> = (y - 1..=y + 3).flat_map(|cy| (x - 1..=x + 3).map(move |cx| (cx, cy))).filter(|&(cx, cy)| !(x..x + 3).contains(&cx) || !(y..y + 3).contains(&cy)).collect();
                    let bridge = |&(cx, cy): &(i32, i32)| w.cell(cx, cy).is_some_and(|c| matches!(c.ground, Ground::Bridge(_)));
                    if island_at(x, y) {
                        // Not where a bridge leaves the island.
                        return !ring.iter().any(bridge);
                    }
                    // A three by three unit hanging from one bridge tip.
                    let solid = |&(cx, cy): &(i32, i32)| w.cell(cx, cy).is_some_and(|c| c.ground != Ground::Sky);
                    let open = (y..y + 3).all(|cy| (x..x + 3).all(|cx| !solid(&(cx, cy))));
                    open && !ring.iter().any(|&(cx, cy)| island_at(cx, cy)) && ring.iter().filter(|c| solid(c)).count() <= 2
                })
                .collect();
            // Storm Power kept back for a Spell on an Obelisk not yet read.
            let reserve = w.entities.values().filter(|e| kind(e) == Some(Kind::Obelisk)).filter_map(|e| e.spell.as_deref().and_then(|s| w.rules.get(s))).map(|r| r.cost).min().unwrap_or(0);
            let power = w.player(me).unwrap().storm_power;
            let ready = |name: &str| {
                w.production_window(me).iter().any(|n| n.eq_ignore_ascii_case(name)) && w.refresh_left(me, name) == 0 && w.rules.get(name).is_some_and(|r| r.cost + reserve <= power || name == "sunBlocker" || name == "sunWalker")
            };
            let mut out: Vec<CommandKind> = Vec::new();
            let mut upgraded = false;
            // "Subtle Defense" A: the Stone Tower first, in the one free slot.
            let wanted: &[&str] = if n == 5 && t.letter == b'A' { &["sunBlocker"] } else { &["sunArcher", "windBattery", "sunCannon", "sunBlocker", "windArcher", "windBalloon", "sunWalker", "thunderCannon"] };
            let mut raising = false;
            for &name in wanted {
                match w.can_produce(me, name) {
                    Ok(_) => out.push(CommandKind::Produce { type_name: name.into() }),
                    // Out of Production Slots: Upgrade a Workshop that makes it.
                    Err(why) if why.contains("Slots") && !upgraded => {
                        if let Some(ws) = w.entities.values().find(|e| w.is_workshop_of(me, e) && w.can_slot(me, e.id, name).is_err_and(|y| y.contains("Slots")) && w.can_upgrade(me, e.id).is_ok()) {
                            out.push(CommandKind::Upgrade { workshop: ws.id });
                            upgraded = true;
                        }
                    }
                    // No Workshop of its alignment: the Priest raises one.
                    Err(why) if (why.contains("cannot make") || why.contains("needs a Workshop")) && !raising => {
                        let letter = ns_sim::rules::theme_letter(w.rules.get(name).and_then(|r| r.theme));
                        let factory = w.rules.units.values().find(|r| r.workshop && ns_sim::rules::theme_letter(r.theme) == letter && w.is_allowed(me, &r.name)).map(|r| r.name.clone());
                        let pending = w.entities.values().any(|e| e.owner == Some(me) && factory.as_deref().is_some_and(|f| e.type_name.eq_ignore_ascii_case(f)));
                        if let (Some(f), false) = (factory, pending) {
                            if let Some((x, y)) = place_near(w, me, &f, hc, &own_island) {
                                out.push(CommandKind::Raise { type_name: f, x, y });
                                raising = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            let priest = w.entities.values().find(|e| e.owner == Some(me) && kind(e) == Some(Kind::Priest)).cloned();
            // One he can walk to with crystals left, the player's own
            // first.
            let reach = |g: &ns_sim::world::Entity| priest.as_ref().is_some_and(|p| w.can_reach(p.id, g.id));
            let geyser = w
                .entities
                .values()
                .filter(|e| kind(e) == Some(Kind::Geyser) && w.geyser_left(e.id) > 0 && reach(e))
                .min_by_key(|e| (w.geyser_owner(e) != Some(me), d2((e.x + 1, e.y + 1), hc)))
                .or_else(|| w.entities.values().filter(|e| kind(e) == Some(Kind::Geyser) && w.geyser_owner(e) == Some(me)).min_by_key(|e| d2((e.x + 1, e.y + 1), hc)))
                .map(|e| (e.x + 1, e.y + 1));
            // Back to the geyser whenever the Priest stands idle (not while
            // he raises a building).
            if let (Some(p), Some((x, y))) = (priest.as_ref().filter(|p| !raising && (!harvesting || p.job == ns_sim::world::Job::Idle)), geyser) {
                out.push(CommandKind::Order { entity: p.id, x, y });
                harvesting = true;
            }
            let transports: Vec<ns_sim::world::Entity> = w.entities.values().filter(|e| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.transport())).cloned().collect();
            let altar = w.entities.values().find(|e| e.owner == Some(me) && kind(e) == Some(Kind::Altar)).cloned();
            let theirs = w.entities.values().find(|e| enemy(e) && kind(e) == Some(Kind::Priest)).cloned();
            // A captive goes to the Altar; its Priest attends the rite.
            if let Some(c) = transports.iter().find(|e| e.rider.is_some()) {
                match &altar {
                    Some(a) if a.complete() => {
                        out.push(CommandKind::Order { entity: c.id, x: a.x + a.foot_x / 2, y: a.y + a.foot_y / 2 });
                        // The way back crumbled behind him: bridged again
                        // from the home side.
                        if !w.can_reach(c.id, a.id) {
                            if let Some(b) = lay_toward(w, me, (c.x, c.y)) {
                                game.outbox.push(b);
                            }
                        }
                    }
                    None if w.is_allowed(me, "altar") => {
                        // Short of its price, a weapon goes back for salvage.
                        let cost = w.rules.get("altar").map_or(0, |r| r.cost);
                        if w.player(me).unwrap().storm_power < cost {
                            if let Some(e) = w.entities.values().filter(|e| e.owner == Some(me) && matches!(kind(e), Some(Kind::Shooter | Kind::Blocker)) && w.salvage_value(e.id) > 0).max_by_key(|e| (w.salvage_value(e.id), e.id)) {
                                out.push(CommandKind::Sell { entity: e.id });
                            }
                        }
                        if let Some((x, y)) = place_near(w, me, "altar", hc, &own_island) {
                            out.push(CommandKind::Raise { type_name: "altar".into(), x, y });
                        }
                    }
                    _ => {}
                }
            }
            if let (Some(a), Some(p)) = (&altar, &priest) {
                let held = w.entities.values().any(|c| c.held_by == Some(a.id));
                if (held || !a.complete()) && !matches!(p.job, ns_sim::world::Job::Attend(_) | ns_sim::world::Job::Construct(_)) {
                    // Its corner: the carrier may stand on the platform.
                    out.push(CommandKind::Order { entity: p.id, x: a.x, y: a.y });
                }
            }
            // A fallen enemy Priest is picked up.
            if let Some(tp) = theirs.as_ref().filter(|p| p.stunned && p.held_by.is_none()) {
                match transports.iter().find(|e| e.rider.is_none() && e.cargo == 0) {
                    Some(c) => out.push(CommandKind::Order { entity: c.id, x: tp.x, y: tp.y }),
                    None => {
                        for name in ["sunWalker", "windBalloon"] {
                            if ready(name) {
                                if let Some((x, y)) = place_near(w, me, name, (tp.x, tp.y), &own_island) {
                                    out.push(CommandKind::Build { type_name: name.into(), x, y, facing: 0 });
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            // "Subtle Defense" A: a Stone Tower in the Thunder Cannon's line
            // of fire, as near the Temple as it will go.
            // "The Stone Tower will not last forever, but when it collapses
            // you can replace it with another one."
            if n == 5 && ready("sunBlocker") {
                let cannon = w.entities.values().filter(|e| enemy(e) && e.type_name.eq_ignore_ascii_case("thunderCannon")).map(|e| (e.x + 1, e.y + 1)).min_by_key(|&c| d2(c, hc));
                let temple = w.entities.values().find(|e| w.is_temple_of(me, e)).map(|e| (e.x + e.foot_x / 2, e.y + e.foot_y / 2));
                let line = |c: (i32, i32), tp: (i32, i32), (x, y): (i32, i32)| (0..=20).any(|i| d2((tp.0 + (c.0 - tp.0) * i / 20, tp.1 + (c.1 - tp.1) * i / 20), (x + 1, y + 1)) <= 4);
                let shielded = |c, tp| w.entities.values().any(|e| e.owner == Some(me) && e.type_name.eq_ignore_ascii_case("sunBlocker") && line(c, tp, (e.x, e.y)));
                if let (Some(c), Some(tp)) = (cannon, temple).0.zip(temple).filter(|&(c, tp)| !shielded(c, tp)).map(|(c, tp)| (Some(c), Some(tp))).unwrap_or((None, None)) {
                    let r = w.rules.get("sunBlocker").unwrap().clone();
                    let spot = (0..=100).map(|i| (tp.0 + (c.0 - tp.0) * i / 100 - 1, tp.1 + (c.1 - tp.1) * i / 100 - 1)).find(|&(x, y)| w.can_place(me, &r, x, y).is_ok());
                    if let Some((x, y)) = spot {
                        out.push(CommandKind::Build { type_name: "sunBlocker".into(), x, y, facing: 0 });
                    }
                }
            }
            // A Golem with a Spell walks up to the enemy Priest and casts it.
            if let Some(tp) = theirs.as_ref().filter(|p| !p.stunned && p.held_by.is_none()) {
                for g in transports.iter().filter(|e| e.spell.is_some() && e.rider.is_none() && e.casting <= 0) {
                    // As the Spell reaches (`World::cast`): from the caster's centre.
                    let reach = g.spell.as_deref().and_then(|s| w.rules.get(s)).map_or(0, |r| r.range.max(ns_sim::UNIT / 2));
                    let ((gx, gy), (px, py)) = (g.center(), tp.center());
                    if (gx - px).pow(2) + (gy - py).pow(2) < reach * reach {
                        if w.can_cast(me, g.id).is_ok() {
                            out.push(CommandKind::Cast { entity: g.id });
                        }
                    } else if g.path.is_empty() {
                        let beside = (tp.y - 2..=tp.y + 2).flat_map(|y| (tp.x - 2..=tp.x + 2).map(move |x| (x, y))).filter(|&c| c != (tp.x, tp.y) && w.cell(c.0, c.1).is_some_and(|k| k.ground != Ground::Sky && k.occupant.is_none())).min_by_key(|&c| (d2(c, (tp.x, tp.y)), d2(c, (g.x, g.y))));
                        if let Some((x, y)) = beside {
                            out.push(CommandKind::Order { entity: g.id, x, y });
                        }
                    }
                }
            }
            // No Golem to fetch crystals: an Air Ship, with Generators by
            // the Temple to supply its Energy.
            if transports.is_empty() && !w.is_allowed(me, "sunWalker") && ready("windBalloon") {
                match own_island.iter().copied().filter(|&(x, y)| w.can_build(me, "windBalloon", x, y).is_ok()).min_by_key(|&c| (d2(c, hc), c)) {
                    Some((x, y)) => out.push(CommandKind::Build { type_name: "windBalloon".into(), x, y, facing: 0 }),
                    None if ready("windBattery") => {
                        if let Some((x, y)) = place_near(w, me, "windBattery", hc, &own_island) {
                            out.push(CommandKind::Build { type_name: "windBattery".into(), x, y, facing: 0 });
                        }
                    }
                    None => {}
                }
            }
            // Too little Storm Power for a Generator and a Disc Thrower, and
            // none coming in: a Golem fetches crystals.
            let short_power = power < ["windBattery", "sunArcher"].iter().filter_map(|n| w.rules.get(n)).map(|r| r.cost).sum::<i64>();
            let geyser = w.entities.values().filter(|e| kind(e) == Some(Kind::Geyser)).map(|e| (e.x + 1, e.y + 1)).min_by_key(|&g| d2(g, hc));
            let fetching = theirs.as_ref().is_none_or(|p| !p.stunned);
            if short_power && fetching && geyser.is_some() && transports.is_empty() && w.is_allowed(me, "sunWalker") && ready("sunWalker") {
                if let Some((x, y)) = place_near(w, me, "sunWalker", hc, &own_island) {
                    out.push(CommandKind::Build { type_name: "sunWalker".into(), x, y, facing: 0 });
                }
            }
            if let Some((gx, gy)) = geyser.filter(|_| short_power && fetching && n == 4) {
                for g in transports.iter().filter(|e| !w.rules.get(&e.type_name).is_some_and(|r| r.flies) && e.rider.is_none() && e.spell.is_none() && e.job == ns_sim::world::Job::Idle && e.path.is_empty()) {
                    out.push(CommandKind::Order { entity: g.id, x: gx, y: gy });
                }
            }
            // An idle Air Ship fetches crystals from the nearest geyser.
            for f in transports.iter().filter(|e| w.rules.get(&e.type_name).is_some_and(|r| r.flies) && e.rider.is_none() && e.job == ns_sim::world::Job::Idle && e.spell.is_none()) {
                let g = w.entities.values().filter(|e| kind(e) == Some(Kind::Geyser)).min_by_key(|e| d2((e.x + 1, e.y + 1), hc));
                if let Some(g) = g {
                    out.push(CommandKind::Order { entity: f.id, x: g.x + 1, y: g.y + 1 });
                }
            }
            // A walker cut off from its geyser by a fallen bridge: the
            // way bridged again from the home side.
            if tick % (5 * TICK_HZ) == 0 {
                let cut = w.entities.values().filter(|e| e.owner == Some(me) && e.rider.is_none() && e.path.is_empty()).find_map(|e| match e.job {
                    ns_sim::world::Job::Harvest(g) if !w.can_reach(e.id, g) => w.entities.get(&g).map(|g| (g.x + 1, g.y + 1)),
                    _ => None,
                });
                if let Some(b) = cut.and_then(|g| lay_toward_fit(w, me, g, 40)) {
                    game.outbox.push(b);
                }
            }
            // A bridge wearing away before the front (the farthest of its
            // buildings from home): a piece laid against it, before the
            // ground it holds falls with what stands there.
            let front = w.entities.values().filter(|e| e.owner == Some(me) && !w.rules.get(&e.type_name).is_some_and(|r| r.walker || r.flies) && kind(e) != Some(Kind::Priest)).map(|e| (e.x + e.foot_x / 2, e.y + e.foot_y / 2)).max_by_key(|&c| (d2(c, hc), c));
            if let Some(front) = front.filter(|_| tick % (5 * TICK_HZ) == 0 && game.outbox.is_empty()) {
                let worn = (0..w.height)
                    .flat_map(|y| (0..w.width).map(move |x| (x, y)))
                    .filter(|&(x, y)| w.cell(x, y).is_some_and(|c| c.ground == Ground::Bridge(me) && !c.hardened && c.bridge_hp < ns_sim::world::FRESH_BRIDGE - ns_sim::world::BRIDGE_LEVEL))
                    .filter(|&c| d2(c, front) <= 15 * 15)
                    .min_by_key(|&c| (d2(c, front), c));
                if let Some(b) = worn.and_then(|c| lay_toward_fit(w, me, c, 6)) {
                    game.outbox.push(b);
                }
            }
            // A Golem reads an Obelisk.
            if n == 5 && t.letter == b'E' {
                let obelisk = w.entities.values().filter(|e| kind(e) == Some(Kind::Obelisk) && e.spell.is_some()).map(|e| (e.x, e.y)).min_by_key(|&o| d2(o, hc));
                match (transports.iter().find(|e| !w.rules.get(&e.type_name).is_some_and(|r| r.flies) && e.rider.is_none()), obelisk) {
                    (Some(g), Some((x, y))) if !matches!(g.job, ns_sim::world::Job::Read(_)) => out.push(CommandKind::Order { entity: g.id, x, y }),
                    (None, Some(o)) if ready("sunWalker") => {
                        if let Some((x, y)) = place_near(w, me, "sunWalker", o, &own_island) {
                            out.push(CommandKind::Build { type_name: "sunWalker".into(), x, y, facing: 0 });
                        }
                    }
                    _ => {}
                }
            }
            // Storm Power is saved for a Spell that can reach the Priest.
            let spell_cost = transports.iter().filter_map(|g| g.spell.as_deref().and_then(|s| w.rules.get(s))).map(|r| r.cost).min();
            let saving = theirs.as_ref().is_some_and(|p| !p.stunned) && spell_cost.is_some_and(|c| w.player(me).unwrap().storm_power < c);
            // Short of it, a weapon no longer needed goes back for salvage.
            if saving && !w.entities.values().any(|e| enemy(e) && matches!(kind(e), Some(Kind::Shooter | Kind::Aviary))) {
                if let Some(e) = w.entities.values().filter(|e| e.owner == Some(me) && matches!(kind(e), Some(Kind::Shooter | Kind::Blocker)) && w.salvage_value(e.id) > 0).max_by_key(|e| (w.salvage_value(e.id), e.id)) {
                    out.push(CommandKind::Sell { entity: e.id });
                }
            }
            // With only the Priest left and too little Storm Power for a
            // Disc Thrower within its reach, a gun that cannot reach it goes
            // back for salvage.
            let lone = theirs.as_ref().filter(|p| !p.stunned && p.held_by.is_none() && !w.entities.values().any(|e| enemy(e) && matches!(kind(e), Some(Kind::Shooter | Kind::Aviary))));
            let short = w.production_window(me).iter().any(|n| n.eq_ignore_ascii_case("sunArcher")) && w.refresh_left(me, "sunArcher") == 0 && !ready("sunArcher");
            if let Some(tp) = lone.filter(|_| short && !saving && transports.is_empty()) {
                let reaches = |e: &ns_sim::world::Entity| {
                    w.rules.get(&e.type_name).is_some_and(|r| {
                        let reach = (r.range / ns_sim::UNIT) as i32;
                        let (cx, cy) = (e.x + e.foot_x / 2, e.y + e.foot_y / 2);
                        r.kind == Kind::Shooter && !r.lanes() && d2((cx, cy), (tp.x, tp.y)) <= reach * reach
                    })
                };
                let mine = || w.entities.values().filter(|e| e.owner == Some(me) && kind(e) == Some(Kind::Shooter));
                if !mine().any(|e| reaches(e)) {
                    if let Some(e) = mine().filter(|e| w.salvage_value(e.id) > 0).max_by_key(|e| (w.salvage_value(e.id), e.id)) {
                        out.push(CommandKind::Sell { entity: e.id });
                    }
                }
            }
            // The fight: the nearest enemy weapon, then the Priest.
            let target = w
                .entities
                .values()
                .filter(|e| enemy(e) && matches!(kind(e), Some(Kind::Shooter | Kind::Aviary)))
                .map(|e| (e.x + e.foot_x / 2, e.y + e.foot_y / 2))
                .min_by_key(|&c| (d2(c, hc), c))
                .or_else(|| theirs.as_ref().filter(|p| !p.stunned && p.held_by.is_none()).map(|p| (p.x, p.y)));
            let at_priest = target.is_some() && !w.entities.values().any(|e| enemy(e) && matches!(kind(e), Some(Kind::Shooter | Kind::Aviary)));
            if let Some(target) = target.filter(|_| !saving) {
                // Enough fire on it to bring it down in fifteen seconds.
                let need = w.entities.values().filter(|e| enemy(e) && matches!(kind(e), Some(Kind::Shooter | Kind::Aviary)) && (e.x + e.foot_x / 2, e.y + e.foot_y / 2) == target).map(|e| e.hp).max().unwrap_or(0);
                let fire: i64 = w.entities.values().filter(|e| {
                    let (cx, cy) = (e.x + e.foot_x / 2, e.y + e.foot_y / 2);
                    e.owner == Some(me)
                        && w.rules.get(&e.type_name).is_some_and(|r| {
                            let reach = (r.range / ns_sim::UNIT) as i32;
                            r.kind == Kind::Shooter
                                && !(at_priest && r.lanes())
                                && if r.lanes() {
                                    (cx - target.0).abs() <= 1 && (cy - target.1).abs() <= reach || (cy - target.1).abs() <= 1 && (cx - target.0).abs() <= reach
                                } else {
                                    d2((cx, cy), target) <= reach * reach && (!r.arc() || ns_sim::world::in_arc(e.facing, (target.0 - cx) as i64, (target.1 - cy) as i64))
                                }
                        })
                }).map(|e| w.rules.get(&e.type_name).map_or(0, |r| r.damage_per_tick * TICK_HZ as i64).max(1)).sum();
                let covered = fire > 0 && fire * 15 >= need;
                // How many enemy guns reach a 3x3 at a top-left cell: they
                // keep their targets, so what is raised under their fire
                // falls, and their blasts crack the bridges about it.
                let exposure = |(x, y): (i32, i32)| {
                    let (cx, cy) = (x + 1, y + 1);
                    w.entities
                        .values()
                        .filter(|e| enemy(e) && kind(e) == Some(Kind::Shooter))
                        .filter(|e| {
                            let Some(er) = w.rules.get(&e.type_name) else { return false };
                            let (ex, ey) = (e.x + e.foot_x / 2, e.y + e.foot_y / 2);
                            let er_reach = (er.range / ns_sim::UNIT) as i32 + 1;
                            if er.lanes() {
                                (ex - cx).abs() <= 2 && (ey - cy).abs() <= er_reach || (ey - cy).abs() <= 2 && (ex - cx).abs() <= er_reach
                            } else {
                                d2((ex, ey), (cx, cy)) <= er_reach * er_reach
                            }
                        })
                        .count()
                };
                if !covered {
                    let mut placed = false;
                    // Of the weapons to hand, the one that can stand where
                    // the fewest enemy guns reach.
                    let mut choice: Option<(usize, &str, (i32, i32))> = None;
                    let mut to_hand = false;
                    for name in ["windArcher", "sunArcher", "sunCannon"] {
                        let Some(r) = w.rules.get(name) else { continue };
                        if !ready(name) {
                            continue;
                        }
                        let reach = (r.range / ns_sim::UNIT) as i32 - 1;
                        // A cannon fires down a lane north, south, east or west.
                        let lanes = r.lanes();
                        if lanes && at_priest {
                            continue;
                        }
                        to_hand = true;
                        let spots: Vec<(i32, i32)> = own_ground
                            .iter()
                            .copied()
                            .filter(|&(x, y)| {
                                let (cx, cy) = (x + 1, y + 1);
                                if lanes {
                                    (cx - target.0).abs() <= 1 && (cy - target.1).abs() <= reach || (cy - target.1).abs() <= 1 && (cx - target.0).abs() <= reach
                                } else {
                                    let (dx, dy) = ((target.0 - cx) as i64, (target.1 - cy) as i64);
                                    d2((cx, cy), target) <= reach * reach && (!r.arc() || ns_sim::world::in_arc(ns_sim::world::side_of(dx, dy), dx, dy))
                                }
                            })
                            .collect();
                        let spots: Vec<(i32, i32)> = spots.into_iter().filter(|&(x, y)| w.can_place(me, r, x, y).is_ok()).collect();
                        let Some(least) = spots.iter().map(|&c| exposure(c)).min() else { continue };
                        let spots: Vec<(i32, i32)> = spots.into_iter().filter(|&c| exposure(c) == least).collect();
                        if let Some(c) = place_near(w, me, name, target, &spots) {
                            if choice.is_none_or(|(e, _, _)| least < e) {
                                choice = Some((least, name, c));
                            }
                        }
                    }
                    // Bridges only until the ground is within a Disc
                    // Thrower's reach, leaving open sky off their ends.
                    let close = (0..w.height).flat_map(|y| (0..w.width).map(move |x| (x, y))).filter(|&(x, y)| w.cell_owner(x, y) == Some(me)).map(|c| d2(c, target)).min().unwrap_or(i32::MAX);
                    // Where an enemy Temple keeps the island to its side
                    // ("Subtle Defense" C), up to a Sun Cannon's reach.
                    let guarded = w.entities.values().any(|e| enemy(e) && w.rules.get(&e.type_name).is_some_and(|r| r.temple));
                    let reach = if guarded && w.is_allowed(me, "sunCannon") { w.rules.get("sunCannon").map_or(6, |r| (r.range / ns_sim::UNIT) as i32 - 1) } else { 6 };
                    // Ground near enough that no more bridge goes out, and no
                    // weapon to hand able to stand in reach.
                    let starved = to_hand && choice.is_none() && close <= reach * reach;
                    if let Some((_, name, (x, y))) = choice {
                        // A Crossbow turned to face it.
                        let facing = ns_sim::world::side_of((target.0 - x - 1) as i64, (target.1 - y - 1) as i64);
                        out.push(CommandKind::Build { type_name: name.into(), x, y, facing });
                        placed = true;
                    }
                    // Before the Priest, a Generator only with a Disc Thrower
                    // still to be had after it: with no Golem yet there is no
                    // Storm Power coming in.
                    let afford = !at_priest || ["windBattery", "sunArcher"].iter().filter_map(|n| w.rules.get(n)).map(|r| r.cost).sum::<i64>() <= power;
                    if !placed && afford && ready("windBattery") {
                        // Only where it carries the Energy forward.
                        let nearest = w.entities.values().filter(|e| e.owner == Some(me) && (kind(e) == Some(Kind::Battery) || w.rules.get(&e.type_name).is_some_and(|r| r.temple))).map(|e| d2((e.x, e.y), target)).min().unwrap_or(i32::MAX);
                        // With no weapon able to stand in reach, any step nearer.
                        let step = if starved { 2.0 } else { 8.0 };
                        let forward = |c: (i32, i32)| ((d2(c, target) as f64).sqrt() + step) < (nearest as f64).sqrt();
                        let battery = w.rules.get("windBattery");
                        let pick = |cells: &[(i32, i32)]| cells.iter().copied().filter(|&c| forward(c) && battery.is_some_and(|r| w.can_place(me, r, c.0, c.1).is_ok())).min_by_key(|&c| (exposure(c), d2(c, target), c));
                        if let Some((x, y)) = pick(&own_island).or_else(|| pick(&own_ground)) {
                            out.push(CommandKind::Build { type_name: "windBattery".into(), x, y, facing: 0 });
                            placed = true;
                        }
                    }
                    if !placed && close > reach * reach {
                        if let Some(c) = lay_toward(w, me, target) {
                            game.outbox.push(c);
                        }
                    }
                }
            } else if let Some(c) = w.entities.values().filter(|e| kind(e) == Some(Kind::Geyser) && w.geyser_owner(e).is_none()).map(|e| (e.x + 1, e.y + 1)).min_by_key(|&g| d2(g, hc)).and_then(|g| lay_toward(w, me, g)) {
                game.outbox.push(c);
            }
            if std::env::var("NS_TUT_DEBUG").is_ok_and(|v| v == n.to_string()) && !out.is_empty() {
                eprintln!("{} {} power {} {:?} {:?}", tick / TICK_HZ, t.letter as char, power, out, game.outbox);
            }
            for k in out {
                game.issue(k);
            }
            let cmds = std::mem::take(&mut game.outbox);
            game.step(&cmds);
        }
        let shown: String = letters.iter().map(|&l| l as char).collect();
        eprintln!("tutorial {n}: pages {shown} by {} s, power {}", game.world.tick / TICK_HZ as u64, game.world.player(me).map_or(0, |p| p.storm_power));
        if std::env::var("NS_TUT_DEBUG").is_ok() {
            let w = &game.world;
            for e in w.entities.values().filter(|e| w.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Geyser)) {
                eprintln!("  geyser ({},{}) owner {:?} cargo {}", e.x, e.y, w.geyser_owner(e), e.cargo);
            }
            for e in w.entities.values().filter(|e| e.owner.is_some()) {
                eprintln!("  {:?} {} ({},{}) hp {} built {} job {:?} spell {:?} cast {:?}", e.owner, e.type_name, e.x, e.y, e.hp, e.built_permille, e.job, e.spell, w.can_cast(me, e.id));
            }
            let (x0, y0, x1, y1) = w.entities.values().filter(|e| e.owner.is_some()).fold((999, 999, 0, 0), |a, e| (a.0.min(e.x), a.1.min(e.y), a.2.max(e.x), a.3.max(e.y)));
            for y in (y0 - 4).max(0)..(y1 + 6).min(w.height) {
                let row: String = ((x0 - 6).max(0)..(x1 + 8).min(w.width)).map(|x| {
                    if let Some(o) = w.cell(x, y).and_then(|c| c.occupant) { let Some(e) = w.entities.get(&o) else { eprintln!("stale occupant {o} at ({x},{y})"); return '!' }; return if e.owner == Some(me) { e.type_name.chars().next().unwrap().to_ascii_uppercase() } else { e.type_name.chars().next().unwrap() }; }
                    match w.cell(x, y).map(|c| c.ground) { Some(Ground::Island(_)) => if w.cell_owner(x, y) == Some(me) { ':' } else { '.' }, Some(Ground::Bridge(_)) => '=', Some(Ground::Platform(_)) => '_', _ => ' ' }
                }).collect();
                eprintln!("{y:3} {row}");
            }
        }
        Some(shown)
    }

    #[test]
    fn later_tutorials_played_with_commands() {
        // Tutorial 5 is played through by hand; this scripted player gets
        // as far as the captured Priest (F) but not his sacrifice (G): once
        // unfinished towers stopped shielding and bridges stopped joining
        // farmed rim, its plain strategy runs short of Storm Power for the
        // Altar.
        for (n, mission, fort, pages) in [(4, "tutorial4", "TacticalCombat", "ABCDEFGHI"), (5, "tutorial5", "SubtleDefense", "ABCDEF"), (6, "tutorial6", "RawPower", "ABCDEF")] {
            let Some(shown) = play(n, mission, fort, 15) else { return };
            assert_eq!(shown, pages, "tutorial {n}");
        }
    }
}
