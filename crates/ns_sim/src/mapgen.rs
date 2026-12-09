//! Skirmish and mission set-up.
//!
//! A mission plays on its own fort (`*.fort`, built by [`crate::fortmap`])
//! with the mission's players, colours, technology and starting storm
//! power; skirmishes and battles use the generator below.

use std::sync::Arc;

use ns_formats::{Fort, MissionScript};

use crate::fortmap::MissionMap;

use crate::rules::Rules;
use crate::world::World;

#[derive(Debug, Clone)]
pub struct PlayerSetup {
    pub name: String,
    pub color: String,
    pub team: u8,
    pub ai: bool,
    pub storm_power: i64,
    pub tech: Vec<String>,
    /// Items in the Production Window from the start (`myProd`).
    pub prod: Vec<String>,
    /// The only types this player may build (`techAllowed`); empty: any.
    pub allowed: Vec<String>,
    /// A computer player that does nothing (`aiOff`) ...
    pub idle: bool,
    /// ... or starts without its Temple (`aiNoTemple`).
    pub no_temple: bool,
    /// Multiplayer: the level of the Altar on the player's home island
    /// (1 to 3; an Upgraded Altar stands there from the start), ...
    pub altar: u8,
    /// ... the player's Rank (0 to [`crate::world::MAX_RANK`]) ...
    pub rank: u8,
    /// ... and the Knowledge a new Rank starts over with (the Golem,
    /// Disc Thrower, Sun Cannon and one Generator).
    pub basics: Vec<String>,
    /// The seed of the player's home territory (its fort's, which the
    /// original keeps from battle to battle); 0: one drawn for the battle.
    pub home: u8,
    /// The buildings left standing on the home island when the last
    /// battle ended: the home island "is the only island that will persist
    /// from battle to battle" (`help.english`). Only with `home` set.
    pub fort: Vec<Kept>,
    /// A computer player's `AiParameters` (the mission's `ai...` keys).
    pub ai_params: ns_formats::mission::AiParams,
}

#[derive(Debug, Clone)]
pub struct MatchSetup {
    pub seed: u64,
    pub width: i32,
    pub height: i32,
    pub players: Vec<PlayerSetup>,
    pub neutral_islands: u32,
    /// Where each player stood on the Challenge Ring (a slot, 0-7,
    /// clockwise from the top): their home lies in that direction. Empty:
    /// spread evenly.
    pub slots: Vec<u8>,
    /// The battle options, as indices into each option's values (the
    /// Serenisphere's `OPTIONS`); empty: the port's own defaults.
    pub options: Vec<u8>,
    /// Types no one may build in this battle (the ring's Excluded Units).
    pub excluded: Vec<String>,
    /// The mission's own map; `None` generates one.
    pub map: Option<Arc<MissionMap>>,
    /// New geysers keep appearing during the battle (`moreGeysers`).
    pub more_geysers: bool,
}

/// The sockets of the Challenge Ring sprite (`battleIsland` A00, 193x117),
/// relative to its centre and clockwise from the top: where the eight
/// players' pips sit.
pub const RING_SOCKETS: [(i32, i32); 8] = [(1, -51), (62, -36), (88, 0), (62, 37), (1, 52), (-60, 37), (-88, 0), (-60, -36)];

/// The direction of ring slot `s` (radians, y down).
pub fn slot_angle(s: usize) -> f64 {
    let (x, y) = RING_SOCKETS[s % 8];
    (y as f64 / 52.0).atan2(x as f64 / 88.0)
}

/// The original's player colours in order (`/none/blue/red/white/green/
/// purple/yellow/lightblue/orange/`): colour n is row n
/// of `playerColorTable`, and player n takes colour n unless a mission
/// names another (`setColorRemap`, from `makeBrain`).
pub const COLORS: [&str; 8] = ["blue", "red", "white", "green", "purple", "yellow", "lightblue", "orange"];

/// The number (1-8) of a colour name, as the original's colour list
/// numbers it; 0 for none or an unknown name.
pub fn color_index(name: &str) -> u8 {
    COLORS.iter().position(|c| c.eq_ignore_ascii_case(name)).map_or(0, |i| i as u8 + 1)
}

/// What a player brings from battle to battle in multiplayer play: his
/// Knowledge, his Altar's level, his Rank, and the Knowledge a new Rank
/// starts over with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Knowledge {
    /// Lowercase type names; empty means everything (no profile).
    pub tech: Vec<String>,
    pub altar: u8,
    pub rank: u8,
    pub basics: Vec<String>,
    /// The home territory's seed (see [`PlayerSetup::home`]).
    pub home: u8,
    /// What stands on the home island (see [`PlayerSetup::fort`]).
    pub fort: Vec<Kept>,
}

/// A building kept on a player's home island from battle to battle: its
/// type, its top-left cell from the home island's top-left corner, its
/// facing and its Upgrades.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Kept {
    pub type_name: String,
    pub x: i16,
    pub y: i16,
    pub facing: u8,
    pub upgrades: u8,
}

/// Buildings a fort keeps at most.
pub const MAX_KEPT: usize = 96;

impl PlayerSetup {
    /// Starts the player with `k`.
    pub fn know(&mut self, k: &Knowledge) {
        self.tech = k.tech.clone();
        self.altar = k.altar.max(1);
        self.rank = k.rank;
        self.basics = k.basics.clone();
        self.home = k.home;
        self.fort = k.fort.iter().take(MAX_KEPT).cloned().collect();
    }

    pub fn knowledge(&self) -> Knowledge {
        Knowledge { tech: self.tech.clone(), altar: self.altar, rank: self.rank, basics: self.basics.clone(), home: self.home, fort: self.fort.clone() }
    }
}

impl MatchSetup {
    pub fn skirmish(seed: u64, humans: usize, ais: usize) -> Self {
        let mut players = Vec::new();
        for i in 0..humans + ais {
            players.push(PlayerSetup {
                name: if i < humans { format!("Player {}", i + 1) } else { format!("Storm Lord {}", i + 1) },
                color: COLORS[i % COLORS.len()].into(),
                team: i as u8,
                ai: i >= humans,
                storm_power: 3000,
                tech: Vec::new(),
                prod: Vec::new(),
                allowed: Vec::new(),
                idle: false,
                no_temple: false,
                altar: 1,
                rank: 0,
                basics: Vec::new(),
                home: 0,
                fort: Vec::new(),
                ai_params: Default::default(),
            });
        }
        // Battles keep making geysers ("more will be generated throughout the
        // battle", `help.english`).
        Self { seed, width: 72, height: 54, players, neutral_islands: 10, slots: Vec::new(), options: Vec::new(), excluded: Vec::new(), map: None, more_geysers: true }
    }

    /// Players, technology and money from a mission script; the human is
    /// slot 1, AI slots follow the script.
    pub fn from_mission(seed: u64, m: &MissionScript) -> Self {
        let mut ais = m.ai_players();
        ais.retain(|a| a.slot != 1);
        if ais.is_empty() && m.get("aiName").is_some() {
            ais.push(m.ai_profile(2));
        }
        Self::with_ais(seed, m, ais)
    }

    fn with_ais(seed: u64, m: &MissionScript, ais: Vec<ns_formats::mission::AiSetup>) -> Self {
        let mut players = vec![PlayerSetup {
            name: "You".into(),
            color: "blue".into(),
            team: 1,
            ai: false,
            storm_power: m.int("myStartMoney").unwrap_or(3000),
            tech: m.my_tech().iter().map(|s| s.to_ascii_lowercase()).collect(),
            prod: m.my_prod(),
            allowed: m.tech_allowed(),
            idle: false,
            no_temple: false,
            altar: 1,
            rank: 0,
            basics: Vec::new(),
            home: 0,
            fort: Vec::new(),
            ai_params: Default::default(),
        }];
        // Alliances: an AI that lists slot 1 as ally, or that other AIs
        // declare as their enemy while declaring none itself (the governor
        // in "To the Rescue!"), fights with the human. AIs allied with each
        // other share a team; the rest fight alone.
        for ai in &ais {
            let victim = ai.enemy.is_none() && ais.iter().any(|o| o.enemy == Some(ai.slot));
            let team = if ai.allies.contains(&1) || victim {
                1
            } else {
                ai.allies.iter().copied().chain([ai.slot]).min().unwrap_or(ai.slot) as u8 + 10
            };
            players.push(PlayerSetup {
                name: if ai.name.is_empty() { format!("Storm Lord {}", ai.slot) } else { ai.name.clone() },
                color: if ai.color.is_empty() { COLORS[(ai.slot as usize).saturating_sub(1) % 8].into() } else { ai.color.clone() },
                team,
                ai: true,
                storm_power: ai.start_money.max(1500),
                tech: ai.tech.iter().map(|s| s.to_ascii_lowercase()).collect(),
                prod: Vec::new(),
                allowed: Vec::new(),
                idle: ai.off,
                no_temple: ai.no_temple,
                altar: 1,
                rank: 0,
                basics: Vec::new(),
                home: 0,
                fort: Vec::new(),
                ai_params: ai.params.clone(),
            });
        }
        let more_geysers = m.int("moreGeysers").unwrap_or(0) != 0;
        Self { seed, width: 72, height: 54, players, neutral_islands: 10, slots: Vec::new(), options: Vec::new(), excluded: Vec::new(), map: None, more_geysers }
    }

    /// The mission's players on the mission's fort: the human is the
    /// fort's player 1, each AI its `ai<N>` number.
    /// Every other player the fort holds is an AI (`ai<N>` keys over the
    /// unnumbered ones).
    pub fn from_mission_fort(seed: u64, m: &MissionScript, fort: &Fort) -> Self {
        let mut owners: Vec<u8> = fort.objects.iter().map(|o| o.owner).filter(|&o| (2..=8).contains(&o)).collect();
        owners.sort_unstable();
        owners.dedup();
        let ais = owners.iter().map(|&n| m.ai_profile(n as u32)).collect();
        let mut s = Self::with_ais(seed, m, ais);
        let slots = std::iter::once(1).chain(owners).collect();
        let mut map = MissionMap::new(fort, slots);
        // Only `randGeysers` makes initial geysers in a mission
        // (`TutorialMission::initVars`; every shipped
        // mission is a "Tutorial"). The demo "The Storm Rages" has none
        // and its fort none either, and without `moreGeysers` the storm
        // makes none (`disallowStormDistribution`), so it is
        // fought without geysers. A tutorial makes its own when its script
        // says so.
        map.rand_geysers = m.int("randGeysers").unwrap_or(0) != 0;
        s.map = Some(Arc::new(map));
        s
    }

    pub fn build(&self, rules: Arc<Rules>) -> World {
        if let Some(map) = &self.map {
            return crate::fortmap::build(map, self, rules);
        }
        crate::battlemap::build(self, rules)
    }
}

/// Bridge Slots (`globalBattleOptions[0] * 2 + 2`), Unit Rate (the
/// refresh delay: 30, 15 or 8 seconds), Generator Range
/// (14, 22 or 30), Kill Reward, Breakable Alliances and
/// Storm Power per Geyser.
pub(crate) fn apply_options(w: &mut World, setup: &MatchSetup) {
    w.more_geysers = setup.more_geysers;
    // A battle on a generated map is multiplayer play: Obelisks rise
    // (`addRandom.cpp`: `!inSingle`), Outposts and prayers are allowed.
    w.multiplayer = setup.map.is_none();
    let opt = |i: usize| setup.options.get(i).copied();
    if let Some(v) = opt(0) {
        w.piece_slots = (v as usize * 2 + 2).min(crate::world::MAX_PIECES);
    }
    if let Some(v) = opt(1) {
        w.unit_refresh = [30, 15, 8][v as usize % 3] * crate::rules::TICK_HZ;
    }
    if let Some(v) = opt(3) {
        w.generator_range = [14, 22, 30][v as usize % 3];
    }
    if let Some(v) = opt(6) {
        w.geyser_yield = [1000, 2000, 3000][v as usize % 3];
    }
    w.excluded = setup.excluded.iter().map(|s| s.to_ascii_lowercase()).collect();
    if let Some(v) = opt(4) {
        w.kill_reward = [0, 25, 50, 100][v as usize % 4];
    }
    if let Some(v) = opt(5) {
        w.breakable_alliances = v != 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Kind;
    use crate::world::PlayerId;

    #[test]
    fn colours_number_as_the_original_list() {
        assert_eq!(color_index("blue"), 1);
        assert_eq!(color_index("White"), 3);
        assert_eq!(color_index("lightblue"), 7);
        assert_eq!(color_index("orange"), 8);
        assert_eq!(color_index("none"), 0);
        // A skirmish gives player n colour n, as `clearColorRemap` does.
        let m = MatchSetup::skirmish(1, 1, 7);
        for (i, p) in m.players.iter().enumerate() {
            assert_eq!(color_index(&p.color) as usize, i + 1);
        }
    }

    /// An Upgraded Altar is on its home island from the start.
    #[test]
    fn an_upgraded_altar_comes_along() {
        let rules = Arc::new(Rules::builtin());
        let mut s = MatchSetup::skirmish(7, 1, 1);
        s.players[0].know(&Knowledge { tech: vec!["suncannon".into()], altar: 3, rank: 2, basics: vec!["suncannon".into()], home: 0, fort: Vec::new() });
        let w = s.build(rules);
        let p = w.player(1).unwrap();
        assert_eq!((p.altar_level, p.rank), (3, 2));
        // (The builtin rules stand an Altar in for each Temple.)
        let altars = |o: PlayerId| w.entities.values().filter(|e| e.owner == Some(o) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Altar)).collect::<Vec<_>>();
        let a = altars(1).into_iter().find(|e| e.upgrades == 2).expect("an Upgraded Altar");
        assert!(a.complete());
        assert_eq!(w.cell(a.x, a.y).map(|c| c.ground), Some(crate::world::Ground::Island(p.home_island)));
        assert_eq!(altars(2).len(), 1, "the Temple's stand-in alone");
    }

    #[test]
    fn skirmish_builds_homes() {
        let rules = Arc::new(Rules::builtin());
        let w = MatchSetup::skirmish(7, 1, 1).build(rules);
        assert_eq!(w.players.len(), 2);
        assert!(w.islands.len() >= 4);
        for p in &w.players {
            assert_ne!(p.home_island, u16::MAX, "{} has a home", p.name);
        }
    }

    #[test]
    fn ring_slots_and_battle_options() {
        let rules = std::sync::Arc::new(crate::Rules::builtin());
        let mut m = MatchSetup::skirmish(5, 2, 0);
        // Slot 0 is the top of the ring, slot 4 the bottom.
        m.slots = vec![0, 4];
        m.options = vec![0, 2, 0, 1, 3, 1, 1];
        let w = m.build(rules.clone());
        assert_eq!((w.piece_slots, w.kill_reward, w.breakable_alliances), (2, 100, true));
        let home = |p: u8| w.islands.iter().find(|i| i.owner == Some(p)).map(|i| i.y).unwrap();
        assert!(home(1) < home(2), "the top slot's home lies to the north");
        // The defaults: four slots, a quarter back for a kill, and complete
        // alliances that hold.
        m.options = vec![1, 2, 0, 1, 1, 0, 1];
        let mut w = m.build(rules);
        assert_eq!((w.piece_slots, w.kill_reward, w.breakable_alliances), (4, 25, false));
        w.players[0].allies |= crate::world::bit(2);
        assert!(!w.alliance_locked(1, 2), "a request may be withdrawn");
        w.players[1].allies |= crate::world::bit(1);
        assert!(w.alliance_locked(1, 2), "a complete alliance holds");
    }
}
