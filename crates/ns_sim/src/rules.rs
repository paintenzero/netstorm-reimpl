//! Game rules compiled from the original `.type` definitions.
//!
//! All values are converted to integers once, so the simulation itself never
//! touches floating point and stays bit-identical across machines (required
//! for lockstep multiplayer).

use std::collections::BTreeMap;

use ns_formats::{GameData, Theme, TypeDef};

/// Simulation ticks per second.
pub const TICK_HZ: i64 = 20;
/// Sub-cell resolution of positions: one board cell = `UNIT` position units.
pub const UNIT: i64 = 256;
/// Hit points are kept in thousandths so fractional per-tick damage adds up.
pub const MILLI: i64 = 1000;

/// How walkers cross a piece's footprint: `place` writes
/// `footprintFlags` into the terrain the path search reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Crossing {
    /// Anywhere on it: no walker-blocking bit (crystals, Obelisks, trees).
    #[default]
    Open,
    /// Only its outermost ring: Temples, Workshops and Outposts,
    /// emplacements, Altars, geysers and Residences (`vortex factory
    /// emplacement dais geyser residence`, mask `DAT_005395CC`) block their
    /// inside, except that an Altar leaves a lane down its middle column
    /// from the top edge to the centre.
    Ring,
    /// Nowhere (`walkBlocking`).
    Shut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Shoots ground targets (cannon, archer families).
    Shooter,
    /// Spawns aerial attackers (aviary); modelled as a long-range shooter.
    Aviary,
    /// Supplies energy (`minUsage < 0`).
    Battery,
    /// Absorbs damage, blocks shots.
    Blocker,
    /// Walls; high HP.
    Fence,
    /// Production buildings.
    Factory,
    /// The high priest: lose him and you lose.
    Priest,
    /// The temple altar the priest serves.
    Altar,
    /// Storm geyser: income when attached to a player's territory.
    Geyser,
    /// Storm crystal lying on an island.
    Nugget,
    /// Walkers, balloons and other movers (not simulated yet).
    Mobile,
    /// A Spell (`bomb`): what an Obelisk holds and a transport casts;
    /// `range` is its reach, `cost` the Storm Power of a cast.
    Spell,
    /// An Obelisk (`buried`): a transport that reads it learns its Spell.
    Obelisk,
    /// Anything else (decor, effects).
    Other,
}

#[derive(Debug, Clone)]
pub struct UnitRules {
    pub name: String,
    pub description: String,
    pub kind: Kind,
    pub theme: Option<Theme>,
    pub level: i64,
    pub cost: i64,
    pub max_hp_milli: i64,
    /// Whether the type gives `maxHitPoints` at all (typeflag 0x10, set as
    /// the key is read). Without it a unit has no hit
    /// points (`MainSquid::hasHitPoints`): no gun picks it
    /// (`isGoodTarget`) and nothing harms it. So the Dust Devil
    /// ("they're invulnerable!"), the Growing Ice Tower, the Temple and
    /// the Altar.
    pub has_hp: bool,
    pub foot_x: i32,
    pub foot_y: i32,
    /// Weapon range in position units.
    pub range: i64,
    /// Damage per tick in milli-HP at full energy.
    pub damage_per_tick: i64,
    /// `delayBetweenShots`, in ticks: the pause a gun takes after each
    /// shot (0 unless set). `GunProcess::fire` next wakes the gun that long after. The Sun Cannon has
    /// 5 seconds, the Lightning Tower 1.
    pub shot_delay: i64,
    /// Energy draw (negative supplies energy, as in the original data).
    pub min_usage: i64,
    pub max_usage: i64,
    /// Ticks to construct.
    pub build_ticks: i64,
    /// Footprint turns into owned ground (`createsisland`).
    pub creates_island: bool,
    pub tech_bit: Option<i64>,
    pub projectile: Option<String>,
    /// The CD has sprites for this type. A few types (the sun generator,
    /// the foci) are defined but have no shape bank in the shipped game.
    pub has_art: bool,
    /// Walks over ground and bridges (`walker` flag: the Priest and the
    /// Ground Transports) and carries Storm Crystals.
    pub walker: bool,
    /// Walking speed in position units per tick (`speed`, cells a second:
    /// a route's times are its lengths over it, `TimedRoute::setTimes`).
    pub speed: i64,
    /// Takes Storm Crystals in (`vortex`: the Temples).
    pub temple: bool,
    /// Flies over the sky (`balloon`: the Aerial Transports): it never
    /// falls and stands in nobody's way.
    pub flies: bool,
    /// Keeps away from cracked bridges and stops before a fallen one
    /// (`help.english`: "Golem are dumb, and they will walk straight off a
    /// bridge if it is broken. All other Transports stop before falling to
    /// their deaths").
    pub careful: bool,
    /// Moves off a dangerous bridge (level 5 or less) by itself when it
    /// stands there (`help.english`: "If a Priest or a Crystal Crab is
    /// standing on a dangerous bridge, it will try to move automatically
    /// to a safer position"; `adjust`, moves the `priest` and
    /// `rainWalker` it finds standing).
    pub evacuates: bool,
    /// How walkers cross its footprint.
    pub crossing: Crossing,
    /// Turning speed in thousandths of a degree per tick (`turningSpeed`,
    /// degrees a second); 0 turns at once.
    pub turn: i64,
    /// The Energy it takes to build (`mana`): one letter per unit of
    /// Energy, `w`ind, `r`ain, `t`hunder or `s`un (any).
    pub mana: String,
    /// A Workshop (`factory`): the Priest raises it, and its slots put
    /// Knowledge into production.
    pub workshop: bool,
    /// An Outpost (multiplayer): it wards the island it stands on for
    /// whoever has the most there, and takes Storm Crystals in.
    pub outpost: bool,
    /// An Aerial Attacker (`flyer`: the Whirligig, Dust Devil, Man o'
    /// War): made by its base, it flies from target to target.
    pub flyer: bool,
    /// An Aerial Attack Base's attacker (`sunAviary` makes `sunFlyer`).
    pub launches: Option<String>,
    /// The type's `group` (`archer`, `cannon`, `blocker`, `fence`, ...):
    /// a `cannon` fires down straight lanes, an `archer` anywhere in reach
    /// (`ns_gun_resolve_target`).
    pub group: String,
    /// Aimed as it is laid (`saveFrame`): right-click turns it.
    pub aimed: bool,
    /// The side letter of each frame line (a fort saves an aimed unit's
    /// frame, and a bridge tile's).
    pub sides: Vec<u8>,
    /// Of a bridge's frame lines: 1 for `cracked`, 2 for `hard`, else 0.
    pub frame_states: Vec<u8>,
    /// Of a bridge's frame lines: the number in the label (`B02` is 2,
    /// its cracked `B12` 12, the `hard` frames 20).
    pub frame_numbers: Vec<u8>,
    /// Nimbians that run out when it is destroyed (`populateOrFlee`): five from a Workshop, Outpost or Temple (`factory`,
    /// `vortex`), two from a balloon, three from a `bulf`, one from
    /// anything else that is an `emplacement`, `walker` or `flyer`; none
    /// from the Sun and Rain walkers or the Rain and Wind flyers.
    pub dudes: u8,
    /// A home Nimbians run to (`homeList`: a Temple, an Outpost or a
    /// Residence).
    pub home: bool,
    /// Walkers sent to it aim inside its top row rather than above it
    /// (`getTopCenter`: genus `geyser` or `emplacement`).
    pub door_inside: bool,
}

impl UnitRules {
    pub fn from_def(def: &TypeDef) -> Self {
        let class = def.string("class").unwrap_or("").to_ascii_lowercase();
        let f = |k: &str| def.float(k).unwrap_or(0.0);
        // `group` (RiftType's ns_rift_group) is the primary classification;
        // type flags cover the special singletons.
        let group = def.string("group").unwrap_or("").to_ascii_lowercase();
        let by_group = match group.as_str() {
            "cannon" | "archer" => Some(Kind::Shooter),
            "aviary" => Some(Kind::Aviary),
            "battery" => Some(Kind::Battery),
            "blocker" => Some(Kind::Blocker),
            "fence" => Some(Kind::Fence),
            "factory" | "vortex" | "focus" => Some(Kind::Factory),
            "walker" | "balloon" | "flyer" => Some(Kind::Mobile),
            _ => None,
        };
        let kind = if def.has_flag("priest") {
            Kind::Priest
        } else if let Some(k) = by_group {
            k
        } else if def.has_flag("priest") {
            Kind::Priest
        } else if def.has_flag("altar") || def.has_flag("dais") {
            Kind::Altar
        } else if def.has_flag("bomb") {
            Kind::Spell
        } else if def.has_flag("buried") {
            Kind::Obelisk
        } else if def.has_flag("geyser") {
            Kind::Geyser
        } else if def.has_flag("nugget") {
            Kind::Nugget
        } else if def.has_flag("battery") {
            Kind::Battery
        } else if def.has_flag("aviary") {
            Kind::Aviary
        } else if def.has_flag("blocker") {
            Kind::Blocker
        } else if def.has_flag("fence") {
            Kind::Fence
        } else if def.has_flag("factory") {
            Kind::Factory
        } else if def.has_flag("walker") || def.has_flag("balloon") || def.has_flag("flyer") {
            Kind::Mobile
        } else if class == "shooter" || def.float("hpPerSec").is_some_and(|v| v > 0.0) && def.has_flag("emplacement") {
            Kind::Shooter
        } else {
            Kind::Other
        };
        let name = def.name.clone();
        let projectile = match kind {
            Kind::Shooter | Kind::Aviary => {
                let lower = name.to_ascii_lowercase();
                Some(if lower.contains("thunder") {
                    "thunderCannonMissile".into()
                } else if lower.contains("rain") {
                    "rainCannonMissile".into()
                } else if lower.contains("archer") || lower.starts_with("sun") {
                    "sunDisc".into()
                } else {
                    "bolt".into()
                })
            }
            _ => None,
        };
        // constructionRate: hit points built per second in the original; we
        // turn it into a build time (minimum one second).
        // Missing costs and Energy follow the type's group, level and
        // theme (type finalize): level x 400 for transports,
        // level x 200 for the rest; the theme's letter, then `s` at level
        // 2, and theme, theme, `s` at level 3. The Golem is free.
        let level = def.int("level").unwrap_or(1);
        let grouped = !group.is_empty();
        let mobile = def.has_flag("walker") || def.has_flag("balloon");
        let mut cost = def.int("cost").unwrap_or(0);
        if grouped && cost == 0 {
            cost = level * if mobile { 400 } else { 200 };
        }
        if def.name.eq_ignore_ascii_case("sunwalker") || kind == Kind::Priest {
            cost = 0;
        }
        let theme = def.string("theme").and_then(Theme::parse);
        let mut mana = def.string("mana").unwrap_or("").to_ascii_lowercase();
        if grouped && mana.is_empty() {
            let t = theme_letter(theme);
            mana = match level {
                1 => t.to_string(),
                2 => format!("{t}s"),
                3 => format!("{t}{t}s"),
                _ => String::new(),
            };
        }
        let rate = f("constructionRate");
        let hp = f("maxHitPoints").max(1.0);
        let build_secs = if rate > 0.0 { (hp / (rate * 10.0)).clamp(1.0, 20.0) } else { 3.0 };
        Self {
            description: def.string("description").unwrap_or(&name).to_string(),
            name,
            kind,
            theme,
            level,
            cost,
            max_hp_milli: (hp * MILLI as f64).round() as i64,
            has_hp: def.float("maxHitPoints").is_some(),
            foot_x: def.int("foot_x").or(def.int("footx")).unwrap_or(1).max(1) as i32,
            foot_y: def.int("foot_y").or(def.int("footy")).unwrap_or(1).max(1) as i32,
            range: (f("range") * UNIT as f64).round() as i64,
            damage_per_tick: (f("hpPerSec") * MILLI as f64 / TICK_HZ as f64).round() as i64,
            shot_delay: (f("delayBetweenShots") * TICK_HZ as f64).round() as i64,
            min_usage: def.int("minUsage").unwrap_or(0),
            max_usage: def.int("maxUsage").unwrap_or(0),
            build_ticks: (build_secs * TICK_HZ as f64).round() as i64,
            creates_island: def.has_flag("createsisland"),
            tech_bit: def.int("techBit"),
            projectile,
            has_art: true,
            // `windWalker.type` spells its flags `walkershadow`.
            walker: def.has_flag("walker") || def.has_flag("walkershadow") || def.has_flag("balloon"),
            speed: (f("speed") * UNIT as f64 / TICK_HZ as f64).round() as i64,
            temple: def.has_flag("vortex"),
            flies: def.has_flag("balloon") || def.has_flag("flyer"),
            careful: !def.name.eq_ignore_ascii_case("sunwalker"),
            evacuates: def.name.eq_ignore_ascii_case("priest") || def.name.eq_ignore_ascii_case("rainWalker"),
            crossing: if def.has_flag("walkblocking") || def.has_flag("blocking") {
                Crossing::Shut
            } else if kind == Kind::Altar || ["vortex", "factory", "emplacement", "dais", "geyser", "residence"].iter().any(|f| def.has_flag(f)) {
                Crossing::Ring
            } else {
                Crossing::Open
            },
            turn: {
                let t = f("turningSpeed") * 1000.0 / TICK_HZ as f64;
                if t >= 45_000.0 || t <= 0.0 { 0 } else { t.round() as i64 }
            },
            mana,
            // The Outpost is a `factory` too, but a Temple's stand-in.
            workshop: def.has_flag("factory") && !def.name.eq_ignore_ascii_case("outpost"),
            outpost: def.name.eq_ignore_ascii_case("outpost"),
            flyer: def.has_flag("flyer"),
            launches: None,
            group: def.string("group").map(|g| g.to_ascii_lowercase()).unwrap_or_default(),
            aimed: def.has_flag("saveframe") && matches!(kind, Kind::Shooter | Kind::Blocker),
            sides: if def.has_flag("saveframe") || def.has_flag("bridge") { def.frames.iter().map(|f| f.side).collect() } else { Vec::new() },
            frame_states: if def.has_flag("bridge") {
                def.frames.iter().map(|f| if f.has_flag("hard") { 2 } else if f.has_flag("cracked") { 1 } else { 0 }).collect()
            } else {
                Vec::new()
            },
            frame_numbers: if def.has_flag("bridge") { def.frames.iter().map(|f| f.image.min(255) as u8).collect() } else { Vec::new() },
            dudes: {
                let n = def.name.to_ascii_lowercase();
                let f = |k: &str| def.has_flag(k);
                if ["sunwalker", "rainwalker", "rainflyer", "windflyer"].contains(&n.as_str()) {
                    0
                } else if n == "bulf" {
                    3
                } else if f("balloon") {
                    2
                } else if f("factory") || f("vortex") {
                    5
                } else if f("emplacement") || f("walker") || f("flyer") {
                    1
                } else {
                    0
                }
            },
            home: def.has_flag("vortex") || def.name.eq_ignore_ascii_case("outpost") || def.has_flag("residence") || def.name.eq_ignore_ascii_case("residence"),
            door_inside: def.has_flag("geyser") || def.has_flag("emplacement"),
        }
    }

    /// A Ground or Aerial Transport (not the Priest): made in the
    /// Production Window while its owner has a Temple, it carries
    /// crystals and captured Priests.
    pub fn transport(&self) -> bool {
        self.walker && self.kind == Kind::Mobile
    }

    /// The Priest raises it himself, walking to the site (`help.english`:
    /// Temples and Altars).
    pub fn priest_built(&self) -> bool {
        (self.temple || self.kind == Kind::Altar || self.workshop || self.outpost) && self.has_art
    }

    /// The Energy a finished Temple or Generator gives out: its theme's
    /// letter, one unit, around it.
    pub fn energy_letter(&self) -> Option<char> {
        (self.temple || self.kind == Kind::Battery).then(|| theme_letter(self.theme))
    }

    /// A `cannon` fires straight north, south, east or west, down a lane
    /// one cell wide (`ns_gun_find_nearest`).
    pub fn lanes(&self) -> bool {
        self.group == "cannon"
    }

    /// A Rain or Thunder cannon keeps the lane it was aimed down; the
    /// others turn to any of the four (`ns_gun_use_solution`).
    pub fn fixed_lane(&self) -> bool {
        self.lanes() && matches!(self.theme, Some(Theme::Rain) | Some(Theme::Thunder))
    }

    /// The Crossbow fires within 30 degrees of where it was aimed
    /// (`ns_gun_aim_test`).
    pub fn arc(&self) -> bool {
        self.name.eq_ignore_ascii_case("windArcher")
    }

    /// The Vander Tower "only targets air-borne attackers or airborne
    /// Transports".
    pub fn air_only(&self) -> bool {
        self.name.eq_ignore_ascii_case("thunderArcher")
    }

    /// The Wind Tower's curved back is "utterly invulnerable", but not to
    /// air assault.
    pub fn guarded_back(&self) -> bool {
        self.name.eq_ignore_ascii_case("windBlocker")
    }

    /// The Bulwark "is utterly invulnerable to air assault".
    pub fn air_proof(&self) -> bool {
        self.name.eq_ignore_ascii_case("thunderBlocker")
    }

    /// The facing a fort's saved frame line shows (sides L, M, N, O face
    /// north, east, south, west).
    pub fn facing_of_frame(&self, line: usize) -> Option<u8> {
        match self.sides.get(line)? {
            b'L' => Some(0),
            b'M' => Some(2),
            b'N' => Some(4),
            b'O' => Some(6),
            _ => None,
        }
    }

    pub fn is_weapon(&self) -> bool {
        matches!(self.kind, Kind::Shooter | Kind::Aviary) && self.range > 0 && self.damage_per_tick > 0
    }

    /// Whether a player may construct this type at all.
    pub fn buildable(&self) -> bool {
        let unit = matches!(self.kind, Kind::Shooter | Kind::Aviary | Kind::Battery | Kind::Blocker | Kind::Fence) && self.cost > 0;
        // The Golem has no `cost`: it is free.
        (unit || self.transport() && self.speed > 0) && self.has_art
    }

    /// What its owner may Salvage ("You may Salvage any unit"): whatever
    /// can be built, and the Temples and Workshops a Priest raises (the
    /// original warns before those go, `SalvageVortex` and `SalvageInf`).
    /// Not the Priest, nor his Altar.
    pub fn salvageable(&self) -> bool {
        self.buildable() || (self.temple || self.workshop || self.outpost) && self.has_art
    }
}

/// A theme's Energy letter (`wrts`); a type without a theme
/// reads as Wind, the table's first.
pub fn theme_letter(t: Option<Theme>) -> char {
    match t {
        None | Some(Theme::Wind) => 'w',
        Some(Theme::Rain) => 'r',
        Some(Theme::Thunder) => 't',
        Some(Theme::Sun) => 's',
    }
}

/// Whether the Energy `have` (one letter per source) covers `need`:
/// every letter its own source, `s` taking any (`NsManaLabel::rewrite`).
pub fn mana_covered(need: &str, have: &[char]) -> bool {
    let mut left: Vec<char> = have.to_vec();
    // Exact letters first, so a Sun need does not take a Wind source a Wind need wants.
    let mut needs: Vec<char> = need.chars().collect();
    needs.sort_by_key(|&c| c == 's');
    for c in needs {
        let Some(i) = left.iter().position(|&h| c == 's' || h == c) else { return false };
        left.remove(i);
    }
    true
}

/// The full rule set, keyed by lowercase type name. Ordered map so iteration
/// is deterministic.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    pub units: BTreeMap<String, UnitRules>,
    /// Ticks between bridge pieces.
    pub bridge_cooldown: i64,
    /// Projectile speed in position units per tick.
    pub projectile_speed: i64,
    /// Ticks between shots of a weapon.
    pub shot_interval: i64,
    /// `superAlly` of `setup.cfg` ("allied players get to share each
    /// other's energy and build on each other's islands"), 1 on the
    /// released disc: an ally's Temples and Generators give Energy
    /// (`ManaGroup::countMana`) and his ground takes
    /// units (`isLegalDrop`), where the one who
    /// owns them has allied with the one building (`allyMatrix[owner][me]`).
    pub super_ally: bool,
}

impl Rules {
    pub fn from_data(data: &GameData) -> Self {
        let mut units = BTreeMap::new();
        for (k, u) in &data.types {
            let mut r = UnitRules::from_def(&u.def);
            r.has_art = u.bank.is_some();
            units.insert(k.clone(), r);
        }
        // An Aerial Attack Base launches the attacker of its name
        // (`sunAviary`, `sunFlyer`), and strikes with its strength.
        let bases: Vec<String> = units.iter().filter(|(_, r)| r.kind == Kind::Aviary).map(|(k, _)| k.clone()).collect();
        for k in bases {
            let flyer = k.replace("aviary", "flyer");
            // "Aerial Attackers cost nothing, and return nothing when
            // destroyed."
            if let Some(f) = units.get_mut(&flyer) {
                f.cost = 0;
            }
            if let Some(f) = units.get(&flyer).cloned() {
                let base = units.get_mut(&k).unwrap();
                base.launches = Some(f.name.clone());
                base.damage_per_tick = f.damage_per_tick;
                if base.range == 0 {
                    base.range = f.range;
                }
            }
        }
        let mut rules = Self::with_units(units);
        rules.super_ally = data.setup_value("superAlly").is_none_or(|v| v.parse::<i64>().map_or(true, |n| n != 0));
        rules
    }

    pub fn with_units(units: BTreeMap<String, UnitRules>) -> Self {
        Self {
            units,
            bridge_cooldown: 2 * TICK_HZ,
            projectile_speed: UNIT / 2,
            shot_interval: TICK_HZ,
            super_ally: true,
        }
    }

    pub fn get(&self, name: &str) -> Option<&UnitRules> {
        self.units.get(&name.to_ascii_lowercase())
    }

    /// The longest reach of any `archer` (`maxArcherRange`, set as types
    /// load), in position units.
    pub fn max_archer_range(&self) -> i64 {
        self.units.values().filter(|r| r.group == "archer").map(|r| r.range).max().unwrap_or(0)
    }

    pub fn buildable(&self) -> impl Iterator<Item = &UnitRules> {
        self.units.values().filter(|u| u.buildable())
    }

    /// A small rule set for tests that do not have the CD available.
    pub fn builtin() -> Self {
        let mk = |name: &str, kind: Kind, cost: i64, hp: i64, foot: i32, range: i64, dps: i64, min: i64, max: i64| UnitRules {
            name: name.into(),
            description: name.into(),
            kind,
            theme: None,
            level: 1,
            cost,
            max_hp_milli: hp * MILLI,
            has_hp: true,
            foot_x: foot,
            foot_y: foot,
            range: range * UNIT,
            damage_per_tick: dps * MILLI / TICK_HZ,
            shot_delay: 0,
            min_usage: min,
            max_usage: max,
            build_ticks: TICK_HZ,
            creates_island: matches!(kind, Kind::Shooter | Kind::Battery | Kind::Blocker | Kind::Fence),
            tech_bit: None,
            projectile: matches!(kind, Kind::Shooter).then(|| "bolt".into()),
            has_art: true,
            walker: kind == Kind::Priest,
            speed: if kind == Kind::Priest { 36 * UNIT / 20 / TICK_HZ } else { 0 },
            temple: kind == Kind::Altar,
            flies: false,
            careful: true,
            evacuates: kind == Kind::Priest,
            crossing: if matches!(kind, Kind::Priest | Kind::Mobile | Kind::Nugget | Kind::Obelisk | Kind::Spell | Kind::Other) { Crossing::Open } else { Crossing::Ring },
            turn: 0,
            mana: String::new(),
            workshop: false,
            outpost: false,
            flyer: false,
            launches: None,
            group: String::new(),
            aimed: false,
            sides: Vec::new(),
            frame_states: Vec::new(),
            frame_numbers: Vec::new(),
            dudes: 0,
            home: false,
            door_inside: false,
        };
        let mut units = BTreeMap::new();
        for u in [
            // `delayBetweenShots = 5.0`, as in its type file.
            UnitRules { theme: Some(Theme::Sun), shot_delay: 5 * TICK_HZ, ..mk("sunCannon", Kind::Shooter, 400, 600, 3, 20, 14, 20, 200) },
            UnitRules { theme: Some(Theme::Rain), ..mk("rainBattery", Kind::Battery, 400, 800, 3, 0, 0, -100, -100) },
            UnitRules { theme: Some(Theme::Sun), ..mk("sunBlocker", Kind::Blocker, 300, 2000, 3, 0, 0, 0, 0) },
            mk("priest", Kind::Priest, 0, 100, 1, 0, 0, 0, 0),
            mk("altar", Kind::Altar, 0, 1500, 7, 0, 0, 0, 0),
            mk("geyser", Kind::Geyser, 0, 2000, 3, 0, 0, 0, 0),
            mk("nugget", Kind::Nugget, 200, 10, 1, 0, 0, 0, 0),
            mk("buried", Kind::Obelisk, 0, 0, 1, 0, 0, 0, 0),
            UnitRules { outpost: true, theme: Some(Theme::Sun), ..mk("outpost", Kind::Factory, 600, 2000, 4, 0, 0, 0, 0) },
            mk("bombExplodeSmall", Kind::Spell, 300, 0, 1, 1, 0, 0, 0),
            mk("bombExplodeMedium", Kind::Spell, 400, 0, 1, 3, 0, 0, 0),
            mk("bombExplodeLarge", Kind::Spell, 800, 0, 1, 7, 0, 0, 0),
            mk("bombSpecialOne", Kind::Spell, 100, 0, 1, 3, 0, 0, 0),
            mk("bombHardener", Kind::Spell, 150, 0, 1, 7, 0, 0, 0),
            mk("bombHeal", Kind::Spell, 200, 0, 1, 9, 0, 0, 0),
            mk("bombInvisible", Kind::Spell, 1000, 0, 1, 7, 0, 0, 0),
            mk("bombParalyze", Kind::Spell, 1000, 0, 1, 7, 0, 0, 0),
            mk("bombTreason", Kind::Spell, 2000, 0, 1, 7, 0, 0, 0),
            // A Sun Workshop: two Production Slots for Sun Knowledge.
            UnitRules { workshop: true, theme: Some(Theme::Sun), ..mk("sunFactory", Kind::Factory, 800, 3000, 4, 0, 0, 0, 0) },
            // The Golem: free, and careless on bridges.
            UnitRules { walker: true, speed: 2 * UNIT / TICK_HZ, careful: false, theme: Some(Theme::Sun), ..mk("sunwalker", Kind::Mobile, 0, 50, 1, 0, 0, 0, 0) },
        ] {
            units.insert(u.name.to_ascii_lowercase(), u);
        }
        Self::with_units(units)
    }
}
