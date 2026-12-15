//! Deterministic world state and the fixed-rate tick.
//!
//! Everything here is integer arithmetic over ordered containers, so two
//! peers that apply the same commands at the same ticks reach bit-identical
//! states ([`World::checksum`]).

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::bridge::{bridge_side, random_canon, BridgePiece, PIECES, SINGLE};
pub use crate::bridge::{letter_mask, letter_sides};
use crate::rng::Rng;
use ns_formats::Theme;
use crate::rules::{theme_letter, Crossing, Kind, Rules, UnitRules, MILLI, TICK_HZ, UNIT};

pub type PlayerId = u8;
pub type EntityId = u32;

/// Bridge piece slots in the production bar. The original has
/// `globalBattleOptions[0] * 2 + 2` of them, shown two by two above the
/// produced items; every retail capture shows three rows, so six.
pub const MAX_PIECES: usize = 6;
/// Ticks a bridge piece spends cracked in the Production Window before it
/// turns solid (`help.english`: "When a bridge piece first appears in the
/// Production Window it is cracked, but if the piece remains in the
/// Window for a few seconds it becomes more solid"): the piece's state
/// goes to 1 with `setTimer(60)` in tenths of a second, and to 2, solid,
/// when that runs out.
pub const RIPEN: u64 = 6 * TICK_HZ as u64;
/// The fixed blast of a Temple (`vortex` type) going up.
pub const TEMPLE_BLAST: i64 = 400;
/// Produced or ordered items waiting in the production bar.
pub const MAX_STOCK: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ground {
    Sky,
    Island(u16),
    Bridge(PlayerId),
    /// Ground created under a `createsisland` building placed over the sky.
    Platform(PlayerId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ground: Ground,
    pub occupant: Option<EntityId>,
    /// Remaining hit points of a bridge cell (milli-HP).
    pub bridge_hp: i32,
    /// A Bridge Harden Spell made this bridge indestructible.
    pub hardened: bool,
    /// An edge farm (`edgefarm.type`, `dropBlocking walkBlocking`):
    /// nothing is built on it and nobody walks over it.
    pub farm: bool,
    /// A walker on a cell of a piece it crosses (`occupant` stays the
    /// piece): see [`Crossing`].
    pub walker: Option<EntityId>,
    /// The server record of the cell's bridge tile, or of the `noIsland`
    /// ground a weapon made under itself (see [`World::free_records`]);
    /// the bridge scan reaches a tile by it. 0 for none.
    pub laid: u32,
    /// A bridge tile's frame letter, fixed when it is laid (its canon's,
    /// turned with the piece, or a fort's saved frame) and changed only
    /// into a jagged end (`L`-`O`); 0 where none is known.
    pub letter: u8,
    /// The tile's variation (the `2` of `J02`): its canon's, or a fort's
    /// saved frame's (cracked `12` and `hard` `20` frames go back to 2 and
    /// 1, as `setBridgeNormal` does); 0 where none is
    /// known. It draws `J12` when cracked, `J20` when hardened.
    pub variant: u8,
}

impl Default for Cell {
    fn default() -> Self {
        Self { ground: Ground::Sky, occupant: None, bridge_hp: 0, hardened: false, farm: false, walker: None, laid: 0, letter: 0, variant: 0 }
    }
}

#[derive(Debug, Clone)]
pub struct Island {
    pub id: u16,
    pub owner: Option<PlayerId>,
    /// Owner from the map; a home island never changes hands.
    pub home_of: Option<PlayerId>,
    /// Bounding box.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// A cell of its ground (a mission island need not fill its box).
    pub anchor: (i32, i32),
}

#[derive(Debug, Clone)]
pub struct Entity {
    pub id: EntityId,
    pub type_name: String,
    pub owner: Option<PlayerId>,
    pub x: i32,
    pub y: i32,
    pub foot_x: i32,
    pub foot_y: i32,
    pub hp: i64,
    /// 0..=1000; buildings do nothing until complete.
    pub built_permille: i64,
    pub cooldown: i64,
    /// 0..8, 0 = north, clockwise.
    pub facing: u8,
    pub energy: i64,
    /// Ticks since spawn, for animation.
    pub age: u32,
    /// A walker's way: the cells still ahead, the next one last.
    pub path: Vec<(i32, i32)>,
    /// How far (position units) it has walked from its cell toward the
    /// next one.
    pub progress: i64,
    /// What it had walked past its last cell, carried into the next step
    /// straight on: the original times a route continuously
    /// (`TimedRoute::setTimes`), not tick by tick.
    pub carry: i64,
    /// What a walker was told to do.
    pub job: Job,
    /// The Storm Power of the crystal in hand (0: none).
    pub cargo: i64,
    /// Ticks a walker stands still (picking up, putting down).
    pub wait: i64,
    /// Ticks it has waited for another walker to make way.
    pub blocked: i64,
    /// Turning so far toward the next eighth (thousandths of a degree).
    pub turn: i64,
    /// A Priest at half health or less: he cannot move, and a force
    /// field keeps him alive, until he heals past half again.
    pub stunned: bool,
    /// A captured Priest: the transport carrying him, or the Altar he is
    /// chained to.
    pub held_by: Option<EntityId>,
    /// The Priest a transport carries.
    pub rider: Option<EntityId>,
    /// Its server record (see [`World::free_records`]).
    pub record: u32,
    /// The records of what goes with it: an Altar's `altar`, which holds
    /// a captive (`DaisType::notifyPostPop`'s caller),
    /// and the runes of its Sacrifice (`buildRune`).
    pub more_records: Vec<u32>,
    /// An Altar's Sacrifice so far, in ticks (0: not begun).
    pub ritual: i64,
    /// An Altar's runes lit (see [`CHANT_CS`]).
    pub runes: i64,
    /// Ticks into the raising of an Altar's next rune: the Priest's
    /// settling at its place, then the raising.
    pub stage: i64,
    /// An Altar's ticks since its last rune lit: the rune bridge's burn
    /// runs on while the Priest walks to his next place, and after the
    /// fifth, the fire.
    pub rune_since: i64,
    /// A Workshop's Knowledge in production, one type a Production Slot
    /// (chosen for good).
    pub work: Vec<String>,
    /// A Workshop's Upgrades so far (at most [`MAX_UPGRADES`]).
    pub upgrades: u8,
    /// The Spell a transport (or the praying Priest) can cast, or the
    /// one an Obelisk holds.
    pub spell: Option<String>,
    /// Ticks left until a cast (or a prayer) takes effect; the caster
    /// stands still meanwhile.
    pub casting: i64,
    /// Paralysed (no moving, shooting or casting) until this tick ...
    pub paralyzed_until: u64,
    /// ... invisible (not targeted, not picked up) until this tick.
    pub hidden_until: u64,
    /// An Aerial Attacker's base, and its fuel in ticks (it refuels at the
    /// base once a minute).
    pub base: Option<EntityId>,
    pub fuel: i64,
    /// What an Aerial Attacker is after.
    pub target: Option<EntityId>,
    /// A shooter's last shot landed or missed, or its target changed, at
    /// this tick plus one (0: never), and what it last shot at (see
    /// [`World::shot_damage`]).
    pub fired: u64,
    pub shot_at: Option<Target>,
    /// A gun's fire animation under way: ticks left until it lets go
    /// (0: none started; see [`fire_animation`]).
    pub windup: i64,
    /// Where a Disc Thrower's disc came to rest after its last throw, in
    /// thousandths of a degree plus one (0: never thrown, at rest at 270).
    pub spin: i64,
    /// A gun's last fire animation, for drawing it (see [`FireAnim`]).
    pub fire_anim: Option<FireAnim>,
    /// An Aerial Attacker's place between cells, its centre in
    /// 1/[`AIR`] position units: it flies straight, not cell by cell.
    pub air: Option<(i64, i64)>,
}

/// A gun's fire animation as it began ([`World::weapons`]): enough for
/// the board to step its frames as the original's animation process
/// does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FireAnim {
    /// The tick it began.
    pub start: u64,
    /// Where it began: the Disc Thrower's disc angle (see [`disc_pose`]),
    /// the Crossbow's orientation (0..20, see [`CROSSBOW_ANGLES`]), the
    /// Sun Cannon's lane (0 north, clockwise; see [`SUN_CANNON_TURN`]).
    pub from: i64,
    /// Ticks spent turning to the target first.
    pub turn: i64,
    /// The way to the target.
    pub dx: i64,
    pub dy: i64,
}

/// Ticks a cast takes, the caster standing still: `requestDrop` marks the transport casting and drops a bomb that goes off
/// once it has waited longer than `bombCountdown` (5.0 s, in
/// `BombType::regularCall`); `selectObject` won't take a casting
/// transport's orders meanwhile.
pub const CAST: i64 = 5 * TICK_HZ;
/// Ticks the Priest prays before he may cast Devastation: `handleRequestPray` starts a once-a-second process that grants the Spell on
/// its 60th call (`PriestType::regularCall`), and ends it if the
/// Priest is sent walking or frozen.
pub const PRAYER: i64 = 60 * TICK_HZ;
/// How long Paralysis and Invisibility last.
pub const SPELL_SPAN: u64 = 30 * TICK_HZ as u64;
/// An Aerial Attacker's fuel: "they need to refuel once every minute".
pub const FUEL: i64 = 60 * TICK_HZ;
/// How long a Dust Devil lasts. The help says "ten seconds, and
/// regenerates from its Devil Maker every twenty seconds"; the code calls
/// it every `WIND_FLYER_ATTACK_TIME`, 0.25 seconds (`RegularProcess`), and ends it on the 80th call (`WindFlyerType::
/// regularCall`): twenty seconds.
pub const DEVIL_LIFE: i64 = 20 * TICK_HZ;
/// The Devil Maker (`WindAviaryProcess`) waits a second
/// once it stands, then spins up for six (state 2: the devil appears at
/// four, frame 13, and is let go past six); it restarts its
/// clock as the devil leaves. When the devil is gone
/// (`WindAviaryType::notifyDependParentDeath`) it is back in
/// state 2 on the same clock: the next comes at once, or six seconds after
/// the last left if that is later.
pub const DEVIL_FIRST: i64 = 7 * TICK_HZ;
pub const DEVIL_SPIN: i64 = 6 * TICK_HZ;
/// The Dust Devil drops no bombs (`WindFlyerProcess::attack` does
/// nothing): every 0.25 seconds it harms up to ten
/// things on the cell under it by its `hpPerSec` times 0.25
/// (`getEffectiveDamageRate`, `takeDamage`), friend or foe alike, all but
/// a Devil Maker of its own player, and cracks the bridge there
/// (`WindFlyerType::regularCall`).
pub const DEVIL_CALL: i64 = TICK_HZ / 4;
/// The Ice Tower "regenerates by itself if destroyed": a Growing Ice
/// Tower (`growingRainBlocker`, made in `BlockerType::notifyPostDestroy`) steps through its 14 frames, one each 40/14 s, and
/// becomes the Ice Tower again at the thirteenth step
/// (`GrowingRainBlockerType::regularCall`; 40.0):
/// after 37.1 seconds.
pub const REGROW: u64 = (13 * 40 * TICK_HZ as u64).div_ceil(14);
/// The Growing Ice Tower's type.
pub const GROWING_ICE_TOWER: &str = "growingRainBlocker";
/// "Enemy shots seldom actually hit" the Cloud Floater: a shot at one
/// misses when a random number below 1000 falls under
/// `chanceToMissCloudFloater`, 800 (`Missile::process`, and `FireAnimProcess::launchMissile`), so
/// one in five hits.
pub const FLOATER_HIT: u64 = 20;
/// A Generator's Meltdown (multiplayer; `bomb.cpp`): a blast of radius 4 around the Battery's centre. A unit
/// within the radius plus half its size takes 100 hit points
/// (`takeDamage(100)`); bridge falls within the radius less
/// half a cell and breaks within half a cell beyond, as under a bomb.
pub const MELTDOWN_REACH: i64 = 4 * UNIT;
pub const MELTDOWN_DAMAGE: i64 = 100 * MILLI;
/// When an Aerial Attack Base makes its attacker. Its process steps the
/// base's frames every 0.2 seconds and makes the attacker
/// when they reach the end. The Whirligig's base (`SunAviaryProcess`) first sways for 31 frames, then runs frames 0x0B to 0x1A: the
/// first Whirligig 9 seconds after the base stands. When the Whirligig is
/// gone (`SunAviaryType::notifyDependParentDeath`) it goes back
/// to frame 0x0B: the next comes 2.8 seconds later.
pub const SUN_FIRST_LAUNCH: i64 = 9 * TICK_HZ;
pub const SUN_RELAUNCH: i64 = 14 * TICK_HZ / 5;
/// What an archer adds to its squared distance (in cells) to anything that
/// is not an Aerial Attacker (`typeflags flyer`, genus 0x100000):
/// `archerGetWeightedSqrDist`, used by
/// `archerSearchForTarget` and `blockerWouldBlock`. Beyond any
/// archer's reach squared, so an archer takes an attacker in reach first.
pub const NOT_FLYER_WEIGHT: i64 = 1000 * UNIT * UNIT;
/// How long a Whirligig home to refuel is held at its base: the base
/// catches it (state 9) with the same sway as before a launch, frames 0x1B
/// to 0x1E and back every 0.2 seconds until it has turned ten times (31
/// steps, `SunAviaryProcess`), then lets it go
/// (state 5).
pub const SUN_CATCH: i64 = 31 * TICK_HZ / 5;
/// The Man o' War's base (`RainAviaryProcess`) runs frames 0
/// to 12: 2.2 seconds. When the Man o' War is gone
/// (`RainAviaryType::notifyDependParentDeath`) it first waits
/// `fastRandomInt(10000, 15000) / 1000` seconds, 10 to 14 whole seconds.
pub const RAIN_LAUNCH: i64 = 11 * TICK_HZ / 5;
/// "Nothing can ever be targeted by more than three Aerial Attackers at
/// once."
pub const MAX_ATTACKERS: usize = 3;
/// Storm Power a Sacrifice brings instead of Knowledge (`FinishedDemo`:
/// "You will receive 5,000 for this Sacrifice").
pub const SACRIFICE_POWER: i64 = 5000;
/// The highest Rank (`getMaxRank`): the `icon` type's
/// major ranks (its 14 `C` frames) times its minor ranks (10 `B` frames),
/// less one. (`help.english` shows only the first fourteen.)
pub const MAX_RANK: u8 = 139;
/// The order of the themes in the `SacrificeMenu`.
/// The original's theme numbers (`themeNames`): Wind,
/// Rain, Thunder, Sun.
pub fn theme_order(t: Option<Theme>) -> u8 {
    match t {
        Some(Theme::Wind) => 0,
        Some(Theme::Rain) => 1,
        Some(Theme::Thunder) => 2,
        Some(Theme::Sun) => 3,
        None => 4,
    }
}
/// The Altar's highest level ("Altar at Max Level", `SacrificeMenu`).
pub const MAX_ALTAR: u8 = 3;
/// A Reward choice: upgrade the Altar the Sacrifice was made on ...
pub const REWARD_ALTAR: &str = "+altar";
/// ... or, once every Knowledge is known, advance to the next Rank.
pub const REWARD_RANK: &str = "+rank";
/// Damage after Ranks (`adjustDamageForRank`, from
/// `takeDamage`): a shooter whose owner stands d Ranks above the unit's
/// owner does (d + 8) / 8 of it, one d Ranks below 8 / (d + 8). So four
/// Ranks up a unit deals half as much again and takes two thirds,
/// "killing enemy units two to one" (`help.english`).
pub fn rank_damage(damage: i64, a: u8, b: u8) -> i64 {
    let (a, b) = (a as i64, b as i64);
    if b < a {
        damage * (a - b + 8) / 8
    } else if b > a {
        damage * 8 / (b - a + 8)
    } else {
        damage
    }
}
/// The Spell a prayer brings (`help.english`: Devastation for 100).
pub const PRAYER_SPELL: &str = "bombSpecialOne";

/// Production Slots of a Level I Workshop; each Upgrade adds one.
pub const SLOTS: usize = 2;
/// "You may only Upgrade each Workshop twice."
pub const MAX_UPGRADES: u8 = 2;

/// Ticks a walker spends taking or handing over a crystal: none. The
/// original's carrier does it where its path ends and sets off on the
/// next leg at once (`CarrierType::notifyEndOfPath`:
/// `createContents`, then `goToHome` / `goToGeyser`, which start a path
/// process straight away).
pub const DWELL: i64 = 0;
/// The runes of a Sacrifice. At each rune's place the Altar's Priest
/// takes his chanting position, for these hundredths of a second
/// (`chantTimes`, timed from
/// `DaisType::notifyPriestArrived`), then chants while the
/// rune is raised (`buildRune`: a `rune` built over
/// `getCountdown` seconds), and it lights
/// (`notifyRuneBuilt`). The first four burn a rune bridge
/// of the Altar and send him on to the next place; the fifth starts the
/// Sacrifice's fire.
pub const CHANT_CS: [i64; 5] = [196, 225, 188, 222, 241];
pub const RUNES: i64 = 5;
/// `getCountdown`: a rune's raising takes 10 seconds in a single-player
/// battle, and in multiplayer 25 while the captive's player is logged in
/// (bit 0 of his player flags, `isLoggedIn`), else 7.
pub const RUNE_SECONDS: i64 = 10;
pub const RUNE_SECONDS_ONLINE: i64 = 25;
pub const RUNE_SECONDS_OFFLINE: i64 = 7;
/// The fire: the Altar's `L` frames, 74 of them, one each 0.12 s
/// (`AltarType::startSacrifice`, and its `regularCall`); at the last the captive is gone.
pub const FIRE_CS: i64 = 74 * 12;

/// Ticks the Priest takes to settle at rune `k`'s place (0 to 4).
pub fn chant_ticks(k: i64) -> i64 {
    (CHANT_CS[k.clamp(0, RUNES - 1) as usize] * TICK_HZ + 99) / 100
}

/// Ticks the Sacrifice's fire burns.
pub fn fire_ticks() -> i64 {
    (FIRE_CS * TICK_HZ + 99) / 100
}

/// Where the Altar's Priest chants for each rune, from the Altar's
/// top-left cell (7 by 7): `marchPriest` walks him to
/// `getWalkPos`, the dais's far corner moved by the pixel
/// offsets of its frame for that rune (P03, P14, P25, P36, P47:
/// `daisLevelToBaseFrame` and `daisBridgesMissingToOffset`)
/// and of the rune's own frame (each `_shapes.shp` frame's 36-byte
/// prefix ends with them), at 16 by 11 pixels a cell; he chants on
/// arriving (`notifyPriestArrived`). All five are on the
/// Altar's ring.
pub const CHANT_CELLS: [(i32, i32); 5] = [(0, 1), (0, 6), (6, 6), (6, 2), (4, 0)];

/// How many runes stand on an Altar: those lit, and the one being
/// raised.
pub fn runes_shown(altar: &Entity) -> i64 {
    (altar.runes + (altar.runes < RUNES && altar.stage >= chant_ticks(altar.runes)) as i64).min(RUNES)
}
/// A bridge piece's strength level (0 to 7, bits 3-6 of its record's
/// value word) is kept as its cell's hit points (milli), a level apiece:
/// a fresh piece stands at level 7 ...
pub const BRIDGE_LEVEL: i32 = 42_857;
pub const FRESH_BRIDGE: i32 = 7 * BRIDGE_LEVEL;
/// ... and below level 5 it is cracked (`adjust`, turns it to
/// the cracked art there): careful walkers step off it and
/// keep away.
pub const CRACKED: i32 = 5 * BRIDGE_LEVEL;
/// A tile that cracks goes to level 4, `brCRACK - 1` (`setBridgeCracked`, brCRACK = 5): a cracked piece laid, a Sail Skater
/// passing, a unit exploding beside it, a jagged end.
pub const CRACK: i32 = CRACKED - BRIDGE_LEVEL;
/// The bridge scan's period (ten seconds).
pub const BRIDGE_SCAN: u64 = 10 * TICK_HZ as u64;
/// The server records, 6000 to 13999 (`BaseSquid::allocate` and `free`; 4000 to 11999 in the demo): handed out from a queue, ascending at first,
/// a freed one joining its back. The bridge scan's cursor runs over
/// them (from 6000 to 14000).
pub const RECORD_LO: u32 = 6000;
pub const RECORD_HI: u32 = 14000;
/// A bridge fragment of fewer cells than this, its ground graph's size, falls at the next scan.
pub const BRIDGE_GRAPH_MIN: usize = 5;

/// The state of one neighbour walk of the bridge scan.
struct BridgeWalk {
    /// The cells to lower (`ns_bridge_scan_chain`).
    chain: Vec<(i32, i32)>,
    /// The walk reached an end (`ns_bridge_scan_found`).
    found: bool,
    /// A neighbour of the start has at most two pieces around it.
    near_end: bool,
    /// The cells walked through to here.
    path: Vec<(i32, i32)>,
}
/// A Priest's healing (`help.english`: "constantly regenerating Hit
/// Points, so be sure to keep up a steady barrage or he may regenerate
/// himself enough to flee"): a sixth of his type's Hit Points, every
/// that sixth times 50 over his own Hit Points seconds (8 seconds for
/// the Priest's 100); `PriestType::notifyPostPop`,
/// starts the process and its `regularCall`, heals.
pub const HEAL_PARTS: i64 = 6;
pub const HEAL_SECONDS_PER_HP: i64 = 50;

/// A walker's errand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Job {
    #[default]
    Idle,
    /// Walk to a cell.
    Go(i32, i32),
    /// Carry Storm Crystals from a geyser to the Temple until it is
    /// empty, then from the next nearest geyser.
    Harvest(EntityId),
    /// Pick up a Storm Crystal lying about and bring it home.
    Fetch(EntityId),
    /// Take the crystal in hand to the Temple.
    Deliver,
    /// Pick up an immobilized enemy Priest ...
    Capture(EntityId),
    /// ... and carry him to an own Altar's platform, where he is
    /// chained: the Altar ordered to, or (sent off by itself after the
    /// capture) the nearest free one.
    Imprison(Option<EntityId>),
    /// The Priest stands by an Altar (and sacrifices its captive).
    Attend(EntityId),
    /// The Priest raises a Temple or an Altar, standing by it.
    Construct(EntityId),
    /// A transport reads an Obelisk and learns its Spell.
    Read(EntityId),
}

/// Cells a step away, 0 = north, clockwise.
const STEPS: [(i32, i32); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];

/// Length of a step between neighbouring cells, in position units.
/// Fractions of a position unit an Aerial Attacker's place is kept in.
pub const AIR: i64 = 256;

/// The top-left cell of a footprint whose centre is at `c`.
fn cell_under(c: (i64, i64), foot_x: i32, foot_y: i32) -> (i32, i32) {
    (
        (c.0 - foot_x as i64 * UNIT / 2 + UNIT / 2).div_euclid(UNIT) as i32,
        (c.1 - foot_y as i64 * UNIT / 2 + UNIT / 2).div_euclid(UNIT) as i32,
    )
}

fn step_len(dx: i64, dy: i64) -> i64 {
    if dx != 0 && dy != 0 {
        UNIT * 181 / 128
    } else {
        UNIT
    }
}

impl Entity {
    /// Walking between two cells.
    pub fn moving(&self) -> bool {
        !self.path.is_empty()
    }
    /// Drops the rest of the way but the step under way (the path runs
    /// from the destination, first, to the next cell, last), so a new
    /// errand starts from the next cell; not yet stepping, from here.
    pub fn finish_step(&mut self) {
        let next = if self.progress > 0 { self.path.pop() } else { None };
        self.path.clear();
        self.path.extend(next);
    }
    /// The sub-cell offset of a walker on its way to the next cell, in
    /// position units.
    pub fn offset(&self) -> (i64, i64) {
        if let Some((ax, ay)) = self.fine() {
            let (cx, cy) = self.center();
            return (ax - cx, ay - cy);
        }
        match self.path.last() {
            Some(&(nx, ny)) => {
                let (dx, dy) = ((nx - self.x) as i64, (ny - self.y) as i64);
                let len = step_len(dx, dy);
                (dx * UNIT * self.progress / len, dy * UNIT * self.progress / len)
            }
            None => (0, 0),
        }
    }
    pub fn complete(&self) -> bool {
        self.built_permille >= 1000
    }
    /// An Aerial Attacker's exact centre in position units, while it is
    /// over its cell.
    pub fn fine(&self) -> Option<(i64, i64)> {
        self.air.map(|(x, y)| (x.div_euclid(AIR), y.div_euclid(AIR))).filter(|&a| cell_under(a, self.foot_x, self.foot_y) == (self.x, self.y))
    }
    /// Centre in position units.
    pub fn center(&self) -> (i64, i64) {
        (
            self.x as i64 * UNIT + self.foot_x as i64 * UNIT / 2,
            self.y as i64 * UNIT + self.foot_y as i64 * UNIT / 2,
        )
    }
    pub fn rect(&self) -> (i64, i64, i64, i64) {
        let (x0, y0) = (self.x as i64 * UNIT, self.y as i64 * UNIT);
        (x0, y0, x0 + self.foot_x as i64 * UNIT, y0 + self.foot_y as i64 * UNIT)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Entity(EntityId),
    BridgeCell(i32, i32),
}

#[derive(Debug, Clone)]
pub struct Projectile {
    pub owner: PlayerId,
    pub kind: String,
    pub x: i64,
    pub y: i64,
    pub tx: i64,
    pub ty: i64,
    pub target: Target,
    pub damage: i64,
    pub age: u32,
    /// Dropped by an Aerial Attacker.
    pub air: bool,
    /// A splinter of an Ice Cannon shot (it splinters no further).
    pub split: bool,
    /// The unit that fired it.
    pub by: Option<EntityId>,
}

#[derive(Debug, Clone)]
pub struct Player {
    pub id: PlayerId,
    pub name: String,
    pub color: String,
    pub team: u8,
    /// Players this one counts as allies (bit `id`, own bit included).
    /// Its guns hold fire on them; an alliance is complete when both sides
    /// have the other's bit.
    pub allies: u32,
    pub storm_power: i64,
    pub alive: bool,
    pub ai: Option<AiState>,
    /// The bar's piece slots (indices into [`PIECES`]); a piece keeps its
    /// slot until it is placed, and new ones fill the first empty slot.
    pub pieces: [Option<u8>; MAX_PIECES],
    /// Pieces dealt so far (the bar's `oneByOneCycle`).
    pub deals: u32,
    /// Tick from which each slot's piece is solid; until then it is
    /// cracked, and so is the bridge it lays.
    pub ripe_tick: [u64; MAX_PIECES],
    /// Tick at which the next bridge piece forms, while there is room.
    pub piece_ready_tick: u64,
    /// Production Window items not tied to a Workshop: the mission's
    /// `myProd` and Knowledge won by Sacrifice. Like the Workshops' items,
    /// they stay in the window however often they are laid down.
    pub stock: Vec<String>,
    /// Finished Temples and Generators (Energy sources) ...
    pub energy_supply: i64,
    /// ... and builds standing still for want of Energy.
    pub energy_demand: i64,
    /// Lowercase type names this player may build; empty means everything.
    pub tech: Vec<String>,
    /// The mission's `techAllowed`: the only types this player may build
    /// or raise at all, lowercase; empty means no limit.
    pub allowed: Vec<String>,
    pub home_island: u16,
    /// This player offers a draw.
    pub draw: bool,
    /// Lowercase type -> the tick its image in the bar lights up again
    /// after one was laid down (`Unit Rate`).
    pub refresh: BTreeMap<String, u64>,
    /// Sacrifices in multiplayer play not yet rewarded (Knowledge, or
    /// Storm Power: `SacrificeMenu`).
    pub rewards: u8,
    /// The Altar the last such Sacrifice was made on: its level bounds
    /// the Knowledge it gives, and a gift of Knowledge consumes it.
    pub gift_altar: Option<EntityId>,
    /// The level of this player's Altar, kept between battles (1 to 3).
    pub altar_level: u8,
    /// The player's Rank (`NewRank`), kept between battles: each one
    /// above an enemy's makes his units' shots hit that enemy harder.
    pub rank: u8,
    /// The Knowledge a new Rank starts over with (lowercase).
    pub basics: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct AiState {
    /// The original's `Brain`, its state from frame to frame.
    pub brain: crate::brain::Brain,
    /// The mission's `AiParameters` for this player.
    pub params: ns_formats::mission::AiParams,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandKind {
    /// Lay an item of the Production Window down with its top-left at
    /// (x, y): its Storm Power is paid now, and it is built on the spot
    /// while Energy reaches it.
    /// `facing` aims a unit laid aimed (0 north, 2 east, 4 south, 6 west).
    Build { type_name: String, x: i32, y: i32, facing: u8 },
    /// Lay the bridge piece in bar slot `slot`.
    Bridge { slot: u8, x: i32, y: i32, rotation: u8 },
    /// Put Knowledge into production in the first own Workshop with a
    /// free Production Slot of its alignment.
    Produce { type_name: String },
    Sell { entity: EntityId },
    Surrender,
    /// A chat line (`chatgump.cpp`). `to` is a mask of recipient players
    /// (bit `id`); 0 means everyone. It changes nothing in the world.
    Chat { to: u32, text: String },
    /// Request (`on`) or break an alliance (`RequestAlliance`,
    /// `BreakAlliance`).
    Ally { with: PlayerId, on: bool },
    /// Give Storm Power to another player (`SendBucks`, "Send 1000").
    Send { to: PlayerId, amount: i64 },
    /// Offer (`on`) or withdraw a draw ("Declare a Draw"). The battle ends
    /// without a victor once every surviving player has offered one.
    Draw { on: bool },
    /// The tutorials' geysers: a few on islets of their own around every
    /// player's home (`Bridge the Gap` step C).
    Geysers,
    /// Send a walker to a cell: onto a geyser it harvests it, onto a
    /// Storm Crystal it fetches it, onto the Temple it delivers.
    Order { entity: EntityId, x: i32, y: i32 },
    /// A walker puts its crystal down beside it ("Drop Storm Crystal").
    Drop { entity: EntityId },
    /// A transport lets the Priest it carries go; he is healed.
    Release { entity: EntityId },
    /// The Priest walks off to raise a Temple or an Altar there (paid
    /// now).
    Raise { type_name: String, x: i32, y: i32 },
    /// Fill a Production Slot of a Workshop ("Put Knowledge Into
    /// Production").
    Slot { workshop: EntityId, type_name: String },
    /// Upgrade a Workshop: one more Production Slot, for its cost.
    Upgrade { workshop: EntityId },
    /// A transport (or the Priest) casts its Spell where it stands.
    Cast { entity: EntityId },
    /// The Priest prays for the Devastation Spell (multiplayer only).
    Pray { entity: EntityId },
    /// "Cause it to Meltdown to lightly damage all units nearby and break
    /// through bridges. (Multiplayer Only)": a Generator.
    Meltdown { entity: EntityId },
    /// The reward of a Sacrifice: Knowledge of `tech`, or (empty) Storm
    /// Power.
    Reward { tech: String },
}

/// Largest chat line (`length < 127` in `chatgump.cpp`).
pub const MAX_CHAT: usize = 126;
/// The amount of the Players menu's "Send 1000".
pub const GIFT: i64 = 1000;
/// `winner` of a battle that ended in a draw.
pub const DRAW: u8 = u8::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub player: PlayerId,
    pub kind: CommandKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Built { id: EntityId, type_name: String },
    Placed { id: EntityId, type_name: String, player: PlayerId },
    /// Knowledge put into production: it is in the Production Window.
    Produced { player: PlayerId, type_name: String },
    Upgraded { id: EntityId },
    /// A transport read an Obelisk (or the Priest's prayer was heard).
    SpellLearned { id: EntityId, spell: String },
    /// A Spell went off around (x, y), in position units.
    SpellCast { id: EntityId, spell: String, x: i64, y: i64 },
    PieceFormed { player: PlayerId },
    BridgePlaced { player: PlayerId, cells: Vec<(i32, i32)> },
    Fired { from: EntityId, kind: String },
    Hit { x: i64, y: i64, kind: String },
    Destroyed { id: EntityId, type_name: String, owner: Option<PlayerId>, x: i32, y: i32 },
    BridgeFell { x: i32, y: i32 },
    IslandClaimed { island: u16, player: PlayerId },
    Defeated { player: PlayerId },
    /// A walker took a Storm Crystal (from a geyser or the ground).
    CrystalTaken { id: EntityId },
    /// A Storm Crystal reached the Temple.
    CrystalDelivered { player: PlayerId, amount: i64 },
    /// A walker put its crystal down.
    CrystalDropped { id: EntityId },
    /// A Priest fell to half health and is immobilized.
    Stunned { id: EntityId },
    /// A transport picked up an immobilized Priest.
    Captured { priest: EntityId, by: EntityId },
    /// The captive is chained in an Altar's Sacrificial Circle.
    Chained { priest: EntityId, altar: EntityId },
    /// A rune of the sacrifice lit (1..=5).
    Rune { altar: EntityId, n: u8 },
    /// The sacrifice is complete: `player` is out.
    Sacrificed { player: PlayerId, by: PlayerId },
    /// A captive Priest is free again.
    Freed { priest: EntityId },
    Victory { team: u8 },
    Rejected { player: PlayerId, reason: String },
    Chat { from: PlayerId, to: u32, text: String },
    /// `from` now counts `to` as an ally; the alliance is one-way until
    /// `to` answers.
    AllianceRequested { from: PlayerId, to: PlayerId },
    AllianceComplete { a: PlayerId, b: PlayerId },
    AllianceBroken { a: PlayerId, b: PlayerId },
    Gift { from: PlayerId, to: PlayerId, amount: i64 },
    /// "%s wishes to declare a Draw".
    DrawOffered { from: PlayerId },
    DrawWithdrawn { from: PlayerId },
    /// Every surviving player agreed: the battle is over, nobody won.
    Draw,
}

#[derive(Clone)]
pub struct World {
    pub rules: Arc<Rules>,
    pub tick: u64,
    pub width: i32,
    pub height: i32,
    pub cells: Vec<Cell>,
    pub islands: Vec<Island>,
    pub entities: BTreeMap<EntityId, Entity>,
    pub projectiles: Vec<Projectile>,
    pub players: Vec<Player>,
    pub rng: Rng,
    pub next_id: EntityId,
    /// Bridge cells laid so far.
    pub laid: u32,
    /// The server records free, in the order they are handed out (see
    /// [`RECORD_LO`]). Island cells, units and buildings, bridge tiles and
    /// a weapon's `noIsland` ground take one each. Missiles, explosions
    /// and crystals lying about are each client's own records, below the
    /// server's (`BaseSquid::create` flag 2).
    pub free_records: VecDeque<u32>,
    pub winner: Option<u8>,
    /// Players that won (bit `id`), set together with `winner`.
    pub victors: u32,
    /// Ice Towers to stand up again: (tick, type, owner, x, y).
    pub regrow: Vec<(u64, String, PlayerId, i32, i32)>,
    /// Explosions due to strike: (tick, cell x0, y0, x1, y1, damage
    /// milli, by). A unit's blast lands a tick after it dies, so chain
    /// reactions ripple outwards.
    pub blasts: Vec<(u64, i32, i32, i32, i32, i64, Option<PlayerId>)>,
    /// The battle ended in a draw (`winner` is [`DRAW`], `victors` 0).
    pub drawn: bool,
    pub events: Vec<Event>,
    territory_dirty: bool,
    /// The surface graph (islands and bridge tiles joined by their
    /// letters): a component number for each cell (0 for none), and for
    /// each component the players whose home island is in it (bit `id`).
    /// Kept with the territory; derived, so not hashed.
    graph: Vec<u32>,
    graph_homes: Vec<u32>,
    /// The battle options (`globalBattleOptions`): bridge piece slots in
    /// the bar (`Bridge Slots`, at most [`MAX_PIECES`]) ...
    pub piece_slots: usize,
    /// ... the share of a destroyed enemy unit's cost its destroyer gets,
    /// in percent (`Kill Reward`) ...
    pub kill_reward: i64,
    /// ... whether a complete alliance may be broken (`Breakable
    /// Alliances`) ...
    pub breakable_alliances: bool,
    /// ... ticks a type stays dimmed after one is laid down (`Unit Rate`:
    /// 30, 15 (the default) or 8 seconds; 0: none) ...
    pub unit_refresh: i64,
    /// ... the Storm Power each geyser gives before it runs dry (`Storm
    /// Power per Geyser`; 0: endless) ...
    pub geyser_yield: i64,
    /// ... how far a generator's energy reaches, in cells (`Generator
    /// Range`: 14, 22 or 30; 0: everywhere) ...
    pub generator_range: i64,
    /// ... and the lowercase types no one may build (`Excluded Units`).
    pub excluded: Vec<String>,
    /// Storm Power paid out so far, by geyser.
    pub geyser_paid: BTreeMap<EntityId, i64>,
    /// New geysers keep appearing (`moreGeysers`).
    pub more_geysers: bool,
    /// Multiplayer play rather than a campaign mission: Obelisks rise with
    /// the geysers, the Priest may raise Outposts and Pray.
    pub multiplayer: bool,
    /// Shots at computer players' buildings since their last look: the
    /// building's owner and the unit that fired (`brainReportDamage`).
    pub ai_reports: Vec<(PlayerId, EntityId)>,
    /// Storm Power fallen to the Furies below: what destroyed units were
    /// worth less their destroyers' Kill Reward (adding to
    /// the pool). Each new geyser takes a geyser's worth out of it.
    pub fury: i64,
    /// The Nimbians about (see [`crate::dudes`]), their next number, and
    /// their own random stream; scenery, so left out of the checksum.
    pub dudes: Vec<crate::dudes::Dude>,
    pub dude_next: u32,
    pub(crate) dude_rng: Rng,
}

pub(crate) const DIRS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

impl World {
    pub fn new(rules: Arc<Rules>, width: i32, height: i32, seed: u64) -> Self {
        Self {
            rules,
            tick: 0,
            width,
            height,
            cells: vec![Cell::default(); (width * height) as usize],
            islands: Vec::new(),
            entities: BTreeMap::new(),
            projectiles: Vec::new(),
            players: Vec::new(),
            rng: Rng::new(seed),
            next_id: 1,
            laid: 0,
            free_records: (RECORD_LO..RECORD_HI).collect(),
            winner: None,
            victors: 0,
            regrow: Vec::new(),
            blasts: Vec::new(),
            drawn: false,
            events: Vec::new(),
            territory_dirty: true,
            graph: Vec::new(),
            graph_homes: vec![0],
            piece_slots: MAX_PIECES,
            kill_reward: 0,
            breakable_alliances: true,
            unit_refresh: 15 * TICK_HZ,
            geyser_yield: 0,
            generator_range: 0,
            excluded: Vec::new(),
            geyser_paid: BTreeMap::new(),
            more_geysers: false,
            multiplayer: false,
            ai_reports: Vec::new(),
            fury: 0,
            dudes: Vec::new(),
            dude_next: 1,
            dude_rng: Self::dude_rng_for(seed),
        }
    }

    /// The type is one of the battle's Excluded Units.
    pub fn is_excluded(&self, type_name: &str) -> bool {
        self.excluded.iter().any(|e| e.eq_ignore_ascii_case(type_name))
    }

    /// Ticks until `player` may make `type_name` again (`Unit Rate`).
    pub fn refresh_left(&self, player: PlayerId, type_name: &str) -> u64 {
        self.player(player)
            .and_then(|p| p.refresh.get(&type_name.to_ascii_lowercase()))
            .map_or(0, |&t| t.saturating_sub(self.tick))
    }

    /// Forces a territory/connectivity pass on the next tick (after direct
    /// edits to `cells`, e.g. by editors or tests).
    pub fn mark_territory_dirty(&mut self) {
        self.territory_dirty = true;
    }

    pub fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height
    }

    pub fn cell(&self, x: i32, y: i32) -> Option<&Cell> {
        self.in_bounds(x, y).then(|| &self.cells[(y * self.width + x) as usize])
    }

    pub(crate) fn cell_mut(&mut self, x: i32, y: i32) -> &mut Cell {
        &mut self.cells[(y * self.width + x) as usize]
    }

    /// Player who controls the ground of a cell.
    pub fn cell_owner(&self, x: i32, y: i32) -> Option<PlayerId> {
        match self.cell(x, y)?.ground {
            Ground::Sky => None,
            Ground::Island(i) => self.islands.get(i as usize).and_then(|is| is.owner),
            Ground::Bridge(p) | Ground::Platform(p) => Some(p),
        }
    }

    /// Whether `player` may build on (x, y): his territory, or his own
    /// home island when an enemy bridged onto it while it had no Temple.
    pub fn ground_of(&self, player: PlayerId, x: i32, y: i32) -> bool {
        self.cell_owner(x, y) == Some(player)
            || matches!(self.cell(x, y).map(|c| c.ground), Some(Ground::Island(i)) if self.islands.get(i as usize).is_some_and(|is| is.home_of == Some(player)))
    }

    /// Ground `player` may build on: his own, or under `superAlly` an
    /// ally's who has allied with him (`isLegalDrop`).
    pub fn ground_for(&self, player: PlayerId, x: i32, y: i32) -> bool {
        self.ground_of(player, x, y) || self.players.iter().any(|p| p.id != player && self.shares_with(p.id, player) && self.ground_of(p.id, x, y))
    }

    /// What `owner` has `player` may use as his own (Energy, ground):
    /// his own, or under `superAlly` an ally's who has allied with him
    /// (`allyMatrix[owner][player]`).
    pub fn shares_with(&self, owner: PlayerId, player: PlayerId) -> bool {
        owner == player || (self.rules.super_ally && self.counts_as_ally(owner, player))
    }

    pub fn player(&self, id: PlayerId) -> Option<&Player> {
        self.players.iter().find(|p| p.id == id)
    }

    fn player_mut(&mut self, id: PlayerId) -> Option<&mut Player> {
        self.players.iter_mut().find(|p| p.id == id)
    }

    /// The bridge piece in `slot` of the player's bar.
    pub fn piece(&self, player: PlayerId, slot: usize) -> Option<&'static BridgePiece> {
        let idx = (*self.player(player)?.pieces.get(slot)?)?;
        Some(&PIECES[idx as usize % PIECES.len()])
    }

    /// The player's piece slots.
    pub fn pieces(&self, player: PlayerId) -> &[Option<u8>] {
        self.player(player).map(|p| p.pieces.as_slice()).unwrap_or(&[])
    }

    // ------------------------------------------------------------------
    // Map construction
    // ------------------------------------------------------------------

    pub fn add_island(&mut self, x: i32, y: i32, w: i32, h: i32, home_of: Option<PlayerId>) -> u16 {
        let id = self.islands.len() as u16;
        self.islands.push(Island { id, owner: home_of, home_of, x, y, w, h, anchor: (x, y) });
        for cy in y..y + h {
            for cx in x..x + w {
                if self.in_bounds(cx, cy) {
                    self.cell_mut(cx, cy).ground = Ground::Island(id);
                    self.take_record();
                }
            }
        }
        self.territory_dirty = true;
        id
    }

    /// An island of any shape: the cells given (inside the board).
    pub fn add_island_cells(&mut self, cells: &[(i32, i32)], home_of: Option<PlayerId>) -> u16 {
        let id = self.islands.len() as u16;
        let cells: Vec<(i32, i32)> = cells.iter().copied().filter(|&(x, y)| self.in_bounds(x, y)).collect();
        let (x0, y0) = cells.iter().fold((i32::MAX, i32::MAX), |(a, b), &(x, y)| (a.min(x), b.min(y)));
        let (x1, y1) = cells.iter().fold((i32::MIN, i32::MIN), |(a, b), &(x, y)| (a.max(x), b.max(y)));
        let anchor = cells.first().copied().unwrap_or((0, 0));
        let (x, y) = if cells.is_empty() { (0, 0) } else { (x0, y0) };
        let (w, h) = if cells.is_empty() { (0, 0) } else { (x1 - x0 + 1, y1 - y0 + 1) };
        self.islands.push(Island { id, owner: home_of, home_of, x, y, w, h, anchor });
        for &(cx, cy) in &cells {
            self.cell_mut(cx, cy).ground = Ground::Island(id);
            self.take_record();
        }
        self.territory_dirty = true;
        id
    }

    /// A finished bridge cell of `owner` (a mission's own bridges).
    pub fn lay_bridge_cell(&mut self, x: i32, y: i32, owner: PlayerId) {
        self.lay_bridge_frame(x, y, owner, None);
    }

    /// A mission's bridge cell as its fort saved it: `frame` is the line of
    /// `bridge.type`, which gives the tile's letter, and whether it is
    /// cracked or hardened (`hard`).
    pub fn lay_bridge_frame(&mut self, x: i32, y: i32, owner: PlayerId, frame: Option<u8>) {
        if self.in_bounds(x, y) && self.cell(x, y).is_some_and(|c| c.ground == Ground::Sky) {
            let r = self.rules.get("bridge");
            let letter = frame.and_then(|f| r.and_then(|r| r.sides.get(f as usize))).copied().unwrap_or(0);
            let state = frame.and_then(|f| r.and_then(|r| r.frame_states.get(f as usize))).copied().unwrap_or(0);
            let number = frame.and_then(|f| r.and_then(|r| r.frame_numbers.get(f as usize))).copied().unwrap_or(0);
            self.laid += 1;
            let laid = self.take_record();
            let c = self.cell_mut(x, y);
            c.ground = Ground::Bridge(owner);
            c.bridge_hp = if state == 1 { CRACK } else { FRESH_BRIDGE };
            c.hardened = state == 2;
            c.laid = laid;
            c.letter = if (b'A'..=b'O').contains(&letter) { letter } else { 0 };
            c.variant = if number >= 20 { 1 } else { number % 10 };
            self.territory_dirty = true;
        }
    }

    /// A computer player (the original's `Brain`).
    pub fn computer(&self, id: PlayerId) -> bool {
        self.player(id).is_some_and(|p| p.ai.is_some())
    }

    /// Gives computer player `id` the mission's `AiParameters`.
    pub fn set_ai_params(&mut self, id: PlayerId, params: &ns_formats::mission::AiParams) {
        if let Some(ai) = self.players.iter_mut().find(|p| p.id == id).and_then(|p| p.ai.as_mut()) {
            ai.params = params.clone();
        }
    }

    pub fn add_player(&mut self, name: &str, color: &str, team: u8, storm_power: i64, ai: bool) -> PlayerId {
        let id = self.players.len() as PlayerId + 1;
        // Players on one team start allied (missions' `aiNAllyList`).
        let mut allies = bit(id);
        for p in self.players.iter_mut().filter(|p| p.team == team) {
            p.allies |= bit(id);
            allies |= bit(p.id);
        }
        self.players.push(Player {
            id,
            name: name.into(),
            color: color.into(),
            team,
            allies,
            storm_power,
            alive: true,
            ai: ai.then(|| {
                let params = ns_formats::mission::AiParams::default();
                AiState { brain: crate::brain::Brain::new(id as u64), params }
            }),
            pieces: [None; MAX_PIECES],
            deals: 0,
            ripe_tick: [0; MAX_PIECES],
            piece_ready_tick: self.rules.bridge_cooldown as u64,
            stock: Vec::new(),
            energy_supply: 0,
            draw: false,
            energy_demand: 0,
            tech: Vec::new(),
            allowed: Vec::new(),
            home_island: u16::MAX,
            refresh: BTreeMap::new(),
            rewards: 0,
            gift_altar: None,
            altar_level: 1,
            rank: 0,
            basics: Vec::new(),
        });
        let i = self.players.len() - 1;
        self.deal_piece(i);
        self.deal_piece(i);
        id
    }

    /// Deals a piece into the first empty slot of player `i`'s bar: a canon
    /// drawn by weight, except that every fifth deal is the single cell
    /// while none is held (`StuffGump::idle`).
    fn deal_piece(&mut self, i: usize) {
        let mut piece = random_canon(self.rng.below(10_000));
        let n = self.piece_slots.min(MAX_PIECES);
        let tick = self.tick;
        let p = &mut self.players[i];
        let Some(slot) = p.pieces[..n].iter().position(Option::is_none) else { return };
        if p.deals % 5 == 0 && !p.pieces.contains(&Some(SINGLE)) {
            piece = SINGLE;
        }
        p.deals += 1;
        p.pieces[slot] = Some(piece);
        p.ripe_tick[slot] = tick + RIPEN;
    }

    /// Geysers in the sky around each player's home, every one on a
    /// neutral islet a bridge away (with the nugget
    /// placer): three for players 1-3, four for the others, at random
    /// points of the home's area, 100 tries each. The original's area is
    /// the territory's 16-cell chunks widened by 4 cells (`Player::bounds`); the island fills only part of its chunks, so here the
    /// island's box is widened by 8.
    pub fn scatter_geysers(&mut self) {
        let Some(g) = self.rules.get("geyser").cloned() else { return };
        let homes: Vec<(PlayerId, u16)> =
            self.players.iter().filter(|p| p.alive && p.home_island != u16::MAX).map(|p| (p.id, p.home_island)).collect();
        for (id, home) in homes {
            let Some(isl) = self.islands.get(home as usize).cloned() else { continue };
            let n = if id <= 3 { 3 } else { 4 };
            let (x0, y0) = (isl.x - 8, isl.y - 8);
            let (x1, y1) = ((isl.x + isl.w + 8 - g.foot_x).max(x0), (isl.y + isl.h + 8 - g.foot_y).max(y0));
            for _ in 0..n {
                self.place_geyser(x0, y0, x1, y1);
            }
        }
    }

    /// A geyser on an islet of its own at a random point (its top-left in
    /// x0..=x1, y0..=y1) with sky all round, so that it must be bridged
    /// to; 100 tries, as the nugget placer makes.
    pub(crate) fn place_geyser(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
        self.place_geyser_apart(x0, y0, x1, y1, 2)
    }

    /// A geyser on a new islet with its top-left at (x, y), if its whole
    /// footprint is open sky (the nugget placer).
    pub(crate) fn place_geyser_at(&mut self, x: i32, y: i32) -> bool {
        let Some(g) = self.rules.get("geyser").cloned() else { return false };
        let clear = (y..y + g.foot_y).all(|cy| (x..x + g.foot_x).all(|cx| self.cell(cx, cy).is_some_and(|c| c.ground == Ground::Sky && c.occupant.is_none())));
        if clear {
            let cells: Vec<(i32, i32)> = (y..y + g.foot_y).flat_map(|cy| (x..x + g.foot_x).map(move |cx| (cx, cy))).collect();
            self.add_island_cells(&cells, None);
            self.spawn(&g.name, None, x, y);
        }
        clear
    }

    /// A geyser with its top-left at (x, y) on ground already there, if its
    /// whole footprint is free island ground: no building, bridge or farm
    /// (the nugget placer's "ground" kind, whose geyser then
    /// needs no islet).
    pub(crate) fn place_geyser_on_ground(&mut self, x: i32, y: i32) -> bool {
        let Some(g) = self.rules.get("geyser").cloned() else { return false };
        let clear = (y..y + g.foot_y).all(|cy| (x..x + g.foot_x).all(|cx| self.cell(cx, cy).is_some_and(|c| matches!(c.ground, Ground::Island(_)) && c.occupant.is_none() && !c.farm)));
        clear && self.spawn(&g.name, None, x, y).is_some()
    }

    /// [`World::place_geyser`] with `gap` cells of sky round the islet.
    pub(crate) fn place_geyser_apart(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, gap: i32) -> bool {
        let Some(g) = self.rules.get("geyser").cloned() else { return false };
        for _ in 0..100 {
            let (x, y) = (self.rng.range(x0, x1.max(x0)), self.rng.range(y0, y1.max(y0)));
            let clear = (y - gap..y + g.foot_y + gap)
                .all(|cy| (x - gap..x + g.foot_x + gap).all(|cx| self.cell(cx, cy).is_some_and(|c| c.ground == Ground::Sky && c.occupant.is_none())));
            if clear {
                let cells: Vec<(i32, i32)> = (y..y + g.foot_y).flat_map(|cy| (x..x + g.foot_x).map(move |cx| (cx, cy))).collect();
                self.add_island_cells(&cells, None);
                self.spawn(&g.name, None, x, y);
                return true;
            }
        }
        false
    }

    /// `moreGeysers`: once a minute a new geyser rises somewhere in the
    /// sky, paid for out of [`World::fury`] while it lasts (without the pool the chance is `rand()/3 > geysers`, so all but
    /// certain).
    fn rising_geysers(&mut self) {
        if !self.more_geysers || self.tick == 0 || self.tick % (60 * TICK_HZ as u64) != 0 {
            return;
        }
        let Some(cost) = self.rules.get("geyser").map(|r| r.cost.max(1)) else { return };
        let count = self.entities.values().filter(|e| self.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Geyser)).count() as u64;
        if self.fury < cost && self.rng.below(32768) / 3 <= count {
            return;
        }
        let (w, h) = (self.width, self.height);
        if self.place_geyser(3, 3, w - 6, h - 6) {
            self.fury = (self.fury - cost).max(0);
            // Now and then an Obelisk comes up with it.
            if self.multiplayer && self.rng.below(3) == 0 {
                for _ in 0..50 {
                    let (x, y) = (self.rng.range(3, w - 4), self.rng.range(3, h - 4));
                    let clear = (y - 2..=y + 2).all(|cy| (x - 2..=x + 2).all(|cx| self.cell(cx, cy).is_some_and(|c| c.ground == Ground::Sky && c.occupant.is_none())));
                    if clear {
                        self.add_island_cells(&[(x, y)], None);
                        self.add_obelisk(x, y);
                        break;
                    }
                }
            }
        }
    }

    /// A Spell for a new Obelisk, by its type's `level` ("probability
    /// class", `gem.cpp`): level 0 weighs 20, 1 weighs 30,
    /// 2 weighs 50, 3 weighs 100; others (Devastation from prayer) never.
    pub fn pick_spell(&mut self) -> Option<String> {
        let weight = |level: i64| match level {
            0 => 20,
            1 => 30,
            2 => 50,
            3 => 100,
            _ => 0,
        };
        let pool: Vec<(u64, String)> =
            self.rules.units.values().filter(|r| r.kind == Kind::Spell && weight(r.level) > 0).map(|r| (weight(r.level), r.name.clone())).collect();
        let total: u64 = pool.iter().map(|p| p.0).sum();
        if total == 0 {
            return None;
        }
        let mut roll = self.rng.below(total);
        for (wgt, name) in pool {
            if roll < wgt {
                return Some(name);
            }
            roll -= wgt;
        }
        None
    }

    /// An Obelisk at (x, y) holding a Spell picked by [`World::pick_spell`].
    pub fn add_obelisk(&mut self, x: i32, y: i32) -> Option<EntityId> {
        let spell = self.pick_spell()?;
        let id = self.spawn("buried", None, x, y)?;
        self.entities.get_mut(&id).unwrap().spell = Some(spell);
        Some(id)
    }

    /// A unit is gone: its killer, if an enemy, gets the battle's Kill
    /// Reward share of its cost, and the rest falls to the Furies.
    fn destroyed_worth(&mut self, type_name: &str, victim: Option<PlayerId>, killer: Option<PlayerId>) {
        let r = self.rules.get(type_name);
        let cost = r.filter(|r| !matches!(r.kind, Kind::Geyser | Kind::Nugget | Kind::Priest)).map_or(0, |r| r.cost);
        let enemy = killer.filter(|&k| victim.is_some_and(|v| v != k && !self.counts_as_ally(k, v)));
        let reward = if enemy.is_some() { cost * self.kill_reward / 100 } else { 0 };
        if let Some(p) = enemy.and_then(|k| self.player_mut(k)) {
            p.storm_power += reward;
        }
        self.fury += cost - reward;
    }

    /// Places an entity without cost or territory checks (map setup).
    pub fn spawn(&mut self, type_name: &str, owner: Option<PlayerId>, x: i32, y: i32) -> Option<EntityId> {
        let r = self.rules.get(type_name)?.clone();
        if !self.footprint_free(x, y, r.foot_x, r.foot_y) {
            return None;
        }
        let id = self.insert_entity(&r, owner, x, y, true);
        if r.kind == Kind::Priest || r.kind == Kind::Altar {
            if let (Some(p), Ground::Island(i)) = (owner, self.cells[(y * self.width + x) as usize].ground) {
                if let Some(pl) = self.player_mut(p) {
                    pl.home_island = i;
                }
            }
        }
        Some(id)
    }

    /// The next free server record (see [`World::free_records`]); with
    /// none left, the last.
    fn take_record(&mut self) -> u32 {
        self.free_records.pop_front().unwrap_or(RECORD_HI)
    }

    /// A server record freed: it joins the back of the queue.
    fn give_record(&mut self, record: u32) {
        if (RECORD_LO..RECORD_HI).contains(&record) {
            self.free_records.push_back(record);
        }
    }

    /// The records of bridge tiles and `noIsland` ground that are gone.
    fn free_cell_records(&mut self) {
        for i in 0..self.cells.len() {
            let c = &self.cells[i];
            if c.laid != 0 && !matches!(c.ground, Ground::Bridge(_) | Ground::Platform(_)) {
                let r = c.laid;
                self.cells[i].laid = 0;
                self.give_record(r);
            }
        }
    }

    /// The bridge scan: each tick, the tiles whose records
    /// the cursor passes, `lo` to `hi`, so that each comes round once in
    /// ten seconds. A tile in a fragment of
    /// fewer than five cells not held by ground falls at once. Otherwise
    /// each tile, on land or cut, in turn: one with a dangling side starts
    /// a chain of neighbours ([`World::bridge_walk`]) and, when found,
    /// sets it one level below its weakest member: cells crack below level
    /// 5 and fall at 0. A hardened cell starts no chain. Buildings on
    /// fallen cells go down with them.
    fn bridge_scan(&mut self, lo: u32, hi: u32) {
        let w = self.width;
        let mut fallen = Vec::new();
        let mut cut: Vec<usize> = (0..self.cells.len()).filter(|&i| matches!(self.cells[i].ground, Ground::Bridge(_)) && (lo..=hi).contains(&self.cells[i].laid)).collect();
        if cut.is_empty() {
            return;
        }
        // In record order.
        cut.sort_unstable_by_key(|&i| (self.cells[i].laid, i));
        let level = |hp: i32| (hp.min(FRESH_BRIDGE) + BRIDGE_LEVEL - 1).div_euclid(BRIDGE_LEVEL).max(0);
        for i in cut {
            let (x, y) = ((i as i32) % w, (i as i32) / w);
            if !matches!(self.cells[i].ground, Ground::Bridge(_)) {
                continue;
            }
            // A tile in a graph of fewer than five pieces is destroyed,
            // hardened or not.
            if !self.bridge_graph_big(x, y) {
                let c = &mut self.cells[i];
                c.ground = Ground::Sky;
                c.bridge_hp = 0;
                fallen.push((x, y));
                continue;
            }
            let c = &self.cells[i];
            if c.hardened {
                continue;
            }
            // Nothing around it: `adjust(1)`.
            let mut lower: Vec<((i32, i32), i32)> = Vec::new();
            if self.bridge_ring(x, y).is_empty() {
                lower.push(((x, y), level(c.bridge_hp) - 1));
            } else if self.bridge_starts_chain(x, y) {
                let mut walk = BridgeWalk { chain: vec![(x, y)], found: false, near_end: false, path: vec![(x, y)] };
                self.bridge_walk(&mut walk, (x, y), 0, None);
                if walk.found {
                    let weakest = walk.chain.iter().map(|&(cx, cy)| level(self.cells[(cy * w + cx) as usize].bridge_hp)).filter(|&l| l > 0).min();
                    let reduced = weakest.map(|m| m.min(7) - 1).unwrap_or(7);
                    // A hardened tile starts no chain (its `hard` frame), but one in a chain goes down with it.
                    for &(cx, cy) in &walk.chain {
                        lower.push(((cx, cy), reduced));
                    }
                }
            }
            for ((cx, cy), to) in lower {
                // Level 0 destroys the tile (`adjust`), which a
                // hardened one in a big graph refuses, keeping its level.
                let keep = to <= 0 && self.cells[(cy * w + cx) as usize].hardened && self.bridge_graph_big(cx, cy);
                let c = &mut self.cells[(cy * w + cx) as usize];
                if !matches!(c.ground, Ground::Bridge(_)) || keep {
                    continue;
                }
                c.bridge_hp = c.bridge_hp.min(FRESH_BRIDGE).min(to * BRIDGE_LEVEL);
                if c.bridge_hp <= 0 {
                    c.ground = Ground::Sky;
                    c.bridge_hp = 0;
                    fallen.push((cx, cy));
                }
            }
        }
        if fallen.is_empty() {
            return;
        }
        for &(x, y) in &fallen {
            self.events.push(Event::BridgeFell { x, y });
        }
        self.territory_dirty = true;
    }

    /// Whether the surface at `cand` connects to a bridge tile at `src`
    /// showing the sides `src_mask` (`ConnectionFinder::test`,
    /// with `canConnect`). Only surface records count:
    /// island ground (an `isle`, or the `noIsland` a weapon or geyser
    /// dropped over the sky makes under itself, `tryCreateCanon`), which a bridge treats as open all round, and bridge
    /// tiles, by their frame letter; not a cell under a `blocking`
    /// building (its spot flag 8). The direction is the main axis from the
    /// candidate to the tile, the vertical one on a tie (`getDirTo`); the candidate must be open towards the tile and the
    /// tile towards the candidate.
    fn connects(&self, src: (i32, i32), src_mask: u8, cand: (i32, i32)) -> bool {
        let Some(c) = self.cell(cand.0, cand.1) else { return false };
        let cand_mask = match c.ground {
            Ground::Island(_) | Ground::Platform(_) => 0xF,
            Ground::Bridge(_) => letter_mask(self.bridge_letter(cand.0, cand.1)),
            _ => return false,
        };
        if c.occupant.and_then(|o| self.rules_of(o)).is_some_and(|r| r.crossing == Crossing::Shut) {
            return false;
        }
        let (dx, dy) = (src.0 - cand.0, src.1 - cand.1);
        // N 1, E 2, S 4, W 8.
        let to_src = if dx.abs() <= dy.abs() { if dy > 0 { 4 } else { 1 } } else if dx > 0 { 2 } else { 8 };
        let to_cand = match to_src { 1 => 4, 4 => 1, 2 => 8, _ => 2 };
        cand_mask & to_src != 0 && src_mask & to_cand != 0
    }

    /// Whether a walker steps straight from `a` to the next cell `b`
    /// (`buildSurfacePath`, asks `canConnect` of every
    /// step): island ground joins island ground; a step on or off a
    /// bridge tile needs the two surfaces to join by their letters.
    fn step_joins(&self, a: (i32, i32), b: (i32, i32)) -> bool {
        let ground = |o: (i32, i32)| self.cell(o.0, o.1).map(|c| c.ground);
        let (ga, gb) = (ground(a), ground(b));
        if !matches!(ga, Some(Ground::Bridge(_))) && !matches!(gb, Some(Ground::Bridge(_))) {
            return true;
        }
        let mask = match ga {
            Some(Ground::Island(_) | Ground::Platform(_)) => 0xF,
            Some(Ground::Bridge(_)) => letter_mask(self.bridge_letter(a.0, a.1)),
            _ => return false,
        };
        self.connects(a, mask, b)
    }

    /// The surfaces a bridge tile connects to, eight ways around, in the
    /// order the original's finder gives them (`ConnectionFinder` with
    /// flag 8): the row above, the two sides, the row below.
    fn bridge_ring(&self, x: i32, y: i32) -> Vec<(i32, i32)> {
        let mask = letter_mask(self.bridge_letter(x, y));
        let around = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
        around.iter().map(|&(dx, dy)| (x + dx, y + dy)).filter(|&o| self.connects((x, y), mask, o)).collect()
    }

    /// How many surfaces a bridge tile connects to (none for
    /// island ground).
    fn bridge_joins(&self, x: i32, y: i32) -> usize {
        if self.cell(x, y).is_some_and(|c| matches!(c.ground, Ground::Bridge(_))) {
            self.bridge_ring(x, y).len()
        } else {
            0
        }
    }

    /// A bridge cell's frame letter: the one it was laid with, or else
    /// from the ground beside it ([`bridge_side`]).
    pub fn bridge_letter(&self, x: i32, y: i32) -> u8 {
        let laid = self.cell(x, y).map_or(0, |c| c.letter);
        if laid != 0 {
            return laid;
        }
        let g = |dx: i32, dy: i32| self.cell(x + dx, y + dy).is_some_and(|c| c.ground != Ground::Sky);
        bridge_side(g(0, -1), g(1, 0), g(0, 1), g(-1, 0))
    }

    /// Whether a tile has an open side, `bit` (N 1, E 2, S 4, W 8), with
    /// nothing it connects to beyond it (`BridgeType::isOpenInDir`): no surface there, or one that does not join.
    fn bridge_dangles(&self, x: i32, y: i32, bit: u8, joined: &[(i32, i32)]) -> bool {
        if letter_mask(self.bridge_letter(x, y)) & bit == 0 {
            return false;
        }
        let o = match bit { 1 => (x, y - 1), 2 => (x + 1, y), 4 => (x, y + 1), _ => (x - 1, y) };
        let surface = self.cell(o.0, o.1).is_some_and(|c| matches!(c.ground, Ground::Island(_) | Ground::Platform(_) | Ground::Bridge(_)));
        !surface || !joined.contains(&o)
    }

    /// Whether a tile starts a chain: a T-junction (`B`-`E`)
    /// with two open sides dangling, a corner or straight (`F`-`K`) with
    /// one, a jagged end (`L`-`O`) always; never a crossing (`A`).
    fn bridge_starts_chain(&self, x: i32, y: i32) -> bool {
        let joined = self.bridge_ring(x, y);
        let dangling = [1, 2, 4, 8].iter().filter(|&&b| self.bridge_dangles(x, y, b, &joined)).count();
        match self.bridge_letter(x, y) {
            b'B'..=b'E' => dangling >= 2,
            b'F'..=b'K' => dangling >= 1,
            b'L'..=b'O' => true,
            _ => false,
        }
    }

    /// The surfaces joined to a cell in the ground graph: a bridge tile's
    /// connections ([`World::bridge_ring`]); for island ground (a weapon's
    /// too), the island ground beside it and the bridge tiles that connect
    /// to it.
    fn surface_links(&self, x: i32, y: i32) -> Vec<(i32, i32)> {
        match self.cell(x, y).map(|c| c.ground) {
            Some(Ground::Bridge(_)) => self.bridge_ring(x, y),
            Some(Ground::Island(_) | Ground::Platform(_)) => {
                let mut v: Vec<(i32, i32)> =
                    DIRS.iter().map(|&(dx, dy)| (x + dx, y + dy)).filter(|&(nx, ny)| matches!(self.cell(nx, ny).map(|c| c.ground), Some(Ground::Island(_) | Ground::Platform(_)))).collect();
                for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let b = (x + dx, y + dy);
                    if matches!(self.cell(b.0, b.1).map(|c| c.ground), Some(Ground::Bridge(_))) && self.connects(b, letter_mask(self.bridge_letter(b.0, b.1)), (x, y)) {
                        v.push(b);
                    }
                }
                v
            }
            _ => Vec::new(),
        }
    }

    /// Whether the ground graph of a bridge tile has at least five pieces
    /// (`getMyGraph`, its size): the scan drops a tile in a
    /// smaller one, and a hardened tile withstands being destroyed only in
    /// a big one (`BridgeType::destroy`).
    fn bridge_graph_big(&self, x: i32, y: i32) -> bool {
        let mut part = vec![(x, y)];
        let mut k = 0;
        while k < part.len() {
            let at = part[k];
            k += 1;
            for o in self.surface_links(at.0, at.1) {
                if !part.contains(&o) {
                    part.push(o);
                    if part.len() >= BRIDGE_GRAPH_MIN {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Recomputes [`World::graph`] and which homes each component holds.
    fn recompute_graph(&mut self) {
        let w = self.width;
        let mut graph = vec![0u32; self.cells.len()];
        let mut homes = vec![0u32];
        for start in 0..self.cells.len() {
            if graph[start] != 0 || !matches!(self.cells[start].ground, Ground::Island(_) | Ground::Platform(_) | Ground::Bridge(_)) {
                continue;
            }
            let id = homes.len() as u32;
            homes.push(0);
            graph[start] = id;
            let mut q = vec![start];
            while let Some(i) = q.pop() {
                let (x, y) = ((i as i32) % w, (i as i32) / w);
                for (nx, ny) in self.surface_links(x, y) {
                    let j = (ny * w + nx) as usize;
                    if graph[j] == 0 {
                        graph[j] = id;
                        q.push(j);
                    }
                }
            }
        }
        for p in &self.players {
            let Some(isl) = self.islands.get(p.home_island as usize) else { continue };
            let (ax, ay) = isl.anchor;
            if self.in_bounds(ax, ay) {
                let g = graph[(ay * w + ax) as usize];
                if g != 0 {
                    homes[g as usize] |= 1u32 << (p.id as u32 & 31);
                }
            }
        }
        self.graph = graph;
        self.graph_homes = homes;
    }

    /// The ground graph a cell belongs to (`getMyGraphIndex`); 0 for open sky.
    pub fn graph_at(&self, x: i32, y: i32) -> u32 {
        if !self.in_bounds(x, y) {
            return 0;
        }
        self.graph.get((y * self.width + x) as usize).copied().unwrap_or(0)
    }

    /// Whether a surface is in the same ground graph as `player`'s home
    /// (`isConnectedToGenerator`).
    pub fn linked_home(&self, player: PlayerId, x: i32, y: i32) -> bool {
        if !self.in_bounds(x, y) {
            return false;
        }
        let g = self.graph.get((y * self.width + x) as usize).copied().unwrap_or(0);
        g != 0 && self.graph_homes.get(g as usize).is_some_and(|m| m & (1u32 << (player as u32 & 31)) != 0)
    }

    /// Destroys a bridge tile (`BridgeType::destroy`): a
    /// hardened one stands while its graph is big.
    fn destroy_bridge_tile(&mut self, x: i32, y: i32) {
        let Some(c) = self.cell(x, y) else { return };
        if !matches!(c.ground, Ground::Bridge(_)) || (c.hardened && self.bridge_graph_big(x, y)) {
            return;
        }
        let c = self.cell_mut(x, y);
        c.ground = Ground::Sky;
        c.bridge_hp = 0;
        self.events.push(Event::BridgeFell { x, y });
    }

    /// A blast's edge (`bridgeBreak`):
    /// a straight tile becomes the jagged end (`L`-`O`) that keeps its
    /// side away from the blast, as a new record at a cracked level
    /// (brCRACK - 1). The end must still connect to something
    /// (`ConnectionFinder`, flag 0); if not, the tile is destroyed. A
    /// hardened tile takes the level but keeps its frame. Other shapes are
    /// left alone.
    fn bridge_break(&mut self, x: i32, y: i32, cx: i64, cy: i64) {
        let (px, py) = (x as i64 * UNIT + UNIT / 2, y as i64 * UNIT + UNIT / 2);
        let end = match self.bridge_letter(x, y) {
            b'J' => if py < cy { b'N' } else { b'L' },
            b'K' => if px < cx { b'M' } else { b'O' },
            _ => return,
        };
        let o = match end { b'N' => (x, y - 1), b'L' => (x, y + 1), b'M' => (x - 1, y), _ => (x + 1, y) };
        if !self.connects((x, y), letter_mask(end), o) {
            self.destroy_bridge_tile(x, y);
            return;
        }
        let hard = self.cell(x, y).is_some_and(|c| c.hardened);
        // The end is a new tile, in a new record.
        let laid = if hard {
            self.cell(x, y).map_or(0, |c| c.laid)
        } else {
            self.laid += 1;
            let old = self.cell(x, y).map_or(0, |c| c.laid);
            self.give_record(old);
            self.take_record()
        };
        let c = self.cell_mut(x, y);
        c.bridge_hp = CRACK;
        if !hard {
            // The end's default frame (`variants[letter]`).
            c.letter = end;
            c.variant = 1;
            c.laid = laid;
        }
    }

    /// The scan's neighbour walk: every bridge cell around
    /// joins the chain; through crossings, T-junctions and corners (`A`-
    /// `I`) it goes on. A straight cell or island ground ends it: next to
    /// the start (or one further, when the start's neighbour had at most
    /// two pieces around it) that marks the chain found and leaves the
    /// end out; further on, an end with at most one piece around it marks
    /// it found and others are left out. The original only keeps from
    /// stepping back to the cell it came from; the port also keeps from
    /// going round a loop.
    fn bridge_walk(&self, walk: &mut BridgeWalk, at: (i32, i32), depth: usize, parent: Option<(i32, i32)>) {
        for other in self.bridge_ring(at.0, at.1) {
            if Some(other) == parent {
                continue;
            }
            let bridge = self.cell(other.0, other.1).is_some_and(|c| matches!(c.ground, Ground::Bridge(_)));
            if bridge {
                walk.chain.push(other);
            }
            if bridge && self.bridge_letter(other.0, other.1) < b'J' {
                if depth == 0 && self.bridge_joins(other.0, other.1) <= 2 {
                    walk.near_end = true;
                }
                if !walk.path.contains(&other) {
                    walk.path.push(other);
                    self.bridge_walk(walk, other, depth + 1, Some(at));
                    walk.path.pop();
                }
            } else if depth != 0 && (depth != 1 || !walk.near_end) {
                if self.bridge_joins(other.0, other.1) <= 1 {
                    walk.found = true;
                } else {
                    walk.chain.retain(|&c| c != other);
                }
            } else {
                walk.found = true;
                walk.chain.retain(|&c| c != other);
            }
        }
    }

    /// The buildings of `player` standing whole on his home island, as
    /// his fort keeps them for the next battle (the Temple, the Residence
    /// and the Priest come with every home): from the island's top-left.
    pub fn fort_of(&self, player: PlayerId) -> Vec<crate::Kept> {
        let Some(p) = self.player(player) else { return Vec::new() };
        let home = p.home_island;
        let Some(isl) = self.islands.get(home as usize) else { return Vec::new() };
        let mut v: Vec<crate::Kept> = self
            .entities
            .values()
            .filter(|e| e.owner == Some(player) && e.complete() && e.held_by.is_none())
            .filter(|e| {
                self.rules.get(&e.type_name).is_some_and(|r| {
                    !r.temple && !r.walker && !r.flies && !r.name.eq_ignore_ascii_case("residence") && !matches!(r.kind, Kind::Priest | Kind::Mobile | Kind::Spell | Kind::Geyser | Kind::Nugget | Kind::Obelisk) && (r.buildable() || r.priest_built())
                })
            })
            .filter(|e| (e.y..e.y + e.foot_y).all(|y| (e.x..e.x + e.foot_x).all(|x| self.cell(x, y).is_some_and(|c| c.ground == Ground::Island(home)))))
            .map(|e| crate::Kept { type_name: e.type_name.clone(), x: (e.x - isl.x) as i16, y: (e.y - isl.y) as i16, facing: e.facing, upgrades: e.upgrades })
            .collect();
        v.sort_by(|a, b| (a.y, a.x, &a.type_name).cmp(&(b.y, b.x, &b.type_name)));
        v.truncate(crate::mapgen::MAX_KEPT);
        v
    }

    pub fn footprint_free(&self, x: i32, y: i32, fx: i32, fy: i32) -> bool {
        (y..y + fy).all(|cy| (x..x + fx).all(|cx| self.cell(cx, cy).is_some_and(|c| c.occupant.is_none() && !c.farm)))
    }

    fn insert_entity(&mut self, r: &UnitRules, owner: Option<PlayerId>, x: i32, y: i32, complete: bool) -> EntityId {
        let id = self.next_id;
        self.next_id += 1;
        // A crystal lying about is a client's own record (`dropContentSid`
        // makes it local, `BaseSquid::create` flag 2).
        let record = if r.kind == Kind::Nugget { 0 } else { self.take_record() };
        let more_records = if r.kind == Kind::Altar { vec![self.take_record()] } else { Vec::new() };
        let e = Entity {
            id,
            type_name: r.name.clone(),
            owner,
            x,
            y,
            foot_x: r.foot_x,
            foot_y: r.foot_y,
            hp: if complete { r.max_hp_milli } else { r.max_hp_milli / 10 },
            built_permille: if complete { 1000 } else { 0 },
            cooldown: 0,
            facing: 4,
            energy: 0,
            age: 0,
            path: Vec::new(),
            progress: 0,
            carry: 0,
            job: Job::Idle,
            cargo: 0,
            wait: 0,
            blocked: 0,
            turn: 0,
            stunned: false,
            held_by: None,
            rider: None,
            record,
            more_records,
            ritual: 0,
            runes: 0,
            stage: 0,
            rune_since: 0,
            work: Vec::new(),
            upgrades: 0,
            spell: None,
            casting: 0,
            paralyzed_until: 0,
            hidden_until: 0,
            base: None,
            fuel: 0,
            target: None,
            fired: 0,
            shot_at: None,
            windup: 0,
            spin: 0,
            fire_anim: None,
            air: None,
        };
        if r.flies {
            self.entities.insert(id, e);
            return id;
        }
        for cy in y..y + r.foot_y {
            for cx in x..x + r.foot_x {
                let make_platform = r.creates_island && owner.is_some() && self.cell(cx, cy).is_some_and(|c| c.ground == Ground::Sky);
                let laid = if make_platform { self.take_record() } else { 0 };
                let c = self.cell_mut(cx, cy);
                c.occupant = Some(id);
                // A player's building goes over an edge farm's patch and
                // takes it: no unwalkable farm is left under it for when
                // it falls.
                if owner.is_some() && !r.walker {
                    c.farm = false;
                }
                if make_platform {
                    c.ground = Ground::Platform(owner.unwrap());
                    c.laid = laid;
                }
            }
        }
        self.entities.insert(id, e);
        self.territory_dirty = true;
        id
    }

    // ------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------

    /// Whether `player` may lay `type_name` from the Production Window
    /// with its top-left at (x, y).
    pub fn can_build(&self, player: PlayerId, type_name: &str, x: i32, y: i32) -> Result<(), String> {
        let p = self.player(player).ok_or("no such player")?;
        if !p.alive {
            return Err("player is out".into());
        }
        let r = self.rules.get(type_name).ok_or("unknown type")?;
        if !r.buildable() {
            return Err(format!("{} cannot be built", r.description));
        }
        if self.is_excluded(&r.name) {
            return Err(format!("{} is excluded from this battle", r.description));
        }
        if !self.production_window(player).iter().any(|s| s.eq_ignore_ascii_case(&r.name)) {
            return Err(format!("{} is not in your Production Window", r.description));
        }
        if self.refresh_left(player, &r.name) > 0 {
            return Err(format!("{} is still refreshing", r.description));
        }
        if p.storm_power < r.cost {
            return Err("Not enough Storm Power".into());
        }
        self.can_place(player, r, x, y)
    }

    /// The Production Window: the Golem while there is a Temple, the
    /// items given outright, then every finished Workshop's Knowledge in
    /// production (a Workshop lost takes its items with it).
    pub fn production_window(&self, player: PlayerId) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        let Some(p) = self.player(player) else { return v };
        let mut add = |n: &str| {
            if let Some(r) = self.rules.get(n) {
                if r.buildable() && !self.is_excluded(&r.name) && !v.iter().any(|s| s.eq_ignore_ascii_case(&r.name)) {
                    v.push(r.name.clone());
                }
            }
        };
        if self.entities.values().any(|t| self.is_temple_of(player, t)) && self.is_allowed(player, "sunWalker") {
            add("sunWalker");
        }
        for s in &p.stock {
            add(s);
        }
        for e in self.entities.values() {
            if self.is_workshop_of(player, e) {
                for n in &e.work {
                    add(n);
                }
            }
        }
        v
    }

    /// The mission lets `player` build `type_name` (`techAllowed`).
    ///
    /// The Altar is two types, `dais` (raised, animated) and `altar`
    /// (the stone it leaves): a tech list naming either allows it.
    pub fn is_allowed(&self, player: PlayerId, type_name: &str) -> bool {
        let altar = |t: &str| t.eq_ignore_ascii_case("altar") || t.eq_ignore_ascii_case("dais");
        self.player(player).is_some_and(|p| p.allowed.is_empty() || p.allowed.iter().any(|t| t.eq_ignore_ascii_case(type_name) || altar(t) && altar(type_name)))
    }

    /// A finished Workshop of `player`.
    pub fn is_workshop_of(&self, player: PlayerId, e: &Entity) -> bool {
        e.owner == Some(player) && e.complete() && self.rules.get(&e.type_name).is_some_and(|r| r.workshop)
    }

    /// Production Slots a Workshop has.
    pub fn slots_of(&self, e: &Entity) -> usize {
        SLOTS + e.upgrades as usize
    }

    /// `player` controls Knowledge of an alignment (`letter`): a type of
    /// it is in the Knowledge list (everything, when there is none).
    pub fn knows_alignment(&self, player: PlayerId, letter: char) -> bool {
        let Some(p) = self.player(player) else { return false };
        p.tech.is_empty()
            || p.tech
                .iter()
                .any(|t| self.rules.get(t).is_some_and(|r| r.buildable() && theme_letter(r.theme) == letter))
    }

    /// Whether the ground under a `r` with its top-left at (x, y) is
    /// free and `player`'s.
    pub fn can_place(&self, player: PlayerId, r: &UnitRules, x: i32, y: i32) -> Result<(), String> {
        self.can_rest(player, r, x, y)?;
        let (cx, cy) = (x as i64 * UNIT + r.foot_x as i64 * UNIT / 2, y as i64 * UNIT + r.foot_y as i64 * UNIT / 2);
        if self.energy_at(player, &r.mana, cx, cy, r.foot_x).is_none() {
            return Err("Not enough Energy here".into());
        }
        Ok(())
    }

    /// [`World::can_place`] but for Energy: the ground alone (the
    /// original's `isLegalDrop`, which a computer player asks apart from
    /// `evaluateMana`).
    pub fn can_rest(&self, player: PlayerId, r: &UnitRules, x: i32, y: i32) -> Result<(), String> {
        let mut touches = false;
        for cy in y..y + r.foot_y {
            for cx in x..x + r.foot_x {
                let c = self.cell(cx, cy).ok_or("outside the board")?;
                if c.occupant.is_some() {
                    return Err("something is in the way".into());
                }
                match c.ground {
                    Ground::Sky if r.creates_island => {}
                    Ground::Sky => return Err("needs solid ground".into()),
                    // Nothing stands on a bridge: units go "off of the ends
                    // of bridges or on an island" (`tutorial3.english`).
                    Ground::Bridge(_) => return Err("can't build on a bridge".into()),
                    _ => {
                        if !self.ground_for(player, cx, cy) {
                            return Err("not your territory".into());
                        }
                        touches = true;
                    }
                }
                for (dx, dy) in DIRS {
                    if self.ground_for(player, cx + dx, cy + dy) {
                        touches = true;
                    }
                }
            }
        }
        if !touches {
            return Err("must touch your territory".into());
        }
        if r.creates_island && !self.held_by_land(player, r, x, y) {
            return Err("Units go on an island or off the end of a bridge, not its side".into());
        }
        Ok(())
    }

    /// Whether a footprint at (x, y) rests on `player`'s island, or hangs
    /// off the end of one of his bridges: a bridge cell with at most one
    /// other piece of ground beside it, the footprint carrying the bridge
    /// straight on ("weapons off of the ends of bridges or on an island;
    /// you may not build off the side of a bridge", tutorial 3). The
    /// ground another weapon made under itself over open sky holds
    /// nothing: it is no bridge end.
    fn held_by_land(&self, player: PlayerId, r: &UnitRules, x: i32, y: i32) -> bool {
        let inside = |cx: i32, cy: i32| cx >= x && cx < x + r.foot_x && cy >= y && cy < y + r.foot_y;
        let solid = |cx: i32, cy: i32| self.cell(cx, cy).is_some_and(|c| c.ground != Ground::Sky);
        for cy in y..y + r.foot_y {
            for cx in x..x + r.foot_x {
                if matches!(self.cell(cx, cy).map(|c| c.ground), Some(Ground::Island(_))) {
                    return true;
                }
                for (dx, dy) in DIRS {
                    let (bx, by) = (cx + dx, cy + dy);
                    if inside(bx, by) || !self.ground_for(player, bx, by) {
                        continue;
                    }
                    match self.cell(bx, by).map(|c| c.ground) {
                        Some(Ground::Island(_)) => return true,
                        Some(Ground::Bridge(_)) => {
                            // What the tile joins by its letter: a bridge
                            // laid alongside, not joined, leaves it an end.
                            let others: Vec<(i32, i32)> = DIRS
                                .iter()
                                .map(|&(ex, ey)| (bx + ex, by + ey))
                                .filter(|&(ex, ey)| !inside(ex, ey) && solid(ex, ey) && self.step_joins((bx, by), (ex, ey)))
                                .collect();
                            // An end: nothing else beside it, or only the
                            // bridge it continues, right behind it.
                            if others.is_empty() || others == [(bx + dx, by + dy)] {
                                return true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        false
    }

    /// The first finished Workshop where `player` may put `type_name`
    /// into production.
    pub fn can_produce(&self, player: PlayerId, type_name: &str) -> Result<EntityId, String> {
        let p = self.player(player).ok_or("no such player")?;
        if !p.alive {
            return Err("player is out".into());
        }
        let r = self.rules.get(type_name).ok_or("unknown type")?;
        if self.production_window(player).iter().any(|s| s.eq_ignore_ascii_case(&r.name)) {
            return Err(format!("{} is already in production", r.description));
        }
        let mut first = None;
        for e in self.entities.values().filter(|e| self.is_workshop_of(player, e)) {
            match self.can_slot(player, e.id, type_name) {
                Ok(()) => return Ok(e.id),
                Err(why) => {
                    first.get_or_insert(why);
                }
            }
        }
        Err(first.unwrap_or_else(|| format!("{} needs a Workshop", r.description)))
    }

    /// Whether `player` may fill a Production Slot of `workshop` with
    /// `type_name`: Knowledge of the Workshop's alignment (Sun Workshops
    /// make Sun units; Generators come out of any), and a slot free.
    pub fn can_slot(&self, player: PlayerId, workshop: EntityId, type_name: &str) -> Result<(), String> {
        let p = self.player(player).ok_or("no such player")?;
        if !p.alive {
            return Err("player is out".into());
        }
        let ws = self.entities.get(&workshop).filter(|e| self.is_workshop_of(player, e)).ok_or("not a finished Workshop of yours")?;
        let wr = self.rules.get(&ws.type_name).ok_or("unknown type")?;
        let r = self.rules.get(type_name).ok_or("unknown type")?;
        if !r.buildable() || r.name.eq_ignore_ascii_case("sunWalker") {
            return Err(format!("{} cannot be put into production", r.description));
        }
        if !p.tech.is_empty() && !p.tech.iter().any(|t| t.eq_ignore_ascii_case(&r.name)) {
            return Err(format!("{} is not in your Knowledge", r.description));
        }
        if self.is_excluded(&r.name) {
            return Err(format!("{} is excluded from this battle", r.description));
        }
        if !self.is_allowed(player, &r.name) {
            return Err(format!("{} may not be built here", r.description));
        }
        // Generators are no aligned units: any Workshop makes them
        // (tutorial 3 puts a Wind Generator into its Sun Workshop).
        if r.kind != Kind::Battery && theme_letter(r.theme) != theme_letter(wr.theme) {
            return Err(format!("A {} cannot make {}", wr.description, r.description));
        }
        if ws.work.iter().any(|w| w.eq_ignore_ascii_case(&r.name)) {
            return Err(format!("{} is already in production", r.description));
        }
        if ws.work.len() >= self.slots_of(ws) {
            return Err("All Production Slots are in use".into());
        }
        Ok(())
    }

    /// The Storm Power an Upgrade of `workshop` takes (its own cost), if `player` may Upgrade it.
    pub fn can_upgrade(&self, player: PlayerId, workshop: EntityId) -> Result<i64, String> {
        let p = self.player(player).filter(|p| p.alive).ok_or("player is out")?;
        let ws = self.entities.get(&workshop).filter(|e| self.is_workshop_of(player, e)).ok_or("not a finished Workshop of yours")?;
        if ws.upgrades >= MAX_UPGRADES {
            return Err("You may only Upgrade each Workshop twice".into());
        }
        let cost = self.rules.get(&ws.type_name).map_or(0, |r| r.cost);
        if p.storm_power < cost {
            return Err("You do not have enough Storm Power to upgrade this Workshop".into());
        }
        Ok(cost)
    }

    fn put_into_production(&mut self, player: PlayerId, workshop: EntityId, type_name: &str) {
        let Some(name) = self.rules.get(type_name).map(|r| r.name.clone()) else { return };
        if let Some(ws) = self.entities.get_mut(&workshop) {
            ws.work.push(name.clone());
            self.events.push(Event::Produced { player, type_name: name });
        }
    }

    /// Cells the bridge piece in `slot` would occupy.
    pub fn bridge_cells(&self, player: PlayerId, slot: usize, x: i32, y: i32, rotation: u8) -> Vec<(i32, i32)> {
        self.piece(player, slot)
            .map(|p| p.cells(rotation).into_iter().map(|(dx, dy)| (x + dx, y + dy)).collect())
            .unwrap_or_default()
    }

    /// How well a bridge piece would sit (for the computer players): the
    /// open sides its tiles would leave dangling, less the dangling sides
    /// of the tiles already there that it would close.
    pub fn bridge_fit(&self, player: PlayerId, slot: usize, x: i32, y: i32, rotation: u8) -> i32 {
        let Some(piece) = self.piece(player, slot) else { return i32::MAX };
        let tiles: Vec<((i32, i32), u8)> = piece.lettered_cells(rotation).into_iter().map(|((dx, dy), l)| ((x + dx, y + dy), l)).collect();
        let mut fit = 0;
        for &((cx, cy), l) in &tiles {
            let mask = letter_mask(l);
            for (bit, back, (dx, dy)) in [(1u8, 4u8, (0, -1)), (2, 8, (1, 0)), (4, 1, (0, 1)), (8, 2, (-1, 0))] {
                if mask & bit == 0 {
                    continue;
                }
                let o = (cx + dx, cy + dy);
                if let Some(&(_, ol)) = tiles.iter().find(|(c, _)| *c == o) {
                    fit += i32::from(letter_mask(ol) & back == 0);
                } else if self.connects((cx, cy), mask, o) {
                    fit -= i32::from(self.cell(o.0, o.1).is_some_and(|c| matches!(c.ground, Ground::Bridge(_))));
                } else {
                    fit += 1;
                }
            }
        }
        fit
    }

    pub fn can_bridge(&self, player: PlayerId, slot: usize, x: i32, y: i32, rotation: u8) -> Result<(), String> {
        let p = self.player(player).ok_or("no such player")?;
        if !p.alive {
            return Err("player is out".into());
        }
        if p.pieces.get(slot).is_none_or(Option::is_none) {
            return Err("no bridge piece in that slot".into());
        }
        let tiles: Vec<((i32, i32), u8)> =
            self.piece(player, slot).map(|p| p.lettered_cells(rotation).into_iter().map(|((dx, dy), l)| ((x + dx, y + dy), l)).collect()).unwrap_or_default();
        let mut touches = false;
        for &((cx, cy), _) in &tiles {
            let c = self.cell(cx, cy).ok_or("outside the board")?;
            if c.ground != Ground::Sky || c.occupant.is_some() {
                return Err("bridges go over open sky".into());
            }
        }
        // Some tile must join, by its letter, a surface of the player's
        // (`isLegalDrop`: `ConnectionFinder` over each
        // tile of the canon, then `isConnectedToGenerator`).
        for &((cx, cy), l) in &tiles {
            let around = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
            if around.iter().any(|&(dx, dy)| {
                let o = (cx + dx, cy + dy);
                // Not at an edge farm (`dropBlocking`), which takes its
                // cell of the rim.
                let farm = self.cell(o.0, o.1).is_some_and(|c| c.farm);
                !farm && self.cell_owner(o.0, o.1) == Some(player) && self.connects((cx, cy), letter_mask(l), o) && self.linked_home(player, o.0, o.1)
            }) {
                touches = true;
            }
        }
        if !touches {
            return Err("must touch your territory".into());
        }
        Ok(())
    }

    fn apply(&mut self, cmd: &Command) {
        let pl = cmd.player;
        match &cmd.kind {
            CommandKind::Build { type_name, x, y, facing } => match self.can_build(pl, type_name, *x, *y) {
                Ok(()) => {
                    let r = self.rules.get(type_name).unwrap().clone();
                    // A computer player lays its units free (`Brain::layPiece`): its Storm Power is the budget its
                    // choices weigh, which only crystals change. A transport
                    // it pays for (`makeCollector`, `changeMoney(-cost)`).
                    if !self.computer(pl) || r.transport() {
                        self.player_mut(pl).unwrap().storm_power -= r.cost;
                    }
                    if self.unit_refresh > 0 {
                        let until = self.tick + self.unit_refresh as u64;
                        let p = self.player_mut(pl).unwrap();
                        p.refresh.insert(r.name.to_ascii_lowercase(), until);
                    }
                    let id = self.insert_entity(&r, Some(pl), *x, *y, false);
                    if r.aimed {
                        self.entities.get_mut(&id).unwrap().facing = facing & 6;
                    }
                    self.events.push(Event::Placed { id, type_name: r.name.clone(), player: pl });
                }
                Err(reason) => self.events.push(Event::Rejected { player: pl, reason }),
            },
            CommandKind::Produce { type_name } => match self.can_produce(pl, type_name) {
                Ok(ws) => self.put_into_production(pl, ws, type_name),
                Err(reason) => self.events.push(Event::Rejected { player: pl, reason }),
            },
            CommandKind::Slot { workshop, type_name } => match self.can_slot(pl, *workshop, type_name) {
                Ok(()) => self.put_into_production(pl, *workshop, type_name),
                Err(reason) => self.events.push(Event::Rejected { player: pl, reason }),
            },
            CommandKind::Upgrade { workshop } => match self.can_upgrade(pl, *workshop) {
                Ok(cost) => {
                    if !self.computer(pl) {
                        self.player_mut(pl).unwrap().storm_power -= cost;
                    }
                    self.entities.get_mut(workshop).unwrap().upgrades += 1;
                    self.events.push(Event::Upgraded { id: *workshop });
                }
                Err(reason) => self.events.push(Event::Rejected { player: pl, reason }),
            },
            CommandKind::Bridge { slot, x, y, rotation } => match self.can_bridge(pl, *slot as usize, *x, *y, *rotation) {
                Ok(()) => {
                    let cells: Vec<((i32, i32), u8, u8)> = self
                        .piece(pl, *slot as usize)
                        .map(|p| p.framed_cells(*rotation).into_iter().map(|((dx, dy), l, n)| ((*x + dx, *y + dy), l, n)).collect())
                        .unwrap_or_default();
                    let hp = if self.piece_solid(pl, *slot as usize) { FRESH_BRIDGE } else { CRACK };
                    for &((cx, cy), letter, variant) in &cells {
                        self.laid += 1;
                        let laid = self.take_record();
                        let c = self.cell_mut(cx, cy);
                        c.ground = Ground::Bridge(pl);
                        c.bridge_hp = hp;
                        c.laid = laid;
                        c.letter = letter;
                        c.variant = variant;
                        c.hardened = false;
                    }
                    let tick = self.tick;
                    let cd = self.rules.bridge_cooldown as u64;
                    let n = self.piece_slots.min(MAX_PIECES);
                    let p = self.player_mut(pl).unwrap();
                    if p.pieces[..n].iter().all(Option::is_some) {
                        // A full bar stops the generator; it restarts now.
                        p.piece_ready_tick = tick + cd;
                    }
                    p.pieces[*slot as usize] = None;
                    self.territory_dirty = true;
                    self.recompute_graph();
                    self.events.push(Event::BridgePlaced { player: pl, cells: cells.iter().map(|&(c, _, _)| c).collect() });
                }
                Err(reason) => self.events.push(Event::Rejected { player: pl, reason }),
            },
            CommandKind::Sell { entity } => {
                let ok = self.entities.get(entity).is_some_and(|e| e.owner == Some(pl));
                if ok {
                    let e = self.entities.get(entity).unwrap().clone();
                    if self.rules.get(&e.type_name).is_some_and(|r| r.salvageable()) {
                        let refund = self.salvage_value(*entity);
                        self.player_mut(pl).unwrap().storm_power += refund;
                        self.wreck(*entity, None, true);
                    }
                }
            }
            CommandKind::Surrender => self.defeat(pl),
            CommandKind::Chat { to, text } => {
                let mut text: String = text.chars().filter(|c| !c.is_control()).collect();
                while text.len() > MAX_CHAT {
                    text.pop();
                }
                if self.player(pl).is_some() && !text.trim().is_empty() {
                    self.events.push(Event::Chat { from: pl, to: *to, text });
                }
            }
            CommandKind::Ally { with, on } => {
                let with = *with;
                if with == pl || self.player(with).is_none() || self.player(pl).is_none_or(|p| !p.alive) {
                    return;
                }
                let before = self.allied(pl, with);
                if *on {
                    if self.player(pl).unwrap().allies & bit(with) != 0 {
                        return;
                    }
                    self.player_mut(pl).unwrap().allies |= bit(with);
                    if self.allied(pl, with) {
                        self.events.push(Event::AllianceComplete { a: pl, b: with });
                    } else {
                        self.events.push(Event::AllianceRequested { from: pl, to: with });
                    }
                } else if !self.alliance_locked(pl, with) {
                    // Breaking ends the alliance on both sides.
                    self.player_mut(pl).unwrap().allies &= !bit(with);
                    self.player_mut(with).unwrap().allies &= !bit(pl);
                    if before {
                        self.events.push(Event::AllianceBroken { a: pl, b: with });
                    }
                }
                self.check_victory();
            }
            CommandKind::Draw { on } => {
                let on = *on;
                if self.winner.is_some() || !self.player(pl).is_some_and(|p| p.alive && p.draw != on) {
                    return;
                }
                self.player_mut(pl).unwrap().draw = on;
                self.events.push(if on { Event::DrawOffered { from: pl } } else { Event::DrawWithdrawn { from: pl } });
                self.check_victory();
            }
            CommandKind::Geysers => self.scatter_geysers(),
            CommandKind::Order { entity, x, y } => {
                let (id, x, y) = (*entity, *x, *y);
                let Some(me) = self.walker_of(pl, id) else { return };
                if me.stunned {
                    self.events.push(Event::Rejected { player: pl, reason: "The Priest is immobilized".into() });
                    return;
                }
                let (priest, carrying) = (self.rules.get(&me.type_name).is_some_and(|r| r.kind == Kind::Priest), me.rider.is_some());
                // A praying Priest may be sent off, which ends the prayer.
                let praying = priest && me.casting > 0 && me.spell.is_none();
                if me.paralyzed_until > self.tick || (me.casting > 0 && !praying) {
                    return;
                }
                // A walker on a piece's ring before the piece; but one's
                // own Altar, for a captive's carrier or the Priest, is the
                // Altar whoever stands on it.
                let own_altar = self.entity_at(x, y).filter(|&t| self.entities.get(&t).is_some_and(|a| a.owner == Some(pl)) && self.rules_of(t).is_some_and(|r| r.kind == Kind::Altar));
                let target = own_altar
                    .filter(|_| carrying || priest)
                    .or_else(|| self.walker_at(x, y).filter(|&t| t != id))
                    .or_else(|| self.entity_at(x, y).filter(|&t| t != id));
                let kind = target.and_then(|t| self.entities.get(&t)).and_then(|t| self.rules.get(&t.type_name));
                let cargo = self.entities[&id].cargo > 0;
                let mine = |t: EntityId| self.entities[&t].owner == Some(pl);
                let job = match (target, kind) {
                    (Some(t), Some(r)) if carrying && mine(t) && r.kind == Kind::Altar => Job::Imprison(Some(t)),
                    (Some(t), Some(r)) if r.kind == Kind::Geyser => Job::Harvest(t),
                    (Some(t), Some(r)) if r.kind == Kind::Nugget && !cargo => Job::Fetch(t),
                    (Some(t), Some(r)) if r.kind == Kind::Obelisk && !priest => Job::Read(t),
                    (Some(t), Some(_)) if cargo && mine(t) && self.takes_crystals(pl, &self.entities[&t]) => Job::Deliver,
                    // An immobilized enemy Priest: a transport picks him up.
                    (Some(t), Some(r)) if r.kind == Kind::Priest && !priest && !cargo && !mine(t) => {
                        let p = &self.entities[&t];
                        if !p.stunned || p.held_by.is_some() {
                            self.events.push(Event::Rejected { player: pl, reason: "Only an immobilized Priest can be carried off".into() });
                            return;
                        }
                        Job::Capture(t)
                    }
                    (Some(t), Some(r)) if priest && mine(t) && r.kind == Kind::Altar => Job::Attend(t),
                    (Some(t), Some(r)) if priest && mine(t) && r.priest_built() && !self.entities[&t].complete() => Job::Construct(t),
                    _ if self.walkable(x, y, id) => Job::Go(x, y),
                    // Island ground a walker cannot stand on (an edge
                    // farm's patch, which inland looks like any grass, or
                    // a building): the nearest cell it can, within three.
                    _ if self.cell(x, y).is_some_and(|c| c.ground != Ground::Sky) && self.nearest_walkable(x, y, id).is_some() => {
                        let (nx, ny) = self.nearest_walkable(x, y, id).unwrap();
                        Job::Go(nx, ny)
                    }
                    _ => {
                        self.events.push(Event::Rejected { player: pl, reason: "Can't go there".into() });
                        return;
                    }
                };
                let e = self.entities.get_mut(&id).unwrap();
                e.job = job;
                e.cooldown = 0;
                if praying {
                    e.casting = 0;
                }
                // Finish the step under way, then follow the new errand.
                e.finish_step();
            }
            CommandKind::Cast { entity } => {
                let id = *entity;
                if let Err(why) = self.can_cast(pl, id) {
                    self.events.push(Event::Rejected { player: pl, reason: why });
                    return;
                }
                let cost = self.entities[&id].spell.as_deref().and_then(|s| self.rules.get(s)).map_or(0, |r| r.cost);
                self.player_mut(pl).unwrap().storm_power -= cost;
                self.entities.get_mut(&id).unwrap().casting = CAST;
            }
            CommandKind::Reward { tech } => {
                let choices = self.knowledge_choices(pl);
                let upgrade = self.can_upgrade_altar(pl);
                let all_known = self.all_known(pl);
                let Some(p) = self.player(pl).filter(|p| p.rewards > 0) else { return };
                let altar = p.gift_altar;
                let p = self.player_mut(pl).unwrap();
                p.rewards -= 1;
                if tech == REWARD_ALTAR && upgrade {
                    // `AltarUpgrade`: "In your next battle, you may use it
                    // to gain more powerful Knowledge."
                    p.altar_level += 1;
                } else if tech == REWARD_RANK && all_known {
                    // `NewRank`: "The Furies destroy your Knowledge and
                    // grant you the Sun Disc Thrower and Sun Cannon again."
                    p.rank = (p.rank + 1).min(MAX_RANK);
                    if !p.basics.is_empty() {
                        p.tech = p.basics.clone();
                    }
                } else if let Some(t) = choices.iter().find(|c| c.eq_ignore_ascii_case(tech)) {
                    // `NewTech`: the Altar is used up by the gift.
                    p.tech.push(t.to_ascii_lowercase());
                    if let Some(a) = altar.filter(|a| self.entities.contains_key(a)) {
                        self.remove_entity(a);
                    }
                } else {
                    p.storm_power += SACRIFICE_POWER;
                }
            }
            CommandKind::Meltdown { entity } => {
                let id = *entity;
                if !self.multiplayer || self.entities.get(&id).and_then(|e| e.owner) != Some(pl) || !self.can_meltdown(id) {
                    return;
                }
                let (cx, cy) = self.entities[&id].center();
                // Everything in reach is listed first, the Battery too; then
                // each takes the blast and the Battery goes.
                let near: Vec<EntityId> = self
                    .entities
                    .values()
                    .filter(|t| t.held_by.is_none() && {
                        let (tx, ty) = t.center();
                        let reach = MELTDOWN_REACH + t.foot_x as i64 * UNIT / 2;
                        (tx - cx).pow(2) + (ty - cy).pow(2) <= reach * reach
                    })
                    .filter(|t| !self.rules_of(t.id).is_some_and(|r| matches!(r.kind, Kind::Geyser | Kind::Obelisk | Kind::Nugget | Kind::Spell | Kind::Other) || r.max_hp_milli <= 0))
                    .map(|t| t.id)
                    .collect();
                for t in near.into_iter().filter(|&t| t != id) {
                    if self.entities.contains_key(&t) {
                        let _ = self.harm(t, MELTDOWN_DAMAGE, Some(pl));
                    }
                }
                self.blast_bridges(cx, cy, MELTDOWN_REACH);
                self.territory_dirty = true;
                self.remove_entity(id);
                self.events.push(Event::SpellCast { id, spell: "bombExplodeSmall".into(), x: cx, y: cy });
            }
            CommandKind::Pray { entity } => {
                let id = *entity;
                let Some(e) = self.walker_of(pl, id) else { return };
                if !self.multiplayer || !self.rules_of(id).is_some_and(|r| r.kind == Kind::Priest) || e.stunned || e.casting > 0 || e.moving() {
                    return;
                }
                let e = self.entities.get_mut(&id).unwrap();
                e.job = Job::Idle;
                e.spell = None;
                e.casting = PRAYER;
            }
            CommandKind::Drop { entity } => {
                let Some(e) = self.walker_of(pl, *entity) else { return };
                if e.cargo <= 0 || e.moving() {
                    return;
                }
                let (x, y, cargo) = (e.x, e.y, e.cargo);
                if self.put_crystal(x, y, cargo) {
                    let e = self.entities.get_mut(entity).unwrap();
                    e.cargo = 0;
                    e.wait = DWELL;
                    if matches!(e.job, Job::Deliver | Job::Fetch(_)) {
                        e.job = Job::Idle;
                    }
                    self.events.push(Event::CrystalDropped { id: *entity });
                } else {
                    self.events.push(Event::Rejected { player: pl, reason: "No room to put the crystal down".into() });
                }
            }
            CommandKind::Release { entity } => {
                let Some(e) = self.walker_of(pl, *entity) else { return };
                let Some(p) = e.rider else { return };
                if e.moving() {
                    return;
                }
                let (x, y) = (e.x, e.y);
                self.entities.get_mut(entity).unwrap().rider = None;
                if matches!(self.entities[entity].job, Job::Imprison(_)) {
                    self.entities.get_mut(entity).unwrap().job = Job::Idle;
                }
                self.free_priest(p, x, y, 1, 1);
            }
            CommandKind::Raise { type_name, x, y } => {
                if let Err(reason) = self.raise(pl, type_name, *x, *y) {
                    self.events.push(Event::Rejected { player: pl, reason });
                }
            }
            CommandKind::Send { to, amount } => {
                let (to, amount) = (*to, *amount);
                let ok = to != pl
                    && amount > 0
                    && self.player(to).is_some_and(|p| p.alive)
                    && self.player(pl).is_some_and(|p| p.alive && p.storm_power >= amount);
                if ok {
                    self.player_mut(pl).unwrap().storm_power -= amount;
                    self.player_mut(to).unwrap().storm_power += amount;
                    self.events.push(Event::Gift { from: pl, to, amount });
                } else {
                    self.events.push(Event::Rejected { player: pl, reason: "Not enough Storm Power".into() });
                }
            }
        }
    }

    /// Both players count each other as allies.
    pub fn allied(&self, a: PlayerId, b: PlayerId) -> bool {
        a == b
            || match (self.player(a), self.player(b)) {
                (Some(pa), Some(pb)) => pa.allies & bit(b) != 0 && pb.allies & bit(a) != 0,
                _ => false,
            }
    }

    /// `a` counts `b` as an ally (whether or not `b` agrees).
    pub fn counts_as_ally(&self, a: PlayerId, b: PlayerId) -> bool {
        a == b || self.player(a).is_some_and(|p| p.allies & bit(b) != 0)
    }

    /// Mission teams cannot be broken up, and without `Breakable
    /// Alliances` neither can a complete alliance.
    pub fn alliance_locked(&self, a: PlayerId, b: PlayerId) -> bool {
        let team = matches!((self.player(a), self.player(b)), (Some(pa), Some(pb)) if pa.team == pb.team);
        team || (!self.breakable_alliances && self.counts_as_ally(a, b) && self.counts_as_ally(b, a))
    }

    /// The match is over and `p` is among the winners.
    pub fn victorious(&self, p: PlayerId) -> bool {
        self.winner.is_some() && self.victors & bit(p) != 0
    }

    // ------------------------------------------------------------------
    // Tick
    // ------------------------------------------------------------------

    /// Advances one tick, applying `commands` (already ordered by the
    /// lockstep layer) first. Returns the events of this tick.
    pub fn step(&mut self, commands: &[Command]) -> Vec<Event> {
        self.events.clear();
        let mut cmds: Vec<Command> = commands.to_vec();
        cmds.extend(crate::ai::think(self));
        for c in &cmds {
            self.apply(c);
        }
        if self.territory_dirty {
            self.recompute_territory();
        }
        self.production();
        self.energy();
        self.construction();
        self.weapons();
        self.projectiles_step();
        self.blasts();
        self.walkers();
        self.dudes_step();
        self.crabs();
        self.fences();
        self.regrow();
        self.flyers();
        self.spells();
        self.priests();
        self.rising_geysers();
        self.free_cell_records();
        // The scan's cursor: a tenth of the records a second, all of them
        // in ten seconds, then from the first again.
        let per = (RECORD_HI - RECORD_LO) as u64 / BRIDGE_SCAN;
        let k = self.tick % BRIDGE_SCAN;
        let lo = RECORD_LO + (k * per) as u32;
        let hi = if k + 1 == BRIDGE_SCAN { RECORD_HI } else { lo + per as u32 - 1 };
        self.bridge_scan(lo, hi);
        if self.territory_dirty {
            self.recompute_territory();
        }
        self.check_victory();
        for e in self.entities.values_mut() {
            e.age = e.age.wrapping_add(1);
        }
        self.tick += 1;
        std::mem::take(&mut self.events)
    }

    /// The bar's generators: bridge pieces form while there is room.
    fn production(&mut self) {
        let tick = self.tick;
        let cd = self.rules.bridge_cooldown as u64;
        for i in 0..self.players.len() {
            if !self.players[i].alive {
                continue;
            }
            let n = self.piece_slots.min(MAX_PIECES);
            if self.players[i].pieces[..n].contains(&None) && tick >= self.players[i].piece_ready_tick {
                self.deal_piece(i);
                let p = &mut self.players[i];
                p.piece_ready_tick = tick + cd;
                let id = p.id;
                self.events.push(Event::PieceFormed { player: id });
            }
        }
    }

    fn construction(&mut self) {
        let rules = self.rules.clone();
        let mut done = Vec::new();
        // What the Priest raises grows only while he stands by it.
        let attended: Vec<EntityId> = self
            .entities
            .values()
            .filter(|e| !e.complete() && rules.get(&e.type_name).is_some_and(|r| r.priest_built()))
            .filter(|e| e.owner.is_some_and(|o| self.priest_beside(o, e.id)))
            .map(|e| e.id)
            .collect();
        for e in self.entities.values_mut() {
            if e.complete() {
                continue;
            }
            let Some(r) = rules.get(&e.type_name) else { continue };
            if r.priest_built() && !attended.contains(&e.id) {
                continue;
            }
            // Only while its Energy reaches it.
            if !r.mana.is_empty() && e.energy == 0 {
                continue;
            }
            let step = (1000 / r.build_ticks.max(1)).max(1);
            e.built_permille = (e.built_permille + step).min(1000);
            e.hp = (e.hp + r.max_hp_milli * step / 1000).min(r.max_hp_milli);
            if e.complete() {
                e.hp = r.max_hp_milli.max(e.hp);
                if r.temple || r.outpost {
                    self.territory_dirty = true;
                }
                done.push((e.id, e.type_name.clone()));
            }
        }
        for (id, type_name) in done {
            // An Aerial Attack Base's first attacker.
            let first = match rules.get(&type_name).and_then(|r| r.launches.as_deref()).map(str::to_ascii_lowercase).as_deref() {
                Some("sunflyer") => SUN_FIRST_LAUNCH,
                Some("rainflyer") => RAIN_LAUNCH,
                Some("windflyer") => DEVIL_FIRST,
                _ => 0,
            };
            if let Some(e) = self.entities.get_mut(&id).filter(|_| first > 0) {
                e.cooldown = first;
            }
            // A tower draws fire once it stands finished, not while it
            // goes up.
            if rules.get(&type_name).is_some_and(|r| r.kind == Kind::Blocker) {
                self.new_blocker(id);
            }
            self.events.push(Event::Built { id, type_name });
        }
    }

    /// How far a Temple's or Generator's Energy reaches, in position
    /// units: the battle's Generator Range, else the original's 22 cells.
    pub fn energy_range(&self) -> i64 {
        (if self.generator_range > 0 { self.generator_range } else { 22 }) * UNIT
    }

    /// The Energy `player` has for `mana` at a footprint `foot_x` cells
    /// wide centred on (cx, cy) (position units): one finished Temple or
    /// Generator in range per letter, nearest first (`mana_pick`); `None` when it falls short.
    ///
    /// In range is the original's `manaReaches` (for Generators
    /// and Temples, called from `ManaGroup::countMana`): the
    /// squared distance from the source to the footprint's centre is under
    /// the range squared plus `((foot - 1) * 0.7071)` squared, so a wider
    /// unit reaches a little farther. The source's point is its far cell
    /// less half its footprint, half a cell up and left of its centre.
    pub fn energy_at(&self, player: PlayerId, mana: &str, cx: i64, cy: i64, foot_x: i32) -> Option<Vec<EntityId>> {
        if mana.is_empty() {
            return Some(Vec::new());
        }
        let range = self.energy_range();
        let w = (foot_x.max(1) - 1) as i64 * UNIT;
        // range^2 + (w * 0.70710677)^2, doubled to stay in integers.
        let reach2 = 2 * range * range + w * w;
        let mut sources: Vec<(i64, EntityId, char)> = self
            .entities
            .values()
            .filter(|e| e.owner.is_some_and(|o| self.shares_with(o, player)) && e.complete())
            .filter_map(|e| {
                let letter = self.rules.get(&e.type_name)?.energy_letter()?;
                let (x, y) = e.center();
                let (x, y) = (x - UNIT / 2, y - UNIT / 2);
                let d = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                (2 * d < reach2).then_some((d, e.id, letter))
            })
            .collect();
        sources.sort();
        let mut needs: Vec<char> = mana.chars().collect();
        needs.sort_by_key(|&c| c == 's');
        let mut taken = Vec::new();
        for c in needs {
            let i = sources.iter().position(|&(_, _, l)| c == 's' || l == c)?;
            taken.push(sources.remove(i).1);
        }
        Some(taken)
    }

    /// The sources feeding each unit under construction (the Energy
    /// rays): Energy is needed only to build, never to run.
    pub fn energy_feeds(&self) -> BTreeMap<EntityId, Vec<EntityId>> {
        self.entities
            .values()
            .filter(|e| !e.complete())
            .filter_map(|e| {
                let r = self.rules.get(&e.type_name)?;
                let o = e.owner?;
                if r.mana.is_empty() {
                    return None;
                }
                let (x, y) = e.center();
                self.energy_at(o, &r.mana, x, y, e.foot_x).map(|v| (e.id, v))
            })
            .collect()
    }

    /// Marks what is under construction with Energy, and counts each
    /// player's sources and the builds that wait for Energy.
    fn energy(&mut self) {
        let feeds = self.energy_feeds();
        let mut sources: BTreeMap<PlayerId, i64> = BTreeMap::new();
        let mut waiting: BTreeMap<PlayerId, i64> = BTreeMap::new();
        for e in self.entities.values() {
            let (Some(o), Some(r)) = (e.owner, self.rules.get(&e.type_name)) else { continue };
            if e.complete() && r.energy_letter().is_some() {
                *sources.entry(o).or_default() += 1;
            }
            if !e.complete() && !r.mana.is_empty() && !feeds.contains_key(&e.id) {
                *waiting.entry(o).or_default() += 1;
            }
        }
        for e in self.entities.values_mut() {
            e.energy = i64::from(e.complete() || feeds.contains_key(&e.id));
        }
        for p in &mut self.players {
            p.energy_supply = sources.get(&p.id).copied().unwrap_or(0);
            p.energy_demand = waiting.get(&p.id).copied().unwrap_or(0);
        }
    }

    fn weapons(&mut self) {
        let rules = self.rules.clone();
        let ids: Vec<EntityId> = self.entities.keys().copied().collect();
        for id in ids {
            let Some(e) = self.entities.get(&id) else { continue };
            let Some(r) = rules.get(&e.type_name) else { continue };
            if !r.is_weapon() || r.kind == Kind::Aviary || !e.complete() || e.paralyzed_until > self.tick {
                continue;
            }
            let Some(owner) = e.owner else { continue };
            if e.cooldown > 0 {
                self.entities.get_mut(&id).unwrap().cooldown -= 1;
                continue;
            }
            let (cx, cy) = e.center();
            // A gun keeps its target while it can still hit it
            // (`GunProcess::process` searches only without one; `loseTarget`
            // drops it); a tower placed nearer draws it off
            // ([`World::new_blocker`]).
            let kept = match e.shot_at {
                Some(Target::Entity(t)) => self.still_aims(id, t).map(|(x, y, f)| (Target::Entity(t), x, y, f)),
                _ => None,
            };
            let Some((target, tx, ty, facing)) = kept.or_else(|| self.aim(id)) else {
                // With nothing to shoot, its animation stops, and it looks
                // again in 0.4 to 0.6 seconds (`GunProcess::process` state
                // 1: 0.4 plus `fastRandomFloat(0, 0.2)`).
                // Drawn aside from the world's stream, so that idle guns
                // leave the bridges and weather as they fall.
                let draw = Rng::new(self.rng.state() ^ u64::from(id) << 32 ^ self.tick).next_u64();
                let wait = 2 * TICK_HZ / 5 + (draw % (TICK_HZ as u64 / 5)) as i64;
                let e = self.entities.get_mut(&id).unwrap();
                e.windup = 0;
                e.cooldown = wait;
                continue;
            };
            let damage = r.damage_per_tick * self.rules.shot_interval;
            let tick = self.tick;
            let e = self.entities.get_mut(&id).unwrap();
            let crossbow = r.name.eq_ignore_ascii_case("windArcher");
            let rest = match (e.spin > 0 && !crossbow, r.name.eq_ignore_ascii_case("sunArcher")) {
                (true, _) => e.spin - 1,
                (false, true) => DISC_REST,
                (false, false) => 0,
            };
            let (launch, after, end) = fire_animation(&r.name, tx - cx, ty - cy, rest, self.rules.shot_interval);
            // A new target restarts the shot clock (`changeTargetSid`, calls `missedShot`) and the fire animation
            // (`killAnimProcess`).
            if e.shot_at.as_ref() != Some(&target) {
                e.shot_at = Some(target.clone());
                e.fired = tick + 1;
                e.windup = 0;
            }
            // A Sun Cannon turning to another lane first raises, turns
            // and lowers ([`SUN_CANNON_TURN`]).
            let lane = i64::from(e.facing / 2 % 4);
            let mut turn = if r.name.eq_ignore_ascii_case("sunCannon") && e.facing / 2 != facing / 2 {
                SUN_CANNON_TURN[(e.facing / 2 % 4) as usize][(facing / 2 % 4) as usize] * TICK_HZ / 5
            } else {
                0
            };
            // A Crossbow swings through its orientations to the target,
            // starting from the way it was built to face
            // ([`crossbow_orientation`]); `spin` keeps where it points.
            let mut from = if crossbow { 0 } else if r.name.eq_ignore_ascii_case("sunArcher") { rest } else { lane };
            if crossbow && e.windup == 0 {
                from = if e.spin > 0 { e.spin - 1 } else { crossbow_orientation(lane * 90_000) };
                let to = crossbow_orientation(compass(tx - cx, ty - cy));
                let steps = (from - to).abs();
                turn = steps.min(20 - steps) * CROSSBOW_TURN;
                e.spin = to + 1;
            }
            e.facing = facing;
            // Its fire animation runs until it lets go...
            if e.windup == 0 {
                e.windup = turn + launch + 1;
                e.fire_anim = Some(FireAnim { start: tick, from, turn, dx: tx - cx, dy: ty - cy });
            }
            e.windup -= 1;
            if e.windup > 0 {
                continue;
            }
            // ...then to its end, and the type's `delayBetweenShots`
            // follows (`GunProcess::fire`).
            e.cooldown = after + r.shot_delay;
            if let Some(end) = end.filter(|_| !crossbow) {
                e.spin = end + 1;
            }
            let kind = r.projectile.clone().unwrap_or_else(|| "bolt".into());
            self.projectiles.push(Projectile { owner, kind: kind.clone(), x: cx, y: cy, tx, ty, target, damage, age: 0, air: false, split: false, by: Some(id) });
            self.events.push(Event::Fired { from: id, kind });
        }
    }

    /// What a weapon fires on now, and the way it then faces.
    ///
    /// A `cannon` searches its four straight lanes (only the one it was
    /// aimed down, for a Rain or Thunder cannon) for the nearest enemy
    /// whose footprint the lane crosses; any other weapon takes the
    /// nearest enemy in reach, the Crossbow only within 30 degrees of its
    /// aim and the Vander Tower only what flies. A tower (Blocker) standing
    /// in the line of fire draws the shot ("the attacking unit will
    /// retarget to attack the Tower").
    pub fn aim(&self, id: EntityId) -> Option<(Target, i64, i64, u8)> {
        let e = self.entities.get(&id)?;
        let r = self.rules.get(&e.type_name)?;
        let owner = e.owner?;
        let (cx, cy) = e.center();
        let range = r.range;
        let enemy = |t: &Entity| {
            t.owner.is_some_and(|o| self.is_enemy(owner, o)) && t.held_by.is_none() && t.hidden_until <= self.tick && t.id != id && self.has_hp(t)
        };
        if r.lanes() {
            let dirs: Vec<u8> = if r.fixed_lane() { vec![e.facing & 6] } else { vec![0, 2, 4, 6] };
            let mut best: Option<(i64, Target, i64, i64, u8)> = None;
            for d in dirs {
                let (lx0, ly0, lx1, ly1) = lane(cx, cy, d, range);
                for t in self.entities.values().filter(|t| enemy(t)) {
                    let (x0, y0, x1, y1) = t.rect();
                    if x1 <= lx0 || x0 >= lx1 || y1 <= ly0 || y0 >= ly1 {
                        continue;
                    }
                    let (tx, ty) = t.center();
                    let d2 = (tx - cx).pow(2) + (ty - cy).pow(2);
                    if best.as_ref().is_none_or(|b| d2 < b.0) {
                        best = Some((d2, Target::Entity(t.id), tx, ty, d));
                    }
                }
            }
            if best.is_none() {
                // Enemy bridges down a lane.
                for d in if r.fixed_lane() { vec![e.facing & 6] } else { vec![0, 2, 4, 6] } {
                    let (lx0, ly0, lx1, ly1) = lane(cx, cy, d, range);
                    for y in (ly0 / UNIT) as i32..=((ly1 - 1) / UNIT) as i32 {
                        for x in (lx0 / UNIT) as i32..=((lx1 - 1) / UNIT) as i32 {
                            let Some(Ground::Bridge(o)) = self.cell(x, y).map(|c| c.ground) else { continue };
                            if !self.is_enemy(owner, o) {
                                continue;
                            }
                            let (tx, ty) = (x as i64 * UNIT + UNIT / 2, y as i64 * UNIT + UNIT / 2);
                            let d2 = (tx - cx).pow(2) + (ty - cy).pow(2);
                            if best.as_ref().is_none_or(|b| d2 < b.0) {
                                best = Some((d2, Target::BridgeCell(x, y), tx, ty, d));
                            }
                        }
                    }
                }
            }
            return best.map(|(_, t, x, y, d)| (t, x, y, d));
        }
        let fits = |t: &Entity| {
            let (tx, ty) = t.center();
            if r.air_only() && !self.rules.get(&t.type_name).is_some_and(|tr| tr.flies) {
                return false;
            }
            !r.arc() || in_arc(e.facing & 6, tx - cx, ty - cy)
        };
        let (target, tx, ty) = if r.air_only() || r.arc() {
            let r2 = range * range;
            self.entities
                .values()
                .filter(|t| enemy(t) && fits(t))
                .filter_map(|t| {
                    let (x0, y0, x1, y1) = t.rect();
                    let dx = (x0 - cx).max(0).max(cx - x1);
                    let dy = (y0 - cy).max(0).max(cy - y1);
                    let d2 = dx * dx + dy * dy;
                    (d2 < r2).then(|| (d2 + self.not_flyer_weight(t), t.id))
                })
                .min()
                .and_then(|(_, t)| self.entities.get(&t))
                .map(|t| (Target::Entity(t.id), t.center().0, t.center().1))?
        } else {
            self.find_target(owner, cx, cy, range)?
        };
        let facing = if r.arc() { e.facing } else { facing_of(tx - cx, ty - cy) };
        Some(self.tower_in_line(id, (target, tx, ty), facing))
    }

    /// Whether `t` has hit points ([`crate::rules::UnitRules::has_hp`]).
    pub fn has_hp(&self, t: &Entity) -> bool {
        self.rules.get(&t.type_name).is_none_or(|r| r.has_hp)
    }

    /// [`NOT_FLYER_WEIGHT`] unless `t` is an Aerial Attacker.
    fn not_flyer_weight(&self, t: &Entity) -> i64 {
        if self.rules.get(&t.type_name).is_some_and(|r| r.flyer) { 0 } else { NOT_FLYER_WEIGHT }
    }

    /// A tower just placed draws the fire of the enemy guns it is nearer
    /// to than what they are shooting at (`BlockerType::notifyPostPop` →
    /// `newBlocker`; `blockerWouldBlock`):
    /// guns that can reach it, and of the cannons only those whose lane
    /// already points its way. Their shot clock starts again
    /// (`changeTargetSid`).
    pub fn new_blocker(&mut self, b: EntityId) {
        let Some(be) = self.entities.get(&b).filter(|e| e.complete()) else { return };
        let Some(bo) = be.owner else { return };
        let (bx, by) = be.center();
        let max_archer = self.rules.max_archer_range();
        let guns: Vec<EntityId> = self
            .entities
            .values()
            .filter(|g| g.id != b && g.complete() && g.owner.is_some_and(|o| self.is_enemy(o, bo)))
            .filter_map(|g| {
                let r = self.rules.get(&g.type_name)?;
                if !r.is_weapon() || r.kind == Kind::Aviary {
                    return None;
                }
                let Some(Target::Entity(t)) = g.shot_at else { return None };
                let (_, _, f) = self.still_aims(g.id, b)?;
                if r.lanes() && f != g.facing & 6 {
                    return None;
                }
                let (gx, gy) = g.center();
                let te = self.entities.get(&t)?;
                let (x0, y0, x1, y1) = te.rect();
                let dx = (x0 - gx).max(0).max(gx - x1);
                let dy = (y0 - gy).max(0).max(gy - y1);
                let bd2 = (bx - gx).pow(2) + (by - gy).pow(2);
                // An archer counts only within `maxArcherRange` (the
                // longest archer reach, 16) of the tower, measured against
                // the squared distance as the original does:
                // within four cells. It weighs its target as it chose it.
                let near = if r.lanes() {
                    dx * dx + dy * dy
                } else {
                    if bd2 > max_archer * UNIT {
                        return None;
                    }
                    dx * dx + dy * dy + self.not_flyer_weight(te)
                };
                (bd2 < near).then_some(g.id)
            })
            .collect();
        let tick = self.tick;
        for g in guns {
            let e = self.entities.get_mut(&g).unwrap();
            e.shot_at = Some(Target::Entity(b));
            e.fired = tick + 1;
            e.windup = 0;
        }
    }

    /// A finished tower in a gun's line of fire takes the shot (lanes
    /// and anti-air guns aside); one still going up does not.
    fn tower_in_line(&self, id: EntityId, (target, tx, ty): (Target, i64, i64), facing: u8) -> (Target, i64, i64, u8) {
        let Some((e, r)) = self.entities.get(&id).and_then(|e| Some((e, self.rules.get(&e.type_name)?))) else { return (target, tx, ty, facing) };
        let (Some(owner), (cx, cy)) = (e.owner, e.center()) else { return (target, tx, ty, facing) };
        let Target::Entity(t) = target else { return (target, tx, ty, facing) };
        if r.air_only() || r.lanes() {
            return (target, tx, ty, facing);
        }
        let tower = self
            .entities
            .values()
            .filter(|b| b.id != t && b.id != id && b.complete() && b.owner.is_some_and(|o| self.is_enemy(owner, o)) && b.held_by.is_none() && b.hidden_until <= self.tick)
            .filter(|b| self.rules.get(&b.type_name).is_some_and(|br| br.kind == Kind::Blocker))
            .filter(|b| crosses(b.rect(), (cx, cy), (tx, ty)))
            .map(|b| {
                let (bx, by) = b.center();
                ((bx - cx).pow(2) + (by - cy).pow(2), b.id, bx, by)
            })
            .min();
        match tower {
            Some((_, b, bx, by)) => (Target::Entity(b), bx, by, if r.arc() { e.facing } else { facing_of(bx - cx, by - cy) }),
            None => (target, tx, ty, facing),
        }
    }

    /// Whether gun `id` can still hit unit `t`, and where and which way it
    /// then fires: the reach, lanes, arc and air rules of [`World::aim`].
    pub fn still_aims(&self, id: EntityId, t: EntityId) -> Option<(i64, i64, u8)> {
        let e = self.entities.get(&id)?;
        let r = self.rules.get(&e.type_name)?;
        let owner = e.owner?;
        let te = self.entities.get(&t)?;
        if t == id || !te.owner.is_some_and(|o| self.is_enemy(owner, o)) || te.held_by.is_some() || te.hidden_until > self.tick {
            return None;
        }
        let (cx, cy) = e.center();
        let (tx, ty) = te.center();
        let (x0, y0, x1, y1) = te.rect();
        if r.lanes() {
            let dirs: Vec<u8> = if r.fixed_lane() { vec![e.facing & 6] } else { vec![0, 2, 4, 6] };
            return dirs.into_iter().find(|&d| {
                let (lx0, ly0, lx1, ly1) = lane(cx, cy, d, r.range);
                !(x1 <= lx0 || x0 >= lx1 || y1 <= ly0 || y0 >= ly1)
            }).map(|d| (tx, ty, d));
        }
        if r.air_only() && !self.rules.get(&te.type_name).is_some_and(|tr| tr.flies) || r.arc() && !in_arc(e.facing & 6, tx - cx, ty - cy) {
            return None;
        }
        let dx = (x0 - cx).max(0).max(cx - x1);
        let dy = (y0 - cy).max(0).max(cy - y1);
        (dx * dx + dy * dy < r.range * r.range).then(|| (tx, ty, if r.arc() { e.facing } else { facing_of(tx - cx, ty - cy) }))
    }

    /// `a`'s guns fire on `b`: `b` is alive and `a` has not declared it an
    /// ally (the original's `shootMyFriends || !me->isAlly(...)`).
    pub fn is_enemy(&self, a: PlayerId, b: PlayerId) -> bool {
        let (Some(_), Some(pb)) = (self.player(a), self.player(b)) else { return false };
        a != b && pb.alive && !self.counts_as_ally(a, b)
    }

    /// Nearest enemy building (distance to its footprint, as the original
    /// `ns_gun_in_range`), falling back to enemy bridge cells.
    pub fn find_target(&self, owner: PlayerId, cx: i64, cy: i64, range: i64) -> Option<(Target, i64, i64)> {
        let r2 = range * range;
        let mut best: Option<(i64, Target, i64, i64)> = None;
        for e in self.entities.values() {
            let Some(o) = e.owner else { continue };
            // A captive Priest is out of reach, and so is the invisible.
            if !self.is_enemy(owner, o) || e.held_by.is_some() || e.hidden_until > self.tick || !self.has_hp(e) {
                continue;
            }
            let (x0, y0, x1, y1) = e.rect();
            let dx = (x0 - cx).max(0).max(cx - x1);
            let dy = (y0 - cy).max(0).max(cy - y1);
            let d2 = dx * dx + dy * dy;
            let w = d2 + self.not_flyer_weight(e);
            if d2 < r2 && best.as_ref().is_none_or(|b| w < b.0) {
                let (tx, ty) = e.center();
                best = Some((w, Target::Entity(e.id), tx, ty));
            }
        }
        if best.is_none() {
            let rc = (range / UNIT + 1) as i32;
            let (gx, gy) = ((cx / UNIT) as i32, (cy / UNIT) as i32);
            for y in gy - rc..=gy + rc {
                for x in gx - rc..=gx + rc {
                    let Some(c) = self.cell(x, y) else { continue };
                    let Ground::Bridge(o) = c.ground else { continue };
                    if !self.is_enemy(owner, o) {
                        continue;
                    }
                    let (tx, ty) = (x as i64 * UNIT + UNIT / 2, y as i64 * UNIT + UNIT / 2);
                    let d2 = (tx - cx).pow(2) + (ty - cy).pow(2);
                    if d2 < r2 && best.as_ref().is_none_or(|b| d2 < b.0) {
                        best = Some((d2, Target::BridgeCell(x, y), tx, ty));
                    }
                }
            }
        }
        best.map(|(_, t, x, y)| (t, x, y))
    }

    fn projectiles_step(&mut self) {
        let speed = self.rules.projectile_speed;
        let mut hits = Vec::new();
        let mut keep = Vec::with_capacity(self.projectiles.len());
        // The Barricade's force field "keeps out troublesome enemy fire,
        // but lets your own Shooters fire right through".
        let shields: Vec<(PlayerId, (i64, i64, i64, i64))> = self
            .fence_fields()
            .into_iter()
            .filter(|f| f.0.eq_ignore_ascii_case("sunFence"))
            .map(|(_, o, x0, y0, x1, y1)| (o, (x0, y0, x1, y1)))
            .collect();
        for mut p in std::mem::take(&mut self.projectiles) {
            p.age += 1;
            let (dx, dy) = (p.tx - p.x, p.ty - p.y);
            let dist = isqrt(dx * dx + dy * dy);
            let next = if dist <= speed { (p.tx, p.ty) } else { (p.x + dx * speed / dist, p.y + dy * speed / dist) };
            if shields.iter().any(|(o, rect)| self.is_enemy(*o, p.owner) && crosses_or_ends(*rect, (p.x, p.y), next)) {
                self.events.push(Event::Hit { x: next.0, y: next.1, kind: "fenceShield".into() });
                continue;
            }
            if dist <= speed {
                hits.push(p);
            } else {
                p.x += dx * speed / dist;
                p.y += dy * speed / dist;
                keep.push(p);
            }
        }
        self.projectiles = keep;
        for mut p in hits {
            self.events.push(Event::Hit { x: p.tx, y: p.ty, kind: p.kind.clone() });
            // A missile landing sets Nimbians near it alight; the Ice
            // Cannon's does not (`Missile::process`).
            if !p.kind.eq_ignore_ascii_case("rainCannonMissile") {
                self.kaboom((p.tx / UNIT) as i32, (p.ty / UNIT) as i32);
            }
            match p.target {
                Target::Entity(id) => {
                    // The Bulwark shrugs off air assault; the Wind Tower's
                    // back, anything but.
                    if let Some(t) = self.entities.get(&id) {
                        let tr = self.rules.get(&t.type_name);
                        if p.air && tr.is_some_and(|r| r.air_proof()) {
                            continue;
                        }
                        if !p.air && tr.is_some_and(|r| r.guarded_back()) {
                            let (tx, ty) = t.center();
                            if side_of(p.x - tx, p.y - ty) == t.facing & 6 {
                                continue;
                            }
                        }
                    }
                    if self.entities.get(&id).is_some_and(|t| t.type_name.eq_ignore_ascii_case("rainBalloon")) && self.rng.below(100) >= FLOATER_HIT {
                        // `missedShot` restarts the clock.
                        if let Some(f) = p.by.and_then(|f| self.entities.get_mut(&f)) {
                            f.fired = self.tick + 1;
                        }
                        continue;
                    }
                    let damage = if p.split { p.damage } else { self.shot_damage(p.by).unwrap_or(p.damage) };
                    p.damage = damage;
                    // A computer player's building under fire: it learns by whom.
                    if let (Some(by), Some(t)) = (p.by, self.entities.get(&id)) {
                        let building = self.rules.get(&t.type_name).is_some_and(|r| !r.walker && !r.flyer);
                        if let Some(o) = t.owner.filter(|&o| building && self.player(o).is_some_and(|pl| pl.ai.is_some())) {
                            self.ai_reports.push((o, by));
                        }
                    }
                    let killed = self.harm(id, damage, Some(p.owner));
                    // A Man o' War that kills is nourished for another
                    // minute.
                    if killed {
                        if let Some(f) = p.by.and_then(|f| self.entities.get_mut(&f)).filter(|f| f.type_name.eq_ignore_ascii_case("rainFlyer")) {
                            f.fuel += FUEL;
                        }
                    }
                    // The Ice Cannon's shot "splinters into shrapnel on
                    // impact, damaging other nearby targets": four times in
                    // five a splinter flies on to the nearest other enemy
                    // within a cell of the impact (`MissileRetarget`).
                    if !p.split && p.kind.eq_ignore_ascii_case("rainCannonMissile") && self.rng.below(100) >= 20 {
                        let (cx, cy) = (p.tx.div_euclid(UNIT), p.ty.div_euclid(UNIT));
                        let near = self
                            .entities
                            .values()
                            .filter(|t| t.id != id && t.owner.is_some_and(|o| self.is_enemy(p.owner, o)) && t.held_by.is_none())
                            .filter(|t| {
                                let (x0, y0, x1, y1) = t.rect();
                                x1 > (cx - 1) * UNIT && x0 < (cx + 2) * UNIT && y1 > (cy - 1) * UNIT && y0 < (cy + 2) * UNIT
                            })
                            .min_by_key(|t| {
                                let (tx, ty) = t.center();
                                ((tx - p.tx).pow(2) + (ty - p.ty).pow(2), t.id)
                            })
                            .map(|t| (t.id, t.center()));
                        if let Some((t, (tx, ty))) = near {
                            self.projectiles.push(Projectile { owner: p.owner, kind: p.kind.clone(), x: p.tx, y: p.ty, tx, ty, target: Target::Entity(t), damage: p.damage, age: 0, air: false, split: true, by: p.by });
                        }
                    }
                }
                Target::BridgeCell(x, y) => {
                    let damage = self.shot_damage(p.by).unwrap_or(p.damage);
                    if let Some(c) = self.cell(x, y).copied() {
                        if matches!(c.ground, Ground::Bridge(_)) && !c.hardened {
                            let c = self.cell_mut(x, y);
                            c.bridge_hp -= damage as i32;
                            if c.bridge_hp <= 0 {
                                c.ground = Ground::Sky;
                                c.bridge_hp = 0;
                                self.events.push(Event::BridgeFell { x, y });
                                self.territory_dirty = true;
                            }
                        }
                    }
                }
            }
        }
    }

    /// A landed shot's damage (`UnitType::madeShot`): the
    /// shooter's `hpPerSec` times the time since its last shot landed or
    /// missed, or it took a new target, in eighths of a second; three
    /// seconds' worth when that was never, or over 30 seconds ago. Less
    /// than a hit point does nothing; the rest is cut to whole hit points.
    /// Either way the clock starts again. `None` when `by` shoots no more.
    pub(crate) fn shot_damage(&mut self, by: Option<EntityId>) -> Option<i64> {
        let tick = self.tick;
        let f = self.entities.get(&by?)?;
        let rate = self.rules.get(&f.type_name)?.damage_per_tick * TICK_HZ;
        let eighths = (tick + 1).saturating_sub(f.fired) as i64 * 8 / TICK_HZ;
        let hp = if f.fired == 0 || eighths > 30 * 8 { rate * 3 / MILLI } else { rate * eighths / 8 / MILLI };
        self.entities.get_mut(&by?)?.fired = tick + 1;
        Some(hp * MILLI)
    }

    /// `damage` (milli Hit Points) to a unit. Units cannot kill a Priest:
    /// at half health he is immobilized instead (`help.english`). A unit
    /// destroyed pays its Kill Reward to `by`; a damaged Altar loses its
    /// captive.
    pub fn harm(&mut self, id: EntityId, damage: i64, by: Option<PlayerId>) -> bool {
        // What has no hit points takes no harm.
        if self.entities.get(&id).is_some_and(|e| !self.has_hp(e)) {
            return false;
        }
        // Ranks, in multiplayer: the higher player's shots hit harder.
        let ranks = by.and_then(|b| self.player(b)).map(|b| b.rank).zip(self.entities.get(&id).and_then(|e| e.owner).and_then(|o| self.player(o)).map(|o| o.rank));
        let damage = match ranks {
            Some((a, b)) if self.multiplayer => rank_damage(damage, a, b),
            _ => damage,
        };
        if let Some(max) = self.entities.get(&id).and_then(|e| self.rules.get(&e.type_name)).filter(|r| r.kind == Kind::Priest).map(|r| r.max_hp_milli) {
            let e = self.entities.get_mut(&id).unwrap();
            if e.held_by.is_some() {
                return false;
            }
            e.hp = (e.hp - damage).max(1);
            // Below half he must stop (`PriestType::mustStop`).
            if !e.stunned && e.hp < max / MILLI / 2 * MILLI {
                self.stun(id);
            }
            return false;
        }
        let dead = self.entities.get_mut(&id).and_then(|e| {
            e.hp -= damage;
            (e.hp <= 0).then(|| (e.type_name.clone(), e.owner, e.x, e.y))
        });
        if let Some((t, o, x, y)) = dead {
            // `Kill Reward`: a share of an enemy unit's cost.
            self.destroyed_worth(&t, o, by);
            self.wreck(id, by, false);
            // The Ice Tower comes back by itself, growing where it fell.
            if t.eq_ignore_ascii_case("rainBlocker") {
                if let Some(o) = o {
                    if let Some(g) = self.rules.get(GROWING_ICE_TOWER).cloned() {
                        if self.footprint_free(x, y, g.foot_x, g.foot_y) {
                            self.insert_entity(&g, Some(o), x, y, true);
                        }
                    }
                    self.regrow.push((self.tick + REGROW, t, o, x, y));
                }
            }
            return true;
        } else if let Some(a) = self.entities.get(&id).filter(|a| self.rules.get(&a.type_name).is_some_and(|r| r.kind == Kind::Altar)) {
            let (x, y, fx, fy) = (a.x, a.y, a.foot_x, a.foot_y);
            let captives: Vec<EntityId> = self.entities.values().filter(|c| c.held_by == Some(id)).map(|c| c.id).collect();
            for c in captives {
                self.end_rite(id);
                self.free_priest(c, x, y, fx, fy);
            }
        }
        false
    }

    /// The Crystal Crab: "If it encounters another Transport, it will stun
    /// it, and steal what it's carrying, whether Priest or Storm
    /// Crystal--but only if the Crab itself is in motion at the time."
    fn crabs(&mut self) {
        let crabs: Vec<EntityId> = self
            .entities
            .values()
            .filter(|e| e.type_name.eq_ignore_ascii_case("rainWalker") && e.moving() && e.cargo == 0 && e.rider.is_none() && !e.stunned && e.held_by.is_none())
            .map(|e| e.id)
            .collect();
        for c in crabs {
            let Some(crab) = self.entities.get(&c) else { continue };
            let (Some(owner), x, y) = (crab.owner, crab.x, crab.y) else { continue };
            let victim = self
                .entities
                .values()
                .filter(|v| v.id != c && v.owner.is_some_and(|o| self.is_enemy(owner, o)) && (v.cargo > 0 || v.rider.is_some()))
                .filter(|v| (v.x - x).abs() <= 1 && (v.y - y).abs() <= 1 && self.rules_of(v.id).is_some_and(|r| r.transport()))
                .map(|v| v.id)
                .min();
            let Some(v) = victim else { continue };
            let (cargo, rider) = {
                let ve = self.entities.get_mut(&v).unwrap();
                ve.wait = ve.wait.max(2 * TICK_HZ);
                (std::mem::take(&mut ve.cargo), ve.rider.take())
            };
            let ce = self.entities.get_mut(&c).unwrap();
            ce.cargo = cargo;
            ce.rider = rider;
            if let Some(p) = rider {
                if let Some(pe) = self.entities.get_mut(&p) {
                    pe.held_by = Some(c);
                }
            }
        }
    }

    /// Ice Towers due back stand up again where they fell: their Growing
    /// Ice Tower turns into one, if it still stands. (Without that type,
    /// the builtin rules', if the ground is still there and free.)
    fn regrow(&mut self) {
        let due: Vec<(u64, String, PlayerId, i32, i32)> = self.regrow.iter().filter(|r| r.0 <= self.tick).cloned().collect();
        self.regrow.retain(|r| r.0 > self.tick);
        for (_, t, o, x, y) in due {
            let Some(r) = self.rules.get(&t).cloned() else { continue };
            if self.rules.get(GROWING_ICE_TOWER).is_some() {
                let growing = self
                    .entities
                    .values()
                    .find(|e| (e.x, e.y) == (x, y) && e.owner == Some(o) && e.type_name.eq_ignore_ascii_case(GROWING_ICE_TOWER))
                    .map(|e| e.id);
                let Some(g) = growing else { continue };
                self.remove_quietly(g);
                if self.player(o).is_some_and(|p| p.alive) {
                    let id = self.insert_entity(&r, Some(o), x, y, true);
                    self.events.push(Event::Placed { id, type_name: r.name.clone(), player: o });
                }
                continue;
            }
            let ground = (y..y + r.foot_y).all(|cy| (x..x + r.foot_x).all(|cx| self.cell(cx, cy).is_some_and(|c| c.ground != Ground::Sky)));
            if ground && self.footprint_free(x, y, r.foot_x, r.foot_y) && self.player(o).is_some_and(|p| p.alive) {
                let id = self.insert_entity(&r, Some(o), x, y, true);
                self.events.push(Event::Placed { id, type_name: r.name.clone(), player: o });
            }
        }
    }

    /// The fields between fence posts: two finished posts of one type and
    /// owner in a straight horizontal or vertical line within the type's
    /// `range` ("If you set up two Barricade posts along straight
    /// horizontal or vertical lines, you'll create a force field between
    /// them"). Each is (type, owner, x0, y0, x1, y1) in position units,
    /// one cell wide.
    pub fn fence_fields(&self) -> Vec<(String, PlayerId, i64, i64, i64, i64)> {
        let posts: Vec<&Entity> = self
            .entities
            .values()
            .filter(|e| e.complete() && e.owner.is_some() && self.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Fence))
            .collect();
        let mut fields = Vec::new();
        for a in &posts {
            let r = self.rules.get(&a.type_name).unwrap();
            let (ax, ay) = a.center();
            let (ax0, ay0, ax1, ay1) = a.rect();
            // East and south: each pair once, the nearest partner only.
            let east = posts
                .iter()
                .filter(|b| b.owner == a.owner && b.type_name == a.type_name && b.id != a.id)
                .filter(|b| (b.center().1 - ay).abs() < UNIT && b.center().0 > ax && b.center().0 - ax <= r.range)
                .min_by_key(|b| (b.center().0, b.id));
            if let Some(b) = east {
                let row = ay.div_euclid(UNIT) * UNIT;
                fields.push((a.type_name.clone(), a.owner.unwrap(), ax1, row, b.rect().0, row + UNIT));
            }
            let south = posts
                .iter()
                .filter(|b| b.owner == a.owner && b.type_name == a.type_name && b.id != a.id)
                .filter(|b| (b.center().0 - ax).abs() < UNIT && b.center().1 > ay && b.center().1 - ay <= r.range)
                .min_by_key(|b| (b.center().1, b.id));
            if let Some(b) = south {
                let col = ax.div_euclid(UNIT) * UNIT;
                fields.push((a.type_name.clone(), a.owner.unwrap(), col, ay1, col + UNIT, b.rect().1));
            }
            let _ = (ax0, ay0);
        }
        fields
    }

    /// What the fields do to enemy units in them: the Arc Spire's pulse
    /// (its `hpPerSec`) burns whatever stands between its poles; the Acid
    /// Barricade "dissolves every enemy unit that comes between the posts"
    /// (anything that moves). The Barricade's field stops enemy fire
    /// instead (in the projectiles' flight).
    fn fences(&mut self) {
        let fields = self.fence_fields();
        if fields.is_empty() {
            return;
        }
        let rules = self.rules.clone();
        let mut harm: Vec<(EntityId, i64, PlayerId)> = Vec::new();
        for (t, owner, x0, y0, x1, y1) in &fields {
            let Some(r) = rules.get(t) else { continue };
            let acid = r.name.eq_ignore_ascii_case("rainFence");
            if !acid && r.damage_per_tick <= 0 {
                continue;
            }
            for e in self.entities.values() {
                if !e.owner.is_some_and(|o| self.is_enemy(*owner, o)) || e.held_by.is_some() {
                    continue;
                }
                let (ex0, ey0, ex1, ey1) = e.rect();
                if ex1 <= *x0 || ex0 >= *x1 || ey1 <= *y0 || ey0 >= *y1 {
                    continue;
                }
                let er = rules.get(&e.type_name);
                if acid {
                    if er.is_some_and(|er| er.walker || er.flyer) {
                        harm.push((e.id, i64::MAX / 4, *owner));
                    }
                } else {
                    harm.push((e.id, r.damage_per_tick, *owner));
                }
            }
        }
        for (id, d, by) in harm {
            let _ = self.harm(id, d, Some(by));
        }
    }

    /// Whether the piece in `player`'s bar slot has turned solid.
    pub fn piece_solid(&self, player: PlayerId, slot: usize) -> bool {
        self.player(player).and_then(|p| p.ripe_tick.get(slot)).is_none_or(|&t| self.tick >= t)
    }

    /// What Salvaging `id` gives back: a
    /// quarter of its cost, less for its damage, and nothing once half its
    /// hit points are gone ("if you build a unit for 400 you can Salvage it
    /// for 100. However, if one third of its hit points are gone, you'll
    /// only get 66").
    pub fn salvage_value(&self, id: EntityId) -> i64 {
        let Some(e) = self.entities.get(&id) else { return 0 };
        let Some(r) = self.rules.get(&e.type_name) else { return 0 };
        let max = r.max_hp_milli.max(1);
        if e.hp * 2 < max {
            return 0;
        }
        r.cost * e.hp.min(max) / max / 4
    }

    /// A unit goes, by destruction or Salvage (`ns_unit_explode`). A shooter (`archer` and `cannon` groups) or a Temple
    /// that is destroyed explodes: everything within half its width and a
    /// cell takes half its hit points and one more (a Temple, 400), "and
    /// they may explode from that damage in a chain reaction". Whatever
    /// goes but a moving unit, Salvaged or not, crumbles cracked bridge
    /// within two cells and cracks the rest ("Normal bridge that was
    /// adjacent to the unit will crack, or become a jagged end"); hard
    /// bridge holds.
    pub(crate) fn wreck(&mut self, id: EntityId, by: Option<PlayerId>, salvaged: bool) {
        let Some(e) = self.entities.get(&id) else { return };
        let r = self.rules.get(&e.type_name).cloned();
        let (cx, cy) = e.center();
        let (gx, gy) = ((cx / UNIT) as i32, (cy / UNIT) as i32);
        let (owner, ex, ey, fx, fy, held) = (e.owner, e.x, e.y, e.foot_x, e.foot_y, e.held_by.is_some());
        self.remove_entity(id);
        let Some(r) = r else { return };
        if !salvaged && !held {
            self.release_dudes(&r.name, owner, ex, ey, fx, fy);
        }
        if r.walker || r.flies || matches!(r.kind, Kind::Mobile | Kind::Priest | Kind::Spell) {
            return;
        }
        if !salvaged && (matches!(r.group.as_str(), "archer" | "cannon") || r.temple) {
            let damage = if r.temple { TEMPLE_BLAST * MILLI } else { (r.max_hp_milli / MILLI / 2 + 1) * MILLI };
            let reach = r.foot_x / 2 + 1;
            self.blasts.push((self.tick + 1, gx - reach, gy - reach, gx + reach, gy + reach, damage, by));
        }
        for y in gy - 2..=gy + 2 {
            for x in gx - 2..=gx + 2 {
                let Some(c) = self.cell(x, y) else { continue };
                if !matches!(c.ground, Ground::Bridge(_)) || c.hardened {
                    continue;
                }
                if c.bridge_hp < CRACKED {
                    let c = self.cell_mut(x, y);
                    c.ground = Ground::Sky;
                    c.bridge_hp = 0;
                    self.events.push(Event::BridgeFell { x, y });
                    self.territory_dirty = true;
                } else {
                    self.cell_mut(x, y).bridge_hp = CRACK;
                }
            }
        }
    }

    /// Explosions due this tick strike every unit in their square.
    fn blasts(&mut self) {
        let tick = self.tick;
        let due: Vec<_> = self.blasts.iter().filter(|b| b.0 <= tick).copied().collect();
        self.blasts.retain(|b| b.0 > tick);
        for (_, x0, y0, x1, y1, damage, by) in due {
            let hit: Vec<EntityId> = self
                .entities
                .values()
                .filter(|e| e.held_by.is_none() && e.x <= x1 && e.x + e.foot_x > x0 && e.y <= y1 && e.y + e.foot_y > y0)
                .filter(|e| {
                    self.rules.get(&e.type_name).is_some_and(|r| {
                        !matches!(r.kind, Kind::Geyser | Kind::Nugget | Kind::Obelisk | Kind::Spell)
                            && r.max_hp_milli > 0
                            && !r.name.eq_ignore_ascii_case("residence")
                    })
                })
                .map(|e| e.id)
                .collect();
            for id in hit {
                if let Some(e) = self.entities.get(&id) {
                    let (cx, cy) = e.center();
                    self.kaboom((cx / UNIT) as i32, (cy / UNIT) as i32);
                    let _ = self.harm(id, damage, by);
                }
            }
        }
    }

    /// The cell nearest (x, y), at most three away, that walker `me` may
    /// stand on: ring by ring, then by distance, row, column.
    fn nearest_walkable(&self, x: i32, y: i32, me: EntityId) -> Option<(i32, i32)> {
        (1..=3).find_map(|d| {
            (y - d..=y + d)
                .flat_map(|cy| (x - d..=x + d).map(move |cx| (cx, cy)))
                .filter(|&(cx, cy)| (cx - x).abs() == d || (cy - y).abs() == d)
                .filter(|&(cx, cy)| self.walkable(cx, cy, me))
                .min_by_key(|&(cx, cy)| ((cx - x).pow(2) + (cy - y).pow(2), cy, cx))
        })
    }

    /// Cells that name a unit not there (gone, or walked on): what a
    /// walker would run into without seeing anything. Empty when the
    /// board is in order.
    pub fn stale_cells(&self) -> Vec<(i32, i32, EntityId, &'static str)> {
        let mut out = Vec::new();
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                let Some(c) = self.cell(x, y) else { continue };
                let here = |e: &Entity| (e.x, e.y) == (x, y) || e.path.last() == Some(&(x, y));
                if let Some(o) = c.occupant {
                    match self.entities.get(&o) {
                        None => out.push((x, y, o, "occupant gone")),
                        Some(e) if self.is_walker(o) && !self.flies(o) => {
                            if !here(e) && e.held_by.is_none() {
                                out.push((x, y, o, "walker occupant elsewhere"));
                            }
                        }
                        Some(e) => {
                            let inside = x >= e.x && x < e.x + e.foot_x && y >= e.y && y < e.y + e.foot_y;
                            if !inside {
                                out.push((x, y, o, "building occupant elsewhere"));
                            }
                        }
                    }
                }
                if let Some(o) = c.walker {
                    match self.entities.get(&o) {
                        None => out.push((x, y, o, "walker gone")),
                        Some(e) if !here(e) && e.held_by.is_none() => out.push((x, y, o, "walker elsewhere")),
                        _ => {}
                    }
                }
            }
        }
        out
    }

    pub fn remove_entity(&mut self, id: EntityId) {
        let Some(e) = self.entities.remove(&id) else { return };
        self.give_record(e.record);
        for &r in &e.more_records {
            self.give_record(r);
        }
        self.vacate(&e);
        self.forget_cells(id);
        for cy in e.y..e.y + e.foot_y {
            for cx in e.x..e.x + e.foot_x {
                let c = self.cell_mut(cx, cy);
                if matches!(c.ground, Ground::Platform(_)) {
                    c.ground = Ground::Sky;
                }
            }
        }
        self.territory_dirty = true;
        let kind = self.rules.get(&e.type_name).map(|r| r.kind);
        self.events.push(Event::Destroyed { id, type_name: e.type_name.clone(), owner: e.owner, x: e.x, y: e.y });
        if kind == Some(Kind::Priest) {
            if let Some(o) = e.owner {
                self.defeat(o);
            }
        }
        // A transport's Priest is let go where it was, and falls if
        // that was the sky; an Altar's captive escapes.
        if let Some(p) = e.rider {
            if self.cell(e.x, e.y).is_some_and(|c| c.ground == Ground::Sky) {
                self.remove_entity(p);
            } else {
                self.free_priest(p, e.x, e.y, 1, 1);
            }
        }
        let captives: Vec<EntityId> = self.entities.values().filter(|p| p.held_by == Some(id)).map(|p| p.id).collect();
        for p in captives {
            self.free_priest(p, e.x, e.y, e.foot_x, e.foot_y);
        }
    }

    /// Clears any cell still marked as `id`'s: one it was carried off,
    /// or taken away, from mid-step.
    fn forget_cells(&mut self, id: EntityId) {
        for c in self.cells.iter_mut() {
            if c.occupant == Some(id) {
                c.occupant = c.walker.take();
            }
            if c.walker == Some(id) {
                c.walker = None;
            }
        }
    }

    /// Clears the cells an entity stands on or is stepping into.
    fn vacate(&mut self, e: &Entity) {
        let next = e.path.last().copied();
        let cells = (e.y..e.y + e.foot_y).flat_map(|cy| (e.x..e.x + e.foot_x).map(move |cx| (cx, cy))).chain(next);
        let walker = self.rules.get(&e.type_name).is_some_and(|r| r.walker);
        for (cx, cy) in cells.collect::<Vec<_>>() {
            let Some(&Cell { occupant, walker: on, .. }) = self.cell(cx, cy) else { continue };
            // A walker that squeezed onto the cell keeps it.
            let other = || self.entities.values().find(|o| o.id != e.id && (o.x, o.y) == (cx, cy) && o.held_by.is_none() && !self.flies(o.id) && self.is_walker(o.id)).map(|o| o.id);
            if on == Some(e.id) {
                let other = other();
                self.cell_mut(cx, cy).walker = other;
            } else if occupant == Some(e.id) {
                let next = if walker { other() } else { self.cell(cx, cy).and_then(|c| c.walker) };
                let c = self.cell_mut(cx, cy);
                c.occupant = next;
                c.walker = None;
            }
        }
    }

    fn defeat(&mut self, player: PlayerId) {
        if let Some(p) = self.player_mut(player) {
            if p.alive {
                p.alive = false;
                self.events.push(Event::Defeated { player });
            }
        }
    }

    /// Flood-fills each player's territory from their home island. Islands
    /// reached by a player's bridges are claimed; bridges and buildings no
    /// longer connected to home fall from the sky, as in the original.
    fn recompute_territory(&mut self) {
        self.territory_dirty = false;
        self.recompute_graph();
        let w = self.width;
        // Release non-home islands; they are re-claimed below. A home
        // island is warded only while its owner has a finished Temple (or
        // Outpost) on it; without one, whoever bridges to it first takes it.
        // Outposts: the player with the most on an island holds it; a
        // tie leaves it nobody's.
        let mut warded = vec![false; self.islands.len()];
        let mut outposts: Vec<BTreeMap<PlayerId, u32>> = vec![BTreeMap::new(); self.islands.len()];
        for e in self.entities.values() {
            let Some(o) = e.owner else { continue };
            let Some(r) = self.rules.get(&e.type_name).filter(|r| e.complete() && (r.temple || r.outpost)) else { continue };
            let Some(Ground::Island(i)) = self.cell(e.x, e.y).map(|c| c.ground) else { continue };
            if r.outpost {
                *outposts[i as usize].entry(o).or_default() += 1;
            } else if self.islands.get(i as usize).is_some_and(|isl| isl.home_of == Some(o)) {
                warded[i as usize] = true;
            }
        }
        let mut blocked = vec![false; self.islands.len()];
        let mut claim: Vec<Option<PlayerId>> = Vec::with_capacity(self.islands.len());
        for (i, isl) in self.islands.iter().enumerate() {
            let most = outposts[i].values().copied().max().unwrap_or(0);
            let leaders: Vec<PlayerId> = outposts[i].iter().filter(|(_, &n)| n == most && n > 0).map(|(&p, _)| p).collect();
            claim.push(if warded[i] {
                isl.home_of
            } else if leaders.len() == 1 {
                Some(leaders[0])
            } else {
                blocked[i] = leaders.len() > 1;
                None
            });
        }
        // Who reaches each cell (bit `id`): an unwarded home is ground
        // both to its owner and to whoever bridged to it.
        let mut reached = vec![0u32; self.cells.len()];
        let bit = |p: PlayerId| 1u32 << (p as u32 & 31);
        let players: Vec<(PlayerId, u16, bool)> = self.players.iter().map(|p| (p.id, p.home_island, p.alive)).collect();
        for (pid, home, alive) in players {
            if home == u16::MAX || !alive {
                continue;
            }
            let Some(isl) = self.islands.get(home as usize) else { continue };
            if claim[home as usize].is_none() && !blocked[home as usize] {
                claim[home as usize] = Some(pid);
            }
            let mut q = VecDeque::new();
            let (ax, ay) = isl.anchor;
            q.push_back((ax, ay));
            let mut seen = vec![false; self.cells.len()];
            seen[(ay * w + ax) as usize] = true;
            while let Some((x, y)) = q.pop_front() {
                reached[(y * w + x) as usize] |= bit(pid);
                for (dx, dy) in DIRS {
                    let (nx, ny) = (x + dx, y + dy);
                    if !self.in_bounds(nx, ny) || seen[(ny * w + nx) as usize] {
                        continue;
                    }
                    let passable = match self.cells[(ny * w + nx) as usize].ground {
                        Ground::Sky => false,
                        Ground::Bridge(o) | Ground::Platform(o) => o == pid,
                        Ground::Island(i) => {
                            // Ground of its own to whoever lives there or
                            // has an Outpost there, whoever holds it.
                            let i = i as usize;
                            let foothold = self.islands[i].home_of == Some(pid) || outposts[i].contains_key(&pid);
                            match claim[i] {
                                None if blocked[i] => foothold,
                                None => {
                                    claim[i] = Some(pid);
                                    true
                                }
                                Some(o) => o == pid || foothold,
                            }
                        }
                    };
                    if passable {
                        seen[(ny * w + nx) as usize] = true;
                        q.push_back((nx, ny));
                    }
                }
            }
        }
        for (i, isl) in self.islands.iter_mut().enumerate() {
            if isl.owner != claim[i] {
                if let Some(p) = claim[i] {
                    self.events.push(Event::IslandClaimed { island: i as u16, player: p });
                }
                isl.owner = claim[i];
            }
        }
        // The bridges of a player who is out fall; buildings on them go
        // down too. A cut bridge is left to the bridge scan.
        let alive: Vec<PlayerId> = self.players.iter().filter(|p| p.alive).map(|p| p.id).collect();
        let mut fallen = Vec::new();
        for y in 0..self.height {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if let Ground::Bridge(o) = self.cells[i].ground {
                    if !alive.contains(&o) {
                        self.cells[i].ground = Ground::Sky;
                        self.cells[i].bridge_hp = 0;
                        fallen.push((x, y));
                    }
                }
            }
        }
        for (x, y) in &fallen {
            self.events.push(Event::BridgeFell { x: *x, y: *y });
        }
        let doomed: Vec<EntityId> = self
            .entities
            .values()
            .filter(|e| {
                let Some(o) = e.owner else { return false };
                if !self.player(o).is_some_and(|p| p.alive) {
                    return false;
                }
                // Walkers go anywhere there is ground, and fall with it;
                // balloons and captive Priests (who go with their
                // carrier) do not.
                if let Some(r) = self.rules.get(&e.type_name).filter(|r| r.walker) {
                    return !r.flies && e.held_by.is_none() && self.cells[(e.y * w + e.x) as usize].ground == Ground::Sky;
                }
                // A building stands if any footprint cell is reached, or it
                // rests on its own platform touching reached ground, or on
                // a cut bridge the scan has not brought down yet.
                let mut ok = false;
                let hangs = |i: usize| matches!(self.cells[i].ground, Ground::Bridge(_));
                for cy in e.y..e.y + e.foot_y {
                    for cx in e.x..e.x + e.foot_x {
                        let i = (cy * w + cx) as usize;
                        if reached[i] & bit(o) != 0 || hangs(i) {
                            ok = true;
                        }
                        for (dx, dy) in DIRS {
                            let (nx, ny) = (cx + dx, cy + dy);
                            if self.in_bounds(nx, ny) && (reached[(ny * w + nx) as usize] & bit(o) != 0 || hangs((ny * w + nx) as usize)) {
                                ok = true;
                            }
                        }
                    }
                }
                !ok
            })
            .map(|e| e.id)
            .collect();
        for id in doomed {
            if let Some(e) = self.entities.get(&id) {
                let (t, o) = (e.type_name.clone(), e.owner);
                self.destroyed_worth(&t, o, None);
            }
            self.remove_entity(id);
        }
        if !fallen.is_empty() {
            self.territory_dirty = true;
        }
    }

    /// Geysers touching a player's territory (their crystals can be
    /// walked home).
    pub fn attached_geysers(&self, player: PlayerId) -> usize {
        self.entities
            .values()
            .filter(|e| self.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Geyser))
            .filter(|e| self.geyser_owner(e) == Some(player))
            .count()
    }

    pub fn geyser_owner(&self, e: &Entity) -> Option<PlayerId> {
        let mut counts: BTreeMap<PlayerId, u32> = BTreeMap::new();
        for cy in e.y - 1..=e.y + e.foot_y {
            for cx in e.x - 1..=e.x + e.foot_x {
                let inside = cx >= e.x && cy >= e.y && cx < e.x + e.foot_x && cy < e.y + e.foot_y;
                if !inside {
                    if let Some(o) = self.cell_owner(cx, cy) {
                        *counts.entry(o).or_default() += 1;
                    }
                }
            }
        }
        counts.into_iter().max_by_key(|&(p, n)| (n, std::cmp::Reverse(p))).map(|(p, _)| p)
    }

    /// Whether walker `me` may stand on a cell: ground that is no edge farm
    /// (for a balloon, anywhere on the board), and nothing there but other
    /// walkers or a piece they cross there.
    pub fn walkable(&self, x: i32, y: i32, me: EntityId) -> bool {
        let Some(c) = self.cell(x, y) else { return false };
        if self.flies(me) {
            return true;
        }
        c.ground != Ground::Sky && !c.farm && c.occupant.is_none_or(|o| o == me || self.is_walker(o) || self.crossable(o, x, y))
    }

    /// Whether walkers cross piece `id` at (x, y) (`footprintFlags`, which `place` writes into the terrain the path search
    /// reads): see [`Crossing`].
    pub fn crossable(&self, id: EntityId, x: i32, y: i32) -> bool {
        let Some(b) = self.entities.get(&id) else { return false };
        let Some(r) = self.rules.get(&b.type_name) else { return false };
        match r.crossing {
            Crossing::Open => true,
            Crossing::Shut => false,
            Crossing::Ring => {
                let (left, top) = (b.x, b.y);
                let (right, bottom) = (b.x + b.foot_x - 1, b.y + b.foot_y - 1);
                let edge = x == left || x == right || y == top || y == bottom;
                // The Altar's (`dais`) way in: its middle column, from the
                // top edge to the centre.
                let lane = r.kind == Kind::Altar && x * 2 - left == right && (y - top) * 2 <= bottom - top;
                edge || lane
            }
        }
    }

    /// The walker standing on (or stepping into) a cell: the occupant, or
    /// for a piece walkers cross, the one on it.
    pub fn walker_at(&self, x: i32, y: i32) -> Option<EntityId> {
        let c = self.cell(x, y)?;
        match c.occupant {
            Some(o) if !self.is_walker(o) => c.walker,
            o => o,
        }
    }

    fn set_walker_at(&mut self, x: i32, y: i32, id: Option<EntityId>) {
        let crossed = self.cell(x, y).and_then(|c| c.occupant).is_some_and(|o| !self.is_walker(o));
        let c = self.cell_mut(x, y);
        if crossed {
            c.walker = id;
        } else {
            c.occupant = id;
        }
    }

    /// Cells a route takes only when there is no other way as short
    /// (`ns_path_prefer_unbuilt`, always on): `place` marks the ground of the side columns, less the corners, of
    /// a Temple, Workshop, emplacement, Altar, geyser or Residence that
    /// stands on island ground (`DAT_00583188`, an `isle` at its
    /// position), and `TraceTerrain` costs a step there 30
    /// more.
    fn built_sides(&self) -> HashSet<(i32, i32)> {
        let mut marked = HashSet::new();
        let island = |x: i32, y: i32| self.cell(x, y).is_some_and(|c| matches!(c.ground, Ground::Island(_)));
        for e in self.entities.values().filter(|e| e.held_by.is_none()) {
            if !self.rules.get(&e.type_name).is_some_and(|r| r.crossing == Crossing::Ring && !r.walker) {
                continue;
            }
            let (right, bottom) = (e.x + e.foot_x - 1, e.y + e.foot_y - 1);
            if !island(right, bottom) {
                continue;
            }
            for y in e.y + 1..bottom {
                for x in [e.x, right] {
                    if island(x, y) {
                        marked.insert((x, y));
                    }
                }
            }
        }
        marked
    }

    fn rules_of(&self, id: EntityId) -> Option<&UnitRules> {
        self.entities.get(&id).and_then(|e| self.rules.get(&e.type_name))
    }

    fn flies(&self, id: EntityId) -> bool {
        self.rules_of(id).is_some_and(|r| r.flies)
    }

    fn is_walker(&self, id: EntityId) -> bool {
        self.rules_of(id).is_some_and(|r| r.walker)
    }

    /// A walker may step into the cell now: nobody stands there or is
    /// stepping into it.
    fn free_for(&self, x: i32, y: i32, me: EntityId) -> bool {
        self.walkable(x, y, me) && (self.flies(me) || self.walker_at(x, y).is_none_or(|o| o == me))
    }

    /// A bridge cell shot below half its strength.
    pub fn cracked(&self, x: i32, y: i32) -> bool {
        self.cell(x, y).is_some_and(|c| matches!(c.ground, Ground::Bridge(_)) && c.bridge_hp < CRACKED)
    }

    /// A bridge cell at strength level 5 or less, where `adjust` moves a
    /// standing Priest or Crystal Crab off.
    pub fn dangerous(&self, x: i32, y: i32) -> bool {
        self.cell(x, y).is_some_and(|c| matches!(c.ground, Ground::Bridge(_)) && c.bridge_hp < CRACKED + BRIDGE_LEVEL)
    }

    /// The entity on a cell.
    pub fn entity_at(&self, x: i32, y: i32) -> Option<EntityId> {
        self.cell(x, y).and_then(|c| c.occupant)
    }

    /// `player`'s walker `id`, free to take orders.
    fn walker_of(&self, player: PlayerId, id: EntityId) -> Option<&Entity> {
        let e = self.entities.get(&id)?;
        let ok = e.owner == Some(player)
            && e.held_by.is_none()
            && e.complete()
            && self.is_walker(id)
            && self.player(player).is_some_and(|p| p.alive);
        ok.then_some(e)
    }

    /// The way from (x, y) to the nearest cell `goal` accepts, as the
    /// original routes it ([`World::search`]), next cell last; `None` when
    /// there is none.
    /// A careful walker keeps off cracked bridges.
    pub(crate) fn find_path(&self, me: EntityId, x: i32, y: i32, goal: &dyn Fn(i32, i32) -> bool) -> Option<Vec<(i32, i32)>> {
        let careful = self.rules_of(me).is_some_and(|r| r.careful && !r.flies);
        self.search(me, x, y, goal, careful, None)
    }

    /// The original's route (`path.cpp`): a search four ways
    /// from the destination numbers every cell by its distance, and the
    /// walker follows the numbers down, by preference diagonally (both
    /// sides of a diagonal step must be on the way too), then straight on,
    /// then turning. The destination is the nearest cell `goal` accepts.
    pub(crate) fn search(&self, me: EntityId, x: i32, y: i32, goal: &dyn Fn(i32, i32) -> bool, careful: bool, avoid: Option<(i32, i32)>) -> Option<Vec<(i32, i32)>> {
        if goal(x, y) {
            return Some(Vec::new());
        }
        let w = self.width;
        // Those that move off dangerous bridges keep off them; the other
        // careful walkers keep off cracked ones.
        let shuns = |cx: i32, cy: i32| if self.rules_of(me).is_some_and(|r| r.evacuates) { self.dangerous(cx, cy) } else { self.cracked(cx, cy) };
        let ok = |cx: i32, cy: i32| (cx, cy) == (x, y) || self.walkable(cx, cy, me) && Some((cx, cy)) != avoid && !(careful && shuns(cx, cy));
        // Steps follow the surfaces' connections; a bridge tile's frame
        // shows no corners, so nobody steps diagonally on, off or past one.
        let flies = self.flies(me);
        let joins = |a: (i32, i32), b: (i32, i32)| flies || self.step_joins(a, b);
        let on_bridge = |cx: i32, cy: i32| !flies && self.cell(cx, cy).is_some_and(|c| matches!(c.ground, Ground::Bridge(_)));
        // Orthogonal steps in the original's search order: N, E, S, W.
        const ORTHO: [usize; 4] = [0, 2, 4, 6];
        let bfs = |from: (i32, i32), stop: &dyn Fn(i32, i32) -> bool| -> (Vec<u32>, Option<(i32, i32)>) {
            let mut dist = vec![u32::MAX; self.cells.len()];
            dist[(from.1 * w + from.0) as usize] = 0;
            let mut q = VecDeque::from([from]);
            while let Some((cx, cy)) = q.pop_front() {
                if (cx, cy) != from && stop(cx, cy) {
                    return (dist, Some((cx, cy)));
                }
                let d = dist[(cy * w + cx) as usize];
                for &k in &ORTHO {
                    let (nx, ny) = (cx + STEPS[k].0, cy + STEPS[k].1);
                    if !self.in_bounds(nx, ny) || dist[(ny * w + nx) as usize] != u32::MAX || !ok(nx, ny) || !joins((cx, cy), (nx, ny)) {
                        continue;
                    }
                    dist[(ny * w + nx) as usize] = d + 1;
                    q.push_back((nx, ny));
                }
            }
            (dist, None)
        };
        // The nearest destination ...
        let (_, dest) = bfs((x, y), goal);
        let dest = dest?;
        // ... numbers the cells back to the walker ...
        let (dist, _) = bfs(dest, &|cx, cy| (cx, cy) == (x, y));
        let at = |cx: i32, cy: i32| if self.in_bounds(cx, cy) { dist[(cy * w + cx) as usize] } else { u32::MAX };
        // ... which follows them down (`TraceTerrain`).
        let built = self.built_sides();
        let (mut cx, mut cy) = (x, y);
        let mut heading: Option<usize> = None;
        let mut path = Vec::new();
        while at(cx, cy) > 0 {
            let d = at(cx, cy);
            let mut sides = 0u8;
            let mut best: Option<(i32, usize)> = None;
            for k in [0, 2, 4, 6, 1, 3, 5, 7] {
                let (nx, ny) = (cx + STEPS[k].0, cy + STEPS[k].1);
                let m = at(nx, ny);
                let diagonal = k % 2 == 1;
                let wanted = if diagonal { d >= 2 && m == d - 2 } else { m == d - 1 };
                if !wanted || !ok(nx, ny) || !diagonal && !joins((cx, cy), (nx, ny)) {
                    continue;
                }
                if diagonal && (sides >> (k - 1) & 1 == 0 || sides >> ((k + 1) % 8) & 1 == 0) {
                    continue;
                }
                if diagonal {
                    let (ax, ay) = (cx + STEPS[k - 1].0, cy + STEPS[k - 1].1);
                    let (bx, by) = (cx + STEPS[(k + 1) % 8].0, cy + STEPS[(k + 1) % 8].1);
                    if on_bridge(cx, cy) || on_bridge(nx, ny) || on_bridge(ax, ay) || on_bridge(bx, by) {
                        continue;
                    }
                }
                let mut value = if heading == Some(k) { 10 } else { 15 };
                if diagonal {
                    value -= 10;
                }
                if built.contains(&(nx, ny)) {
                    value += 30;
                }
                if best.is_none_or(|(b, _)| value < b) {
                    best = Some((value, k));
                }
                sides |= 1 << k;
            }
            let (_, k) = best?;
            heading = Some(k);
            cx += STEPS[k].0;
            cy += STEPS[k].1;
            path.push((cx, cy));
        }
        path.reverse();
        Some(path)
    }

    /// Cells next to an entity's footprint (8 ways), or on it for a
    /// one-cell crystal.
    fn beside(&self, id: EntityId) -> impl Fn(i32, i32) -> bool {
        let r = self.entities.get(&id).map(|e| (e.x, e.y, e.foot_x, e.foot_y));
        move |x, y| match r {
            Some((ex, ey, fx, fy)) => x >= ex - 1 && y >= ey - 1 && x <= ex + fx && y <= ey + fy,
            None => false,
        }
    }

    /// The cell a carrier at (x, y) walks to at `target`, a geyser or a
    /// home (`CarrierType::goToGeyser` and `goToHome`): the middle of the side of its footprint that faces
    /// the carrier (`BoardCoordRect::getClosestPoint`: the
    /// way from the carrier to the footprint's centre, the farther axis
    /// deciding and north or south on a tie, turned round;
    /// `getCenterOfSide`), rounded up to a cell, on the
    /// footprint's walkable edge.
    /// An Altar's platform, where a captive is chained: its position (the
    /// footprint's last cell) less three cells each way
    /// (`DaisType::getPlatformPos`, 3.0),
    /// the centre of its seven by seven, at the end of its way in.
    pub fn platform(&self, altar: EntityId) -> Option<(i32, i32)> {
        let a = self.entities.get(&altar)?;
        Some((a.x + a.foot_x - 1 - 3, a.y + a.foot_y - 1 - 3))
    }

    pub fn facing_side(&self, target: EntityId, x: i32, y: i32) -> Option<(i32, i32)> {
        let t = self.entities.get(&target)?;
        let (x0, y0, x1, y1) = (t.x, t.y, t.x + t.foot_x - 1, t.y + t.foot_y - 1);
        // From the carrier to the centre, in half cells.
        let (dx, dy) = (x0 + x1 - 2 * x, y0 + y1 - 2 * y);
        let (mx, my) = (x0 + (x1 - x0 + 1) / 2, y0 + (y1 - y0 + 1) / 2);
        Some(if dx.abs() > dy.abs() {
            if dx > 0 { (x0, my) } else { (x1, my) }
        } else if dy > 0 {
            (mx, y0)
        } else {
            (mx, y1)
        })
    }

    /// Whether walker `id` has a way to the side of `target`.
    pub fn can_reach(&self, id: EntityId, target: EntityId) -> bool {
        let Some(e) = self.entities.get(&id) else { return false };
        let near = self.beside(target);
        self.find_path(id, e.x, e.y, &near).is_some()
    }

    /// A finished Temple of `player`.
    pub fn is_temple_of(&self, player: PlayerId, e: &Entity) -> bool {
        e.owner == Some(player) && e.complete() && self.rules.get(&e.type_name).is_some_and(|r| r.temple)
    }

    /// A finished Altar of `player`.
    pub fn is_altar_of(&self, player: PlayerId, e: &Entity) -> bool {
        e.owner == Some(player) && e.complete() && self.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Altar)
    }

    /// Whether `e` takes `player`'s crystals in: a finished Temple, or,
    /// for a player without one (the port's skirmish homes), the altar.
    pub fn takes_crystals(&self, player: PlayerId, e: &Entity) -> bool {
        self.is_temple_of(player, e)
            || e.owner == Some(player) && e.complete() && self.rules.get(&e.type_name).is_some_and(|r| r.outpost)
            || self.is_altar_of(player, e) && !self.entities.values().any(|t| self.is_temple_of(player, t))
    }

    /// Where the Altar's Priest chants for its next rune, while a captive
    /// is chained there and runes are still to come (see [`CHANT_CELLS`]).
    pub fn chant_cell(&self, altar: EntityId) -> Option<(i32, i32)> {
        let a = self.entities.get(&altar)?;
        if a.runes >= RUNES || !self.entities.values().any(|c| c.held_by == Some(altar)) {
            return None;
        }
        let (dx, dy) = CHANT_CELLS[a.runes as usize];
        Some((a.x + dx * (a.foot_x - 1) / 6, a.y + dy * (a.foot_y - 1) / 6))
    }

    /// Ticks a rune takes to raise at `altar` (see [`RUNE_SECONDS`]): the
    /// port's players are logged in for as long as they play.
    pub fn rune_ticks(&self, _altar: EntityId) -> i64 {
        TICK_HZ * if self.multiplayer { RUNE_SECONDS_ONLINE } else { RUNE_SECONDS }
    }

    /// An Altar's Sacrifice is over, or never begun.
    fn end_rite(&mut self, altar: EntityId) {
        let Some(a) = self.entities.get_mut(&altar) else { return };
        a.ritual = 0;
        a.runes = 0;
        a.stage = 0;
        a.rune_since = 0;
        // The runes go.
        let runes: Vec<u32> = a.more_records.drain(1.min(a.more_records.len())..).collect();
        for r in runes {
            self.give_record(r);
        }
    }

    /// `player`'s Priest stands at the Altar's place for its next rune.
    pub fn priest_chanting(&self, player: PlayerId, altar: EntityId) -> bool {
        let Some(c) = self.chant_cell(altar) else { return false };
        self.entities.values().any(|p| {
            p.owner == Some(player)
                && !p.stunned
                && p.held_by.is_none()
                && !p.moving()
                && (p.x, p.y) == c
                && self.rules.get(&p.type_name).is_some_and(|r| r.kind == Kind::Priest)
        })
    }

    /// `player`'s Priest, free and standing still beside `target`.
    pub fn priest_beside(&self, player: PlayerId, target: EntityId) -> bool {
        let near = self.beside(target);
        self.entities.values().any(|p| {
            p.owner == Some(player)
                && !p.stunned
                && p.held_by.is_none()
                && !p.moving()
                && near(p.x, p.y)
                && self.rules.get(&p.type_name).is_some_and(|r| r.kind == Kind::Priest)
        })
    }

    /// The Altar a captive Priest is chained to.
    pub fn chained_to(&self, priest: &Entity) -> Option<EntityId> {
        priest.held_by.filter(|a| self.rules_of(*a).is_some_and(|r| r.kind == Kind::Altar))
    }
    /// Storm Power in one crystal (`nugget.type`'s `cost`).
    pub fn crystal_value(&self) -> i64 {
        self.rules.get("nugget").map_or(200, |r| r.cost.max(1))
    }

    /// Storm Power a geyser holds before it is empty (`geyser.type`'s
    /// `cost`, or the battle's `geyserYield` option).
    pub fn geyser_capacity(&self) -> i64 {
        if self.geyser_yield > 0 {
            self.geyser_yield
        } else {
            self.rules.get("geyser").map_or(2000, |r| r.cost.max(1))
        }
    }

    /// Storm Power still in a geyser.
    pub fn geyser_left(&self, id: EntityId) -> i64 {
        (self.geyser_capacity() - self.geyser_paid.get(&id).copied().unwrap_or(0)).max(0)
    }

    /// The Priest and the transports: they walk their errands and carry
    /// Storm Crystals from the geysers to the Temple, which turns them
    /// into Storm Power (`help.english`, "Acquiring Storm Power"). A
    /// walker on a geyser's errand loops until it is empty, then goes on
    /// to the nearest geyser with crystals left. Walkers wait for each
    /// other and go round; the careful ones step off cracked bridges.
    fn walkers(&mut self) {
        let ids: Vec<EntityId> = self
            .entities
            .values()
            .filter(|e| e.held_by.is_none() && !e.stunned && e.complete() && e.casting <= 0 && e.paralyzed_until <= self.tick)
            .filter(|e| self.rules.get(&e.type_name).is_some_and(|r| r.walker))
            .map(|e| e.id)
            .collect();
        for id in ids {
            self.walker_step(id);
        }
    }

    fn walker_step(&mut self, id: EntityId) {
        let Some(e) = self.entities.get(&id) else { return };
        let Some(owner) = e.owner else { return };
        if e.held_by.is_some() || e.stunned {
            return;
        }
        let Some(r) = self.rules.get(&e.type_name).cloned() else { return };
        let speed = r.speed.max(1);
        let (x, y, job, cargo, rider) = (e.x, e.y, e.job, e.cargo > 0, e.rider);
        if e.wait > 0 {
            self.entities.get_mut(&id).unwrap().wait -= 1;
            return;
        }
        let geyser = |w: &World, g: EntityId| w.rules_of(g).is_some_and(|r| r.kind == Kind::Geyser);

        // Between cells: walk on.
        if let Some(&(nx, ny)) = e.path.last() {
            let (dx, dy) = (nx - x, ny - y);
            if e.progress == 0 {
                // Setting out: the way must still be there ...
                let off_cracked = self.cracked(x, y);
                if !self.walkable(nx, ny, id) || r.careful && !r.flies && self.cracked(nx, ny) && !off_cracked {
                    self.entities.get_mut(&id).unwrap().path.clear();
                    return;
                }
                // ... and free: wait a moment for whoever is in it, then
                // go round; with no way round (a narrow bridge), squeeze
                // past (`blocked` < 0).
                // A captive's carrier steps onto the Altar's platform,
                // and the Priest onto his rune's place, whoever stands
                // there.
                let platform = matches!(e.job, Job::Imprison(_) | Job::Attend(_)) && e.path.first() == Some(&(nx, ny));
                if !self.free_for(nx, ny, id) && e.blocked >= 0 && !platform {
                    let goal = e.path.first().copied().unwrap();
                    // Somebody stands on the very cell it was sent to:
                    // near enough.
                    let standing = self.entity_at(nx, ny).and_then(|o| self.entities.get(&o)).is_some_and(|o| !o.moving());
                    if (nx, ny) == goal && standing && matches!(e.job, Job::Go(..) | Job::Idle) {
                        let e = self.entities.get_mut(&id).unwrap();
                        e.path.clear();
                        e.job = Job::Idle;
                        e.blocked = 0;
                        return;
                    }
                    let e = self.entities.get_mut(&id).unwrap();
                    e.blocked += 1;
                    e.carry = 0;
                    if e.blocked >= TICK_HZ {
                        e.blocked = 0;
                        let way = self.search(id, x, y, &|cx, cy| (cx, cy) == goal, r.careful && !r.flies && !off_cracked, Some((nx, ny)));
                        let e = self.entities.get_mut(&id).unwrap();
                        match way {
                            Some(p) => e.path = p,
                            // Its last cell taken: choose another.
                            None if (nx, ny) == goal => e.path.clear(),
                            None => e.blocked = -1,
                        }
                    }
                    return;
                }
                // Turn toward it (`turningSpeed`), an eighth at a time.
                let want = STEPS.iter().position(|&d| d == (dx, dy)).unwrap_or(0) as u8;
                let e = self.entities.get_mut(&id).unwrap();
                if e.facing != want {
                    // A turn spends the time left over.
                    e.carry = 0;
                }
                if e.facing != want && r.turn > 0 {
                    e.turn += r.turn;
                    if e.turn >= 45_000 {
                        e.turn -= 45_000;
                        let cw = (want + 8 - e.facing) % 8;
                        e.facing = if cw <= 4 { (e.facing + 1) % 8 } else { (e.facing + 7) % 8 };
                    }
                    return;
                }
                e.turn = 0;
                e.facing = want;
                e.blocked = 0;
                if !r.flies && self.in_bounds(nx, ny) && self.walker_at(nx, ny).is_none() {
                    self.set_walker_at(nx, ny, Some(id));
                }
            } else if !r.flies && r.careful && self.cell(nx, ny).is_some_and(|c| c.ground == Ground::Sky) {
                // The bridge ahead fell: back to the cell it left.
                if self.walker_at(nx, ny) == Some(id) {
                    self.set_walker_at(nx, ny, None);
                }
                let e = self.entities.get_mut(&id).unwrap();
                e.path.clear();
                e.progress = 0;
                return;
            }
            let len = step_len(dx as i64, dy as i64);
            let e = self.entities.get_mut(&id).unwrap();
            e.progress += speed + std::mem::take(&mut e.carry);
            if e.progress < len {
                return;
            }
            e.carry = (e.progress - len).min(speed);
            e.progress = 0;
            e.path.pop();
            if e.path.is_empty() {
                e.carry = 0;
            }
            e.x = nx;
            e.y = ny;
            if !r.flies {
                // The cell left goes to whoever squeezed onto it.
                if self.walker_at(x, y) == Some(id) {
                    let other = self.entities.values().find(|o| o.id != id && (o.x, o.y) == (x, y) && o.held_by.is_none() && !self.flies(o.id) && self.is_walker(o.id)).map(|o| o.id);
                    self.set_walker_at(x, y, other);
                }
                if self.in_bounds(nx, ny) && self.walker_at(nx, ny).is_none() {
                    self.set_walker_at(nx, ny, Some(id));
                }
            }
            if let Some(p) = rider.and_then(|p| self.entities.get_mut(&p)) {
                p.x = nx;
                p.y = ny;
            }
            // Walked off the edge (a Golem on a broken bridge): it falls.
            if !r.flies && self.cell(nx, ny).is_some_and(|c| c.ground == Ground::Sky) {
                self.destroyed_worth(&r.name, Some(owner), None);
                self.remove_entity(id);
            }
            return;
        }

        // Standing on a dangerous bridge, the Priest and the Crystal Crab
        // first move to a safer cell.
        if r.evacuates && !r.flies && self.dangerous(x, y) {
            if let Some(path) = self.search(id, x, y, &|cx, cy| !self.dangerous(cx, cy) && self.free_for(cx, cy, id), false, None) {
                self.entities.get_mut(&id).unwrap().path = path;
            }
            return;
        }

        // On a cell: is the errand done here, and where next?
        let temple = |w: &World| -> Box<dyn Fn(i32, i32) -> bool> {
            let temples: Vec<Box<dyn Fn(i32, i32) -> bool>> = w
                .entities
                .values()
                .filter(|t| w.takes_crystals(owner, t))
                .map(|t| Box::new(w.beside(t.id)) as Box<dyn Fn(i32, i32) -> bool>)
                .collect();
            Box::new(move |x, y| temples.iter().any(|f| f(x, y)))
        };
        let idle = |w: &mut World| w.entities.get_mut(&id).unwrap().job = Job::Idle;
        // The cell a carrier makes for: at a geyser or home the middle of
        // the side facing it (see [`World::facing_side`]); a crystal, an
        // Obelisk or a fallen Priest, its own cell; an Altar, its platform (`handleRequestMoveCarrier`: a pickup there, `getPickupableSid` genus
        // 0x20A000, and the path goes to the point itself).
        let mut aim: Option<(i32, i32)> = None;
        let goal: Box<dyn Fn(i32, i32) -> bool> = match job {
            Job::Idle => return,
            Job::Go(tx, ty) => {
                if (x, y) == (tx, ty) {
                    return idle(self);
                }
                Box::new(move |x, y| (x, y) == (tx, ty))
            }
            Job::Harvest(_) | Job::Fetch(_) | Job::Deliver if cargo => {
                let at_temple = temple(self);
                if at_temple(x, y) {
                    let e = self.entities.get_mut(&id).unwrap();
                    let amount = std::mem::take(&mut e.cargo);
                    e.wait = DWELL;
                    if !matches!(job, Job::Harvest(_)) {
                        e.job = Job::Idle;
                    }
                    if let Some(p) = self.player_mut(owner) {
                        p.storm_power += amount;
                    }
                    self.events.push(Event::CrystalDelivered { player: owner, amount });
                    return;
                }
                // The nearest home by the point it would walk to
                // (`returnToNearestStormpowerCollector`,
                // and `SidList::getNearest`).
                aim = self
                    .entities
                    .values()
                    .filter(|t| self.takes_crystals(owner, t))
                    .filter_map(|t| self.facing_side(t.id, x, y))
                    .min_by_key(|&(cx, cy)| ((cx - x) * (cx - x) + (cy - y) * (cy - y), cy, cx));
                at_temple
            }
            Job::Deliver => return idle(self),
            Job::Read(o) => {
                if self.rules_of(o).is_none_or(|r| r.kind != Kind::Obelisk) {
                    return idle(self);
                }
                let near = self.beside(o);
                if near(x, y) {
                    let spell = self.entities[&o].spell.clone().unwrap_or_else(|| "bombExplodeSmall".into());
                    self.remove_quietly(o);
                    let e = self.entities.get_mut(&id).unwrap();
                    e.spell = Some(spell.clone());
                    e.job = Job::Idle;
                    e.wait = DWELL;
                    self.events.push(Event::SpellLearned { id, spell });
                    return;
                }
                aim = self.entities.get(&o).map(|t| (t.x, t.y));
                Box::new(near)
            }
            Job::Fetch(n) => {
                if self.rules_of(n).is_none_or(|r| r.kind != Kind::Nugget) {
                    return idle(self);
                }
                let near = self.beside(n);
                if near(x, y) {
                    let worth = self.entities[&n].cargo;
                    self.remove_quietly(n);
                    let amount = if worth > 0 { worth } else { self.crystal_value() };
                    let e = self.entities.get_mut(&id).unwrap();
                    e.cargo = amount;
                    e.job = Job::Deliver;
                    e.wait = DWELL;
                    self.events.push(Event::CrystalTaken { id });
                    return;
                }
                aim = self.entities.get(&n).map(|t| (t.x, t.y));
                Box::new(near)
            }
            Job::Harvest(g) => {
                // An empty or lost geyser: on to the nearest with crystals.
                if !geyser(self, g) || self.geyser_left(g) <= 0 {
                    let full: Vec<EntityId> = self.entities.values().filter(|t| geyser(self, t.id) && self.geyser_left(t.id) > 0).map(|t| t.id).collect();
                    let near: Vec<_> = full.iter().map(|&t| (t, self.beside(t))).collect();
                    let next = self
                        .find_path(id, x, y, &|cx, cy| near.iter().any(|(_, f)| f(cx, cy)))
                        .and_then(|p| {
                            let (ex, ey) = p.first().copied().unwrap_or((x, y));
                            near.iter().find(|(_, f)| f(ex, ey)).map(|(t, _)| *t)
                        });
                    self.entities.get_mut(&id).unwrap().job = next.map_or(Job::Idle, Job::Harvest);
                    return;
                }
                let near = self.beside(g);
                if near(x, y) {
                    let take = self.crystal_value().min(self.geyser_left(g));
                    *self.geyser_paid.entry(g).or_default() += take;
                    let e = self.entities.get_mut(&id).unwrap();
                    e.cargo = take;
                    e.wait = DWELL;
                    self.events.push(Event::CrystalTaken { id });
                    if self.geyser_left(g) <= 0 {
                        self.empty_geyser(g);
                    }
                    return;
                }
                aim = self.facing_side(g, x, y);
                Box::new(near)
            }
            Job::Capture(p) => {
                let ok = rider.is_none()
                    && !cargo
                    && self.entities.get(&p).is_some_and(|t| t.stunned && t.held_by.is_none() && t.owner.is_some_and(|o| self.is_enemy(owner, o)));
                if !ok {
                    return idle(self);
                }
                let near = self.beside(p);
                if near(x, y) {
                    let pe = self.entities[&p].clone();
                    self.vacate(&pe);
                    self.forget_cells(p);
                    let t = self.entities.get_mut(&p).unwrap();
                    t.held_by = Some(id);
                    t.x = x;
                    t.y = y;
                    let e = self.entities.get_mut(&id).unwrap();
                    e.rider = Some(p);
                    e.job = Job::Imprison(None);
                    e.wait = DWELL;
                    self.events.push(Event::Captured { priest: p, by: id });
                    return;
                }
                aim = self.entities.get(&p).map(|t| (t.x, t.y));
                Box::new(near)
            }
            Job::Imprison(ordered) => {
                let Some(p) = rider else { return idle(self) };
                // Own finished Altars with nobody chained in them.
                let altars: Vec<EntityId> = self
                    .entities
                    .values()
                    .filter(|a| self.is_altar_of(owner, a) && !self.entities.values().any(|c| c.held_by == Some(a.id)))
                    .map(|a| a.id)
                    .collect();
                // A click on an Altar is moved to its platform
                // (`CarrierType::getBestAction`), and the
                // captive is chained where the carrier's path ends on it
                // (`notifyEndOfPath`, `DaisType::onPlatform`).
                if let Some(&a) = altars.iter().find(|&&a| self.platform(a) == Some((x, y))) {
                    let t = self.entities.get_mut(&p).unwrap();
                    t.held_by = Some(a);
                    t.x = x;
                    t.y = y;
                    self.end_rite(a);
                    // The port's: the carrier walks back out up the way in,
                    // to the cell above the Altar's top edge, leaving the
                    // captive alone on the platform (and the Altar to
                    // be clicked).
                    let out = self.entities.get(&a).map(|a| (x, a.y - 1)).filter(|&(ox, oy)| self.walkable(ox, oy, id));
                    let e = self.entities.get_mut(&id).unwrap();
                    e.rider = None;
                    e.job = out.map_or(Job::Idle, |(ox, oy)| Job::Go(ox, oy));
                    e.wait = DWELL;
                    self.events.push(Event::Chained { priest: p, altar: a });
                    return;
                }
                let target = match ordered {
                    Some(a) if altars.contains(&a) => Some(a),
                    Some(_) => return idle(self),
                    // The port's: the nearest free Altar by its platform.
                    None => altars.iter().copied().min_by_key(|&a| {
                        let (cx, cy) = self.platform(a).unwrap_or((x, y));
                        ((cx - x) * (cx - x) + (cy - y) * (cy - y), cy, cx)
                    }),
                };
                let Some(c) = target.and_then(|a| self.platform(a)) else { return idle(self) };
                aim = Some(c);
                Box::new(move |x, y| (x, y) == c)
            }
            Job::Attend(t) | Job::Construct(t) => {
                let gone = match job {
                    Job::Attend(_) => self.rules_of(t).is_none_or(|r| r.kind != Kind::Altar),
                    _ => self.entities.get(&t).is_none_or(|b| b.complete()),
                };
                if gone {
                    return idle(self);
                }
                // At a Sacrifice, the place for the next rune.
                if let Some(c) = matches!(job, Job::Attend(_)).then(|| self.chant_cell(t)).flatten() {
                    if (x, y) == c {
                        return;
                    }
                    Box::new(move |x, y| (x, y) == c)
                } else {
                    let near = self.beside(t);
                    if near(x, y) {
                        return;
                    }
                    Box::new(near)
                }
            }
        };
        // Look for a way now and then, not every tick.
        if self.entities[&id].cooldown > 0 {
            self.entities.get_mut(&id).unwrap().cooldown -= 1;
            return;
        }
        // Beside a building, any free cell does; a cell asked for is
        // walked to even while someone else stands there.
        // So are an Altar's platform, for a captive brought in, and the
        // Priest's place for the next rune.
        let chanting = matches!(job, Job::Attend(t) if self.chant_cell(t).is_some());
        let exact = matches!(job, Job::Go(..) | Job::Imprison(_)) || chanting;
        let free = |cx: i32, cy: i32| exact || r.flies || self.walker_at(cx, cy).is_none_or(|o| o == id);
        // A carrier makes for its cell; should someone stand there or it
        // be out of reach, any free cell beside does (the original's
        // walkers share cells).
        let way = aim
            .filter(|&t| goal(t.0, t.1))
            .and_then(|t| self.find_path(id, x, y, &|cx, cy| (cx, cy) == t && free(cx, cy)))
            .or_else(|| self.find_path(id, x, y, &|cx, cy| goal(cx, cy) && free(cx, cy)));
        match way {
            Some(path) => self.entities.get_mut(&id).unwrap().path = path,
            // A Priest with no way to his rune's place says so and stops,
            // rather than stand there looking again and again.
            None if chanting => {
                self.entities.get_mut(&id).unwrap().job = Job::Idle;
                self.events.push(Event::Rejected { player: owner, reason: "Your Priest can't reach his place at the Altar".into() });
            }
            None => self.entities.get_mut(&id).unwrap().cooldown = TICK_HZ,
        }
    }

    /// Priests heal (when not captive), and get up again at half health
    /// while their side has a Temple; without one, a Priest stays down
    /// just short of it (`specialPriestSetHitPoints`,
    /// which reads the player's Temple record, +0x74). A captive's sacrifice
    /// goes on while the Altar's own Priest chants: five runes, each after
    /// his chant at its place on the Altar's ring, which he walks round
    /// to ([`CHANT_CELLS`]); then the fire burns on by itself, and the
    /// captive's side is out. Should that Priest be immobilized
    /// meanwhile, the captive escapes.
    fn priests(&mut self) {
        let rules = self.rules.clone();
        let priests: Vec<EntityId> =
            self.entities.values().filter(|e| rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Priest)).map(|e| e.id).collect();
        for &id in &priests {
            let e = &self.entities[&id];
            let (Some(o), Some(r)) = (e.owner, rules.get(&e.type_name)) else { continue };
            let max = r.max_hp_milli;
            if e.held_by.is_some() || e.hp >= max && !e.stunned {
                continue;
            }
            let part = max / MILLI / HEAL_PARTS;
            let period = (part * HEAL_SECONDS_PER_HP * TICK_HZ / (max / MILLI).max(1)).max(1);
            if e.age == 0 || e.age as i64 % period != 0 {
                continue;
            }
            let half = max / MILLI / 2 * MILLI;
            let temple = self.entities.values().any(|t| self.is_temple_of(o, t));
            let e = self.entities.get_mut(&id).unwrap();
            let hp = (e.hp + part * MILLI).min(max);
            if e.stunned && hp >= half && !temple {
                continue;
            }
            e.hp = hp;
            if e.stunned && e.hp >= half {
                e.stunned = false;
            }
        }
        let captives: Vec<(EntityId, EntityId)> =
            priests.iter().filter_map(|&p| self.entities.get(&p).and_then(|e| self.chained_to(e)).map(|a| (p, a))).collect();
        for (p, a) in captives {
            let Some(o) = self.entities.get(&a).and_then(|a| a.owner) else { continue };
            let ritual = self.entities[&a].ritual;
            let own_down = self.entities.values().any(|q| q.owner == Some(o) && q.stunned && rules.get(&q.type_name).is_some_and(|r| r.kind == Kind::Priest));
            if ritual > 0 && own_down {
                self.end_rite(a);
                let (x, y, fx, fy) = { let a = &self.entities[&a]; (a.x, a.y, a.foot_x, a.foot_y) };
                self.free_priest(p, x, y, fx, fy);
                continue;
            }
            let chanting = self.priest_chanting(o, a);
            let raise = self.rune_ticks(a);
            let altar = self.entities.get_mut(&a).unwrap();
            if ritual > 0 {
                altar.ritual += 1;
                altar.rune_since += 1;
            }
            if altar.runes < RUNES {
                // He settles at the rune's place; the raising goes on by
                // itself.
                let settle = chant_ticks(altar.runes);
                if altar.stage < settle && !chanting {
                    continue;
                }
                if ritual == 0 {
                    altar.ritual = 1;
                }
                altar.stage += 1;
                if altar.stage == settle {
                    // `buildRune`: the rune is made.
                    let r = self.take_record();
                    let altar = self.entities.get_mut(&a).unwrap();
                    altar.more_records.push(r);
                }
                let altar = self.entities.get_mut(&a).unwrap();
                if altar.stage >= settle + raise {
                    altar.runes += 1;
                    altar.stage = 0;
                    altar.rune_since = 0;
                    let k = altar.runes;
                    self.events.push(Event::Rune { altar: a, n: k as u8 });
                }
                continue;
            }
            if altar.rune_since >= fire_ticks() {
                self.end_rite(a);
                let victim = self.entities[&p].owner;
                self.remove_entity(p);
                if let Some(v) = victim {
                    if self.multiplayer {
                        if let Some(p) = self.player_mut(o) {
                            p.rewards = p.rewards.saturating_add(1);
                            p.gift_altar = Some(a);
                        }
                    }
                    self.events.push(Event::Sacrificed { player: v, by: o });
                }
            }
        }
    }

    /// The buildable units `player` does not know yet.
    fn unknown(&self, player: PlayerId) -> Vec<&UnitRules> {
        let Some(p) = self.player(player).filter(|p| !p.tech.is_empty()) else { return Vec::new() };
        self.rules
            .units
            .values()
            .filter(|r| r.buildable() && r.level > 0 && !self.is_excluded(&r.name) && !p.tech.iter().any(|t| t.eq_ignore_ascii_case(&r.name)))
            .collect()
    }

    /// The level of the Altar `player`'s Sacrifice was made on (1 when it
    /// is gone).
    pub fn gift_altar_level(&self, player: PlayerId) -> u8 {
        self.player(player).and_then(|p| p.gift_altar).and_then(|a| self.entities.get(&a)).map_or(1, |a| a.upgrades + 1)
    }

    /// The Knowledge a Sacrifice may bring `player`: the units of
    /// [`World::sacrifice_list`] he does not know yet.
    pub fn knowledge_choices(&self, player: PlayerId) -> Vec<String> {
        self.sacrifice_list(player).into_iter().filter(|(_, new)| *new).map(|(n, _)| n).collect()
    }

    /// The units the Sacrifice menu lists (`*TECHLIST*`; demo `menuAddSacrificeList` and
    /// `menuAddThemeSacrificeList`): theme by theme (Wind, Rain,
    /// Thunder, Sun), every unit of exactly the level of the Altar the
    /// Sacrifice was made on (`getTechOfTheme` asks for that one level), the Golem left out; those `player` knows already are
    /// listed but cannot be picked (`findContainedType`). With the flag:
    /// not known yet.
    pub fn sacrifice_list(&self, player: PlayerId) -> Vec<(String, bool)> {
        let Some(p) = self.player(player) else { return Vec::new() };
        let tier = self.gift_altar_level(player) as i64;
        let mut c: Vec<&UnitRules> = self
            .rules
            .units
            .values()
            .filter(|r| r.buildable() && r.level == tier && !self.is_excluded(&r.name) && !r.name.eq_ignore_ascii_case("sunWalker"))
            .collect();
        c.sort_by_key(|r| (theme_order(r.theme), r.name.to_ascii_lowercase()));
        c.into_iter().map(|r| (r.name.clone(), !p.tech.iter().any(|t| t.eq_ignore_ascii_case(&r.name)))).collect()
    }

    /// `player` knows every unit there is: the menu offers the next Rank.
    pub fn all_known(&self, player: PlayerId) -> bool {
        self.player(player).is_some_and(|p| !p.tech.is_empty()) && self.unknown(player).is_empty()
    }

    /// The Altar of `player`'s Sacrifice may be upgraded: it stands on his
    /// home island, for only that one goes with him from battle to battle
    /// ("WarnCantUpgradeAltarOffHomeIsland"), and is below the top level.
    pub fn can_upgrade_altar(&self, player: PlayerId) -> bool {
        self.player(player).is_some_and(|p| p.altar_level < MAX_ALTAR) && self.altar_at_home(player)
    }

    /// The Altar of `player`'s last Sacrifice stands on his home island.
    pub fn altar_at_home(&self, player: PlayerId) -> bool {
        let Some(p) = self.player(player) else { return false };
        let Some(a) = p.gift_altar.and_then(|a| self.entities.get(&a)) else { return false };
        matches!(self.cell(a.x, a.y).map(|c| c.ground), Some(Ground::Island(i)) if i == p.home_island)
    }

    /// Aerial Attack Bases make an attacker whenever theirs is gone; the
    /// attackers fly from target to target in their base's range (never
    /// a transport; three at most on one target, one on a Ground
    /// Transport), back to the base to refuel each minute, and fall when
    /// the fuel runs out with no base to go to.
    fn flyers(&mut self) {
        let rules = self.rules.clone();
        let tick = self.tick;
        // Bases.
        let bases: Vec<EntityId> = self
            .entities
            .values()
            .filter(|e| e.complete() && e.owner.is_some() && e.paralyzed_until <= tick && rules.get(&e.type_name).is_some_and(|r| r.launches.is_some()))
            .map(|e| e.id)
            .collect();
        for b in bases {
            let devils = rules.get(&self.entities[&b].type_name).and_then(|r| r.launches.as_deref()).is_some_and(|l| l.eq_ignore_ascii_case("windFlyer"));
            if self.entities.values().any(|f| f.base == Some(b)) {
                // The Devil Maker's clock runs on while its devil is out.
                let e = self.entities.get_mut(&b).unwrap();
                if devils && e.cooldown > 0 {
                    e.cooldown -= 1;
                }
                continue;
            }
            let e = self.entities.get_mut(&b).unwrap();
            if e.cooldown > 0 {
                e.cooldown -= 1;
                continue;
            }
            let (owner, (cx, cy)) = (e.owner, e.center());
            let Some(fr) = rules.get(&rules.get(&e.type_name).unwrap().launches.clone().unwrap()).cloned() else { continue };
            // The wait for the next, counted once this one is gone (the
            // Devil Maker's from now).
            e.cooldown = match fr.name.to_ascii_lowercase().as_str() {
                "windflyer" => DEVIL_SPIN,
                "rainflyer" => -1,
                _ => SUN_RELAUNCH,
            };
            if e.cooldown < 0 {
                e.cooldown = (10 + self.rng.below(5) as i64) * TICK_HZ + RAIN_LAUNCH;
            }
            let id = self.insert_entity(&fr, owner, (cx / UNIT) as i32, (cy / UNIT) as i32, true);
            let f = self.entities.get_mut(&id).unwrap();
            f.base = Some(b);
            f.fuel = if fr.name.eq_ignore_ascii_case("windFlyer") { DEVIL_LIFE } else { FUEL };
        }
        // Attackers.
        let ids: Vec<EntityId> = self.entities.values().filter(|e| rules.get(&e.type_name).is_some_and(|r| r.flyer)).map(|e| e.id).collect();
        for id in ids {
            let Some(e) = self.entities.get(&id).cloned() else { continue };
            let Some(r) = rules.get(&e.type_name).cloned() else { continue };
            let Some(owner) = e.owner else { continue };
            if e.paralyzed_until > tick {
                continue;
            }
            let base = e.base.and_then(|b| self.entities.get(&b)).map(|b| (b.id, b.center()));
            // Only the Whirligig goes home to refuel: a Dust Devil winds
            // down after its ten seconds, a Man o' War after its minute.
            let refuels = r.name.eq_ignore_ascii_case("sunFlyer");
            // The Whirligig's minute starts when it first finds a target
            // (`BaseFlyerProcess::searchForTarget` sets its return time,
            // `getReturnTime` = 60, only while none is set),
            // or when it leaves its base refuelled; a fresh
            // Whirligig hovering with nothing to attack burns none.
            // `getReturnTime` is only ever consulted for the Sun flyer, so
            // the Wind flyer's 25 is unused.
            let idle = refuels && e.fuel >= FUEL && e.target.is_none();
            let fuel = if idle { e.fuel } else { e.fuel - 1 };
            if fuel <= 0 && (base.is_none() || !refuels) {
                self.destroyed_worth(&e.type_name, Some(owner), None);
                self.remove_entity(id);
                continue;
            }
            self.entities.get_mut(&id).unwrap().fuel = fuel.max(0);
            let devil = r.name.eq_ignore_ascii_case("windFlyer");
            if devil && fuel % DEVIL_CALL == 0 {
                let (cx, cy) = (e.x as i64 * UNIT, e.y as i64 * UNIT);
                let hits: Vec<EntityId> = self
                    .entities
                    .values()
                    .filter(|t| t.id != id && t.held_by.is_none() && self.has_hp(t))
                    .filter(|t| {
                        let (x0, y0, x1, y1) = t.rect();
                        (x0..x1).contains(&cx) && (y0..y1).contains(&cy)
                    })
                    .filter(|t| !(t.owner == Some(owner) && t.type_name.eq_ignore_ascii_case("windAviary")))
                    .map(|t| t.id)
                    .take(10)
                    .collect();
                for t in hits {
                    self.harm(t, r.damage_per_tick * DEVIL_CALL, Some(owner));
                }
            }
            let here = e.fine().unwrap_or_else(|| e.center());
            let home = base.map_or(here, |b| b.1);
            let reach = r.range.max(UNIT);
            // Refuel at the base.
            let (goal, strike) = if fuel <= 0 {
                if let Some((_, c)) = base.filter(|(_, c)| (c.0 - here.0).abs() <= UNIT && (c.1 - here.1).abs() <= UNIT) {
                    let f = self.entities.get_mut(&id).unwrap();
                    f.target = None;
                    f.path.clear();
                    f.progress = 0;
                    // Caught: held while the base sways (a negative
                    // cooldown counts it), then off with its clock
                    // restarted.
                    if f.cooldown >= 0 {
                        f.cooldown = -SUN_CATCH;
                    } else {
                        f.cooldown += 1;
                        if f.cooldown == 0 {
                            f.fuel = FUEL - 1;
                        }
                    }
                    let _ = c;
                    continue;
                }
                (home, None)
            } else {
                let attackers = |t: EntityId| self.entities.values().filter(|o| o.id != id && o.target == Some(t)).count();
                // "A Whirligig will never target a Transport"; "Ground
                // Transports are only targeted by one Aerial Attacker at a
                // time"; the Man o' War "prefers to attack Ground
                // Transports".
                let never_transports = r.name.eq_ignore_ascii_case("sunFlyer");
                let prefers_ground = r.name.eq_ignore_ascii_case("rainFlyer");
                let ground_transport = |t: &Entity| rules.get(&t.type_name).is_some_and(|tr| tr.transport() && !tr.flies);
                let room = |t: &Entity| attackers(t.id) < if ground_transport(t) { 1 } else { MAX_ATTACKERS };
                let valid = |t: &Entity| {
                    let Some(tr) = rules.get(&t.type_name) else { return false };
                    let (tx, ty) = t.center();
                    t.owner.is_some_and(|o| self.is_enemy(owner, o))
                        && tr.has_hp
                        && !(never_transports && tr.transport())
                        && !tr.flyer
                        && tr.kind != Kind::Priest
                        && t.held_by.is_none()
                        && t.hidden_until <= tick
                        && (tx - home.0).pow(2) + (ty - home.1).pow(2) <= reach * reach
                };
                let current = e.target.and_then(|t| self.entities.get(&t)).filter(|t| valid(t)).map(|t| t.id);
                let target = current.or_else(|| {
                    self.entities
                        .values()
                        .filter(|t| valid(t) && room(t))
                        .min_by_key(|t| {
                            let (tx, ty) = t.center();
                            (prefers_ground && !ground_transport(t), (tx - here.0).pow(2) + (ty - here.1).pow(2), t.id)
                        })
                        .map(|t| t.id)
                });
                self.entities.get_mut(&id).unwrap().target = target;
                match target.and_then(|t| self.entities.get(&t)) {
                    Some(t) => (t.center(), Some(t.id)),
                    None => (home, None),
                }
            };
            let (dx, dy) = (goal.0 - here.0, goal.1 - here.1);
            let close = dx.abs() <= UNIT * 3 / 2 && dy.abs() <= UNIT * 3 / 2;
            // Over the target: drop bombs (the Dust Devil only hovers).
            if devil && close {
                continue;
            }
            if let (Some(t), true) = (strike, close) {
                let f = self.entities.get_mut(&id).unwrap();
                f.path.clear();
                f.progress = 0;
                if f.cooldown > 0 {
                    f.cooldown -= 1;
                    continue;
                }
                f.cooldown = rules.shot_interval;
                if f.shot_at != Some(Target::Entity(t)) {
                    f.shot_at = Some(Target::Entity(t));
                    f.fired = tick + 1;
                }
                let damage = r.damage_per_tick * rules.shot_interval;
                let kind = format!("{}Bomb", r.name);
                let kind = if rules.get(&kind).is_some() { kind } else { "sunFlyerBomb".into() };
                self.projectiles.push(Projectile { owner, kind: kind.clone(), x: here.0, y: here.1, tx: goal.0, ty: goal.1, target: Target::Entity(t), damage, age: 0, air: true, split: false, by: Some(id) });
                self.events.push(Event::Fired { from: id, kind });
                continue;
            }
            // With nothing to strike it hovers near home, but flies all
            // the way in to refuel.
            if close && strike.is_none() && fuel > 0 {
                continue;
            }
            // On the wing, straight at it: each tick the speed's share of
            // the way there, all of it when nearer (`BaseFlyerProcess::
            // process`: the position, in floating cells,
            // moves by the difference times speed x time / distance, at
            // most one).
            let f = self.entities.get_mut(&id).unwrap();
            f.path.clear();
            f.progress = 0;
            f.facing = facing_of(dx, dy);
            let from = if e.fine().is_some() { e.air.unwrap() } else { (here.0 * AIR, here.1 * AIR) };
            let (fx, fy) = (goal.0 * AIR - from.0, goal.1 * AIR - from.1);
            let (v, d) = (r.speed.max(1) * AIR, isqrt(fx * fx + fy * fy));
            let at = if d <= v { (goal.0 * AIR, goal.1 * AIR) } else { (from.0 + fx * v / d, from.1 + fy * v / d) };
            f.air = Some(at);
            let next = cell_under((at.0.div_euclid(AIR), at.1.div_euclid(AIR)), f.foot_x, f.foot_y);
            if next != (f.x, f.y) {
                f.x = next.0;
                f.y = next.1;
                // "It cracks bridge when it passes" (`enteredNewSquare`).
                if r.name.eq_ignore_ascii_case("windFlyer") {
                    if let Some(c) = self.cells.get_mut((next.1 * self.width + next.0) as usize).filter(|c| matches!(c.ground, Ground::Bridge(_)) && !c.hardened) {
                        c.bridge_hp = c.bridge_hp.min(CRACK);
                    }
                }
            }
        }
    }

    /// Whether `player` may cast the Spell of `id` now.
    pub fn can_cast(&self, player: PlayerId, id: EntityId) -> Result<(), String> {
        let e = self.walker_of(player, id).ok_or("not a transport of yours")?;
        let spell = e.spell.as_deref().ok_or("knows no Spell")?;
        let r = self.rules.get(spell).ok_or("unknown Spell")?;
        if e.stunned {
            return Err("The Priest is immobilized".into());
        }
        if e.paralyzed_until > self.tick {
            return Err("Paralyzed transports cannot cast".into());
        }
        if e.casting > 0 {
            return Err("already casting".into());
        }
        if self.player(player).map_or(0, |p| p.storm_power) < r.cost {
            return Err(format!("{} costs {} Storm Power", r.description, r.cost));
        }
        Ok(())
    }

    /// Casts and prayers under way; a finished cast takes effect around
    /// the caster, sparing the caster itself.
    fn spells(&mut self) {
        // A prayer ends if the Priest is frozen, immobilized or carried off.
        let tick = self.tick;
        for e in self.entities.values_mut().filter(|e| e.casting > 0 && e.spell.is_none()) {
            if e.stunned || e.paralyzed_until > tick || e.held_by.is_some() {
                e.casting = 0;
            }
        }
        let due: Vec<EntityId> = self
            .entities
            .values_mut()
            .filter(|e| e.casting > 0)
            .filter_map(|e| {
                e.casting -= 1;
                (e.casting == 0).then_some(e.id)
            })
            .collect();
        for id in due {
            let Some(e) = self.entities.get(&id) else { continue };
            if self.rules_of(id).is_some_and(|r| r.kind == Kind::Priest) && e.spell.is_none() {
                self.entities.get_mut(&id).unwrap().spell = Some(PRAYER_SPELL.into());
                self.events.push(Event::SpellLearned { id, spell: PRAYER_SPELL.into() });
                continue;
            }
            let Some(spell) = e.spell.clone() else { continue };
            let (x, y) = e.center();
            self.cast(id, &spell, x, y);
        }
    }

    /// A Spell `spell` of `caster` going off around (cx, cy).
    pub(crate) fn cast(&mut self, caster: EntityId, spell: &str, cx: i64, cy: i64) {
        let Some(r) = self.rules.get(spell).cloned() else { return };
        let me = self.entities.get(&caster).and_then(|e| e.owner);
        let reach = r.range.max(UNIT / 2);
        let r2 = reach * reach;
        let within = |e: &Entity| {
            let (x0, y0, x1, y1) = e.rect();
            let dx = (x0 - cx).max(0).max(cx - x1);
            let dy = (y0 - cy).max(0).max(cy - y1);
            dx * dx + dy * dy < r2
        };
        let hit: Vec<EntityId> = self.entities.values().filter(|e| e.id != caster && e.held_by.is_none() && within(e)).map(|e| e.id).collect();
        let (gx, gy, rc) = ((cx / UNIT) as i32, (cy / UNIT) as i32, (reach / UNIT + 1) as i32);
        let cells: Vec<(i32, i32)> = (gy - rc..=gy + rc)
            .flat_map(|y| (gx - rc..=gx + rc).map(move |x| (x, y)))
            .filter(|&(x, y)| (x as i64 * UNIT + UNIT / 2 - cx).pow(2) + (y as i64 * UNIT + UNIT / 2 - cy).pow(2) < r2)
            .filter(|&(x, y)| matches!(self.cell(x, y).map(|c| c.ground), Some(Ground::Bridge(_))))
            .collect();
        let name = spell.to_ascii_lowercase();
        let tick = self.tick;
        match name.as_str() {
            "bombhardener" => {
                for (x, y) in cells {
                    self.cell_mut(x, y).hardened = true;
                }
            }
            "bombheal" => {
                for id in hit {
                    let Some(max) = self.rules_of(id).map(|r| r.max_hp_milli) else { continue };
                    let e = self.entities.get_mut(&id).unwrap();
                    if e.complete() {
                        e.hp = e.hp.max(max);
                    }
                    e.paralyzed_until = 0;
                    e.hidden_until = 0;
                }
            }
            "bombinvisible" | "bombparalyze" => {
                for id in hit {
                    let e = self.entities.get_mut(&id).unwrap();
                    if name == "bombinvisible" {
                        e.hidden_until = tick + SPELL_SPAN;
                    } else {
                        e.paralyzed_until = tick + SPELL_SPAN;
                    }
                }
            }
            "bombtreason" => {
                let Some(me) = me else { return };
                for id in hit {
                    let Some(r) = self.rules_of(id).cloned() else { continue };
                    if !(r.buildable() || r.transport()) || self.entities[&id].rider.is_some() {
                        continue;
                    }
                    self.entities.get_mut(&id).unwrap().owner = Some(me);
                    if r.creates_island {
                        let e = self.entities[&id].clone();
                        for y in e.y..e.y + e.foot_y {
                            for x in e.x..e.x + e.foot_x {
                                if let Some(Ground::Platform(_)) = self.cell(x, y).map(|c| c.ground) {
                                    self.cell_mut(x, y).ground = Ground::Platform(me);
                                }
                            }
                        }
                    }
                }
                for (x, y) in cells {
                    self.cell_mut(x, y).ground = Ground::Bridge(me);
                }
                self.territory_dirty = true;
            }
            // Point Blast, Devastation, Decimation: everything destructible.
            _ => {
                for id in hit {
                    let Some(r) = self.rules_of(id).cloned() else { continue };
                    // Each unit struck explodes where it stands
                    // (`BombExplodeType::effectSid`).
                    let (ux, uy) = self.entities[&id].center();
                    self.kaboom((ux / UNIT) as i32, (uy / UNIT) as i32);
                    match r.kind {
                        // "destroys anything destructible": the Priest's
                        // force field leaves him only his last Hit Point,
                        // fifty seconds of regenerating from getting up.
                        Kind::Priest => {
                            let e = self.entities.get_mut(&id).unwrap();
                            e.hp = 1;
                            if !e.stunned {
                                self.stun(id);
                            }
                        }
                        Kind::Geyser | Kind::Nugget | Kind::Obelisk | Kind::Spell => {}
                        _ if r.max_hp_milli <= 0 || r.name.eq_ignore_ascii_case("residence") => {}
                        _ => {
                            let (t, o) = (r.name.clone(), self.entities[&id].owner);
                            self.destroyed_worth(&t, o, me);
                            self.wreck(id, me, false);
                        }
                    }
                }
                self.blast_bridges(cx, cy, reach);
                self.territory_dirty = true;
            }
        }
        self.events.push(Event::SpellCast { id: caster, spell: r.name.clone(), x: cx, y: cy });
    }

    /// Bridges under a blast of radius `reach` around (cx, cy)
    /// (`BombExplodeType::effectSid`; also the
    /// Meltdown's): row by row, a tile whose centre is within the radius
    /// less half a cell is destroyed, one within half a cell beyond it
    /// breaks (`bridgeBreak`).
    fn blast_bridges(&mut self, cx: i64, cy: i64, reach: i64) {
        let (gx, gy) = ((cx / UNIT) as i32, (cy / UNIT) as i32);
        let (inner, outer) = (reach - UNIT / 2, reach + UNIT / 2);
        let ro = (outer / UNIT + 1) as i32;
        for y in gy - ro..=gy + ro {
            for x in gx - ro..=gx + ro {
                if !matches!(self.cell(x, y).map(|c| c.ground), Some(Ground::Bridge(_))) {
                    continue;
                }
                let d2 = (x as i64 * UNIT + UNIT / 2 - cx).pow(2) + (y as i64 * UNIT + UNIT / 2 - cy).pow(2);
                if d2 <= inner * inner {
                    self.destroy_bridge_tile(x, y);
                } else if d2 <= outer * outer {
                    self.bridge_break(x, y, cx, cy);
                }
            }
        }
    }

    /// Whether a Battery may Meltdown: complete and above half its hit
    /// points (the retail menu's rule).
    pub fn can_meltdown(&self, id: EntityId) -> bool {
        let Some(e) = self.entities.get(&id) else { return false };
        let Some(r) = self.rules.get(&e.type_name).filter(|r| r.kind == Kind::Battery) else { return false };
        e.complete() && r.max_hp_milli / MILLI / 2 < e.hp / MILLI
    }

    /// A Priest at half health: he drops what he carries and stops where
    /// he is.
    fn stun(&mut self, id: EntityId) {
        let Some(e) = self.entities.get(&id).cloned() else { return };
        if let Some(&(nx, ny)) = e.path.last() {
            if (nx, ny) != (e.x, e.y) && self.walker_at(nx, ny) == Some(id) {
                self.set_walker_at(nx, ny, None);
            }
        }
        let e = self.entities.get_mut(&id).unwrap();
        e.stunned = true;
        e.path.clear();
        e.progress = 0;
        e.job = Job::Idle;
        let (x, y, cargo) = (e.x, e.y, std::mem::take(&mut e.cargo));
        if cargo > 0 {
            self.put_crystal(x, y, cargo);
        }
        self.events.push(Event::Stunned { id });
    }

    /// Lets a captive Priest go on the nearest free ground around the
    /// rectangle (a transport's cell, an Altar), healed.
    fn free_priest(&mut self, p: EntityId, x: i32, y: i32, fw: i32, fh: i32) {
        let Some(max) = self.rules_of(p).map(|r| r.max_hp_milli) else { return };
        let mut spot = None;
        'ring: for d in 1..=8 {
            for cy in y - d..y + fh + d {
                for cx in x - d..x + fw + d {
                    let edge = cx == x - d || cy == y - d || cx == x + fw + d - 1 || cy == y + fh + d - 1;
                    if edge && self.cell(cx, cy).is_some_and(|c| c.ground != Ground::Sky && c.occupant.is_none()) {
                        spot = Some((cx, cy));
                        break 'ring;
                    }
                }
            }
        }
        let e = self.entities.get_mut(&p).unwrap();
        e.held_by = None;
        e.stunned = false;
        e.hp = max;
        e.path.clear();
        e.progress = 0;
        e.job = Job::Idle;
        if let Some((cx, cy)) = spot {
            e.x = cx;
            e.y = cy;
            self.cell_mut(cx, cy).occupant = Some(p);
        }
        self.events.push(Event::Freed { priest: p });
    }

    /// Puts a crystal worth `value` on free ground next to (x, y).
    fn put_crystal(&mut self, x: i32, y: i32, value: i64) -> bool {
        let Some(n) = self.rules.get("nugget").cloned() else { return false };
        let Some((cx, cy)) = STEPS
            .iter()
            .map(|&(dx, dy)| (x + dx, y + dy))
            .find(|&(cx, cy)| self.cell(cx, cy).is_some_and(|c| c.ground != Ground::Sky && c.occupant.is_none()))
        else {
            return false;
        };
        let id = self.insert_entity(&n, None, cx, cy, true);
        self.entities.get_mut(&id).unwrap().cargo = value;
        true
    }

    /// The Priest is sent to raise a Temple or an Altar (`Raise`).
    fn raise(&mut self, player: PlayerId, type_name: &str, x: i32, y: i32) -> Result<(), String> {
        let p = self.player(player).filter(|p| p.alive).ok_or("player is out")?;
        let r = self.rules.get(type_name).ok_or("unknown type")?.clone();
        if !r.priest_built() {
            return Err(format!("The Priest cannot build {}", r.description));
        }
        if r.outpost && !self.multiplayer {
            return Err("Outposts are only available in multiplayer games".into());
        }
        if !self.is_allowed(player, &r.name) {
            return Err(format!("{} may not be built here", r.description));
        }
        // `NoTechTheme`: a Workshop of an alignment needs Knowledge of it.
        if r.workshop && !self.knows_alignment(player, theme_letter(r.theme)) {
            return Err("You may not build a Workshop of that alignment until you control Knowledge of the same alignment".into());
        }
        if self.is_excluded(&r.name) {
            return Err(format!("{} is excluded from this battle", r.description));
        }
        if p.storm_power < r.cost {
            return Err("Not enough Storm Power".into());
        }
        let priest = self
            .entities
            .values()
            .find(|e| e.owner == Some(player) && self.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Priest))
            .filter(|e| !e.stunned && e.held_by.is_none())
            .map(|e| e.id)
            .ok_or("Your Priest cannot build now")?;
        self.can_place(player, &r, x, y)?;
        if !self.computer(player) {
            self.player_mut(player).unwrap().storm_power -= r.cost;
        }
        let id = self.insert_entity(&r, Some(player), x, y, false);
        self.events.push(Event::Placed { id, type_name: r.name.clone(), player });
        let e = self.entities.get_mut(&priest).unwrap();
        e.job = Job::Construct(id);
        e.cooldown = 0;
        e.finish_step();
        Ok(())
    }
    /// An emptied geyser becomes an `emptyGeyser` where it stood.
    fn empty_geyser(&mut self, g: EntityId) {
        let Some(e) = self.entities.get(&g).cloned() else { return };
        self.remove_quietly(g);
        if let Some(r) = self.rules.get("emptyGeyser").cloned() {
            if r.has_art && self.footprint_free(e.x, e.y, r.foot_x, r.foot_y) {
                self.insert_entity(&r, None, e.x, e.y, true);
            }
        }
    }

    /// Takes an entity off the board without destroying it (a crystal
    /// picked up, a geyser run dry).
    fn remove_quietly(&mut self, id: EntityId) {
        let Some(e) = self.entities.remove(&id) else { return };
        self.give_record(e.record);
        for &r in &e.more_records {
            self.give_record(r);
        }
        self.vacate(&e);
        self.territory_dirty = true;
    }

    fn check_victory(&mut self) {
        if self.winner.is_some() || self.players.len() < 2 {
            return;
        }
        // The battle ends when every surviving player is allied with
        // every other one.
        let alive: Vec<PlayerId> = self.players.iter().filter(|p| p.alive).map(|p| p.id).collect();
        let Some(&first) = alive.first() else { return };
        if alive.len() >= 2 && alive.iter().all(|&p| self.player(p).is_some_and(|p| p.draw)) {
            self.winner = Some(DRAW);
            self.victors = 0;
            self.drawn = true;
            self.events.push(Event::Draw);
            return;
        }
        if alive.iter().all(|&a| alive.iter().all(|&b| self.allied(a, b))) {
            let team = self.player(first).unwrap().team;
            self.winner = Some(team);
            self.victors = alive.iter().fold(0, |m, &p| m | bit(p));
            self.events.push(Event::Victory { team });
        }
    }

    /// FNV-1a over the whole simulation state; peers compare it to detect
    /// desynchronisation.
    pub fn checksum(&self) -> u64 {
        let mut h = Fnv::new();
        h.u64(self.tick);
        h.u64(self.rng.state());
        h.u64(self.regrow.len() as u64);
        for b in &self.blasts {
            h.u64(b.0);
            h.u64(b.5 as u64);
        }
        for c in &self.cells {
            let g = match c.ground {
                Ground::Sky => 0u64,
                Ground::Island(i) => 1 << 32 | i as u64,
                Ground::Bridge(p) => 2 << 32 | p as u64,
                Ground::Platform(p) => 3 << 32 | p as u64,
            };
            h.u64(g);
            h.u64(c.occupant.unwrap_or(0) as u64);
            h.u64(c.walker.unwrap_or(0) as u64);
            h.u64(c.laid as u64);
            h.u64(c.letter as u64);
            h.u64(c.variant as u64);
            h.u64(c.bridge_hp as u64);
        }
        for i in &self.islands {
            h.u64(i.owner.map(|o| o as u64 + 1).unwrap_or(0));
        }
        for e in self.entities.values() {
            h.u64(e.id as u64);
            h.bytes(e.type_name.as_bytes());
            h.u64(e.hp as u64);
            h.u64(e.built_permille as u64);
            h.u64(e.cooldown as u64);
            h.u64(e.energy as u64);
            h.u64((e.x as u64) << 32 | e.y as u32 as u64);
            h.u64(e.progress as u64);
            h.u64(e.air.map_or(0, |(x, y)| (x as u64) << 32 ^ y as u64));
            h.u64(e.path.len() as u64);
            h.u64(e.cargo as u64);
            h.u64(e.facing as u64 | (e.stunned as u64) << 8 | (e.wait as u64) << 16);
            h.u64(e.held_by.unwrap_or(0) as u64 | (e.rider.unwrap_or(0) as u64) << 32);
            h.u64(e.ritual as u64 | (e.upgrades as u64) << 56);
            h.u64(e.rune_since as u64 ^ (e.runes as u64) << 40 ^ (e.stage as u64) << 20);
            h.u64(e.record as u64);
            for &r in &e.more_records {
                h.u64(r as u64);
            }
            h.u64(e.casting as u64 ^ e.paralyzed_until << 20 ^ e.hidden_until << 40);
            h.u64(e.windup as u64 ^ (e.spin as u64) << 32);
            h.u64(e.fuel as u64 ^ (e.base.unwrap_or(0) as u64) << 24 ^ (e.target.unwrap_or(0) as u64) << 44);
            h.u64(e.fired);
            if let Some(s) = &e.spell {
                h.bytes(s.as_bytes());
            }
            for t in &e.work {
                h.bytes(t.as_bytes());
            }
        }
        for p in &self.projectiles {
            h.u64(p.x as u64);
            h.u64(p.y as u64);
            h.u64(p.damage as u64);
        }
        for p in &self.players {
            h.u64(p.storm_power as u64);
            h.u64(p.rewards as u64);
            h.u64(p.altar_level as u64 | (p.rank as u64) << 8);
            for t in &p.tech {
                h.bytes(t.as_bytes());
            }
            h.u64(self.fury as u64);
            h.u64(p.alive as u64);
            h.u64(p.allies as u64);
            h.u64(p.draw as u64);
            h.bytes(&p.pieces.map(|s| s.unwrap_or(u8::MAX)));
            for t in p.ripe_tick {
                h.u64(t);
            }
            h.u64(p.piece_ready_tick);
            for s in &p.stock {
                h.bytes(s.as_bytes());
            }
            for s in &p.allowed {
                h.bytes(s.as_bytes());
            }
            for (t, until) in &p.refresh {
                h.bytes(t.as_bytes());
                h.u64(*until);
            }
        }
        for (id, paid) in &self.geyser_paid {
            h.u64(*id as u64);
            h.u64(*paid as u64);
        }
        h.finish()
    }
}

/// Player mask bit.
pub fn bit(p: PlayerId) -> u32 {
    1u32.checked_shl(p as u32).unwrap_or(0)
}

struct Fnv(u64);
impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.0 ^= x as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

pub fn isqrt(v: i64) -> i64 {
    if v <= 0 {
        return 0;
    }
    let mut x = (v as f64).sqrt() as i64; // exact for our magnitudes; fixed below
    while x * x > v {
        x -= 1;
    }
    while (x + 1) * (x + 1) <= v {
        x += 1;
    }
    x
}

/// Eight-way facing, 0 = north (screen up), clockwise.
/// A cannon's lane from (cx, cy) towards `d` (0 north, 2 east, 4 south,
/// 6 west), `range` long and one cell wide (`ns_gun_search_bounds`), as (x0, y0, x1, y1) in position units.
pub fn lane(cx: i64, cy: i64, d: u8, range: i64) -> (i64, i64, i64, i64) {
    let (col, row) = (cx.div_euclid(UNIT) * UNIT, cy.div_euclid(UNIT) * UNIT);
    match d & 6 {
        0 => (col, cy - range, col + UNIT, cy),
        2 => (cx, row, cx + range, row + UNIT),
        4 => (col, cy, col + UNIT, cy + range),
        _ => (cx - range, row, cx, row + UNIT),
    }
}

/// Whether (dx, dy) lies within 30 degrees of facing `d` (the Crossbow's
/// arc, `ns_gun_quantise_angles`: 45 degrees a step, 30 either
/// side): tan 30 = 0.577.
pub fn in_arc(d: u8, dx: i64, dy: i64) -> bool {
    let (fx, fy) = match d & 6 {
        0 => (0, -1),
        2 => (1, 0),
        4 => (0, 1),
        _ => (-1, 0),
    };
    let forward = dx * fx + dy * fy;
    let side = (dx * fy - dy * fx).abs();
    forward > 0 && side * 1000 <= forward * 577
}

/// The side (0 north, 2 east, 4 south, 6 west) an offset (dx, dy) lies on.
pub fn side_of(dx: i64, dy: i64) -> u8 {
    if dx.abs() > dy.abs() {
        if dx > 0 { 2 } else { 6 }
    } else if dy < 0 {
        0
    } else {
        4
    }
}

/// Whether the step a-b enters the rectangle (x0, y0, x1, y1): b, or a
/// point along the way, lies in it.
fn crosses_or_ends(rect: (i64, i64, i64, i64), a: (i64, i64), b: (i64, i64)) -> bool {
    let (x0, y0, x1, y1) = rect;
    let inside = |(x, y): (i64, i64)| x >= x0 && x < x1 && y >= y0 && y < y1;
    !inside(a) && (inside(b) || crosses(rect, a, b))
}

/// Whether the segment a-b crosses the rectangle (x0, y0, x1, y1),
/// sampled every half cell.
fn crosses((x0, y0, x1, y1): (i64, i64, i64, i64), a: (i64, i64), b: (i64, i64)) -> bool {
    let len = isqrt((b.0 - a.0).pow(2) + (b.1 - a.1).pow(2));
    let n = (len * 2 / UNIT).max(1);
    (1..n).any(|i| {
        let (x, y) = (a.0 + (b.0 - a.0) * i / n, a.1 + (b.1 - a.1) * i / n);
        x >= x0 && x < x1 && y >= y0 && y < y1
    })
}

/// The Sun Cannon's turn from one lane to another (north, east, south,
/// west), in steps of 0.2 seconds (`SunCannonRotateAnimProcess`): it walks `sunCannonNextFrameTable` from the rest
/// frame of the lane it faces to the one it turns to, raising and
/// lowering the barrel on the way. Already facing it, it turns no time.
pub const SUN_CANNON_TURN: [[i64; 4]; 4] = [[0, 11, 9, 12], [11, 0, 12, 9], [9, 12, 0, 13], [12, 9, 13, 0]];

/// The Crossbow's twenty orientations, thousandths of a degree clockwise
/// from north (`windArcherOrientationAngles`): closer
/// together either side of east and west.
pub const CROSSBOW_ANGLES: [i64; 20] = [0, 22_500, 45_000, 60_000, 75_000, 90_000, 105_000, 120_000, 135_000, 157_500, 180_000, 202_500, 225_000, 240_000, 255_000, 270_000, 285_000, 300_000, 315_000, 337_500];

/// The Crossbow turns one orientation each 0.1 seconds
/// (`WindArcherRotateAnimProcess`), the
/// shorter way round.
pub const CROSSBOW_TURN: i64 = TICK_HZ / 10;

/// The Crossbow orientation nearest a bearing (thousandths of a degree
/// clockwise from north; `getWindArcherOrientation`). Before
/// its first turn it faces as built (`getGraphNum` times 90 degrees).
pub fn crossbow_orientation(bearing: i64) -> i64 {
    let b = bearing.rem_euclid(360_000);
    let best = (0..20).min_by_key(|&i| (CROSSBOW_ANGLES[i] - b).abs()).unwrap();
    if best == 19 && 360_000 - b < (CROSSBOW_ANGLES[19] - b).abs() { 0 } else { best as i64 }
}

/// The bearing of an offset, thousandths of a degree clockwise from north
/// (`BoardCoord::getAngleTo`: 450 less the angle from east,
/// the board's y pointing down).
pub fn compass(dx: i64, dy: i64) -> i64 {
    (450_000 - angle_of(dx, -dy)).rem_euclid(360_000)
}

/// A gun's fire animation, in ticks: how long from its start until the
/// shot leaves, and how long after that until it ends. `GunProcess` starts it (state 5, `newGunAnim`), and when the animation
/// says it is done (`GunAnimProcess::done`) fires (`GunProcess::fire`,
/// waiting `delayBetweenShots`) and starts over. The animations step a
/// frame at a time from the moment they start (`GunAnimProcess::init`), letting go on a frame flagged 0x4000 and ending on one
/// flagged 0x8000:
///
/// * Sun Cannon (`SunCannonFireAnimProcess`, 0.07 s a frame): lets go at
///   once and ends a frame later.
/// * Lightning Tower (`ThunderArcherFireAnimProcess`): both at once.
/// * Thunder Cannon (0.5 s a frame): steps its nine-frame cluster, lets go
///   on the last, 3.5 s in, and ends a quarter frame later.
/// * Ice Cannon (0.08 s a frame): cycles its three frames, letting go on
///   each last one, for four seconds a burst: a shot every
///   0.24 s, the part tick carried over (`rest`, thousandths of a tick).
/// * Crossbow (`WindArcherFireAnimProcess::process`, 0.2 s a
///   frame): winds back through its five frames and lets go at the
///   first, 0.8 s in, ending there.
/// * Sun Disc Thrower ([`disc_spin`]).
///
/// The Crossbow and the Sun Cannon turn to their target first
/// (`RotateAnimProcess`): the Sun Cannon's turn is [`SUN_CANNON_TURN`],
/// the Crossbow's [`CROSSBOW_TURN`] an orientation. Other weapons take
/// `shot_interval`.
/// The Disc Thrower's spin, from `rest` (thousandths of a degree), also
/// gives where the disc stops; the Ice Cannon's, what part of a tick its
/// next icicle carries.
pub fn fire_animation(type_name: &str, dx: i64, dy: i64, rest: i64, shot_interval: i64) -> (i64, i64, Option<i64>) {
    let t = |secs_milli: i64| (secs_milli * TICK_HZ + 500) / 1000;
    match type_name.to_ascii_lowercase().as_str() {
        "suncannon" => (0, t(70), None),
        "thunderarcher" => (0, 0, None),
        "thundercannon" => (t(3500), t(125), None),
        "raincannon" => {
            // Thousandths of a tick carried from the last icicle.
            let due = rest + 240 * TICK_HZ;
            (t(80), due / 1000 - t(80), Some(due % 1000))
        }
        "windarcher" => (t(800), 0, None),
        "sunarcher" => {
            let (l, d, end) = disc_spin(dx, dy, rest);
            (l, d, Some(end))
        }
        _ => (0, shot_interval, None),
    }
}

/// Where the Disc Thrower's disc rests (`stoppingPos`), in thousandths of
/// a degree.
pub const DISC_REST: i64 = 270_000;

/// The Sun Disc Thrower's throw (`SunArcherFireAnimProcess::process`): the disc spins up from rest (270 degrees,
/// `stoppingPos`) at 180 degrees a second, gaining 180 a second each
/// second (`initAngularVel`, `initAngularAccel`); 180 degrees short of
/// the throw (`springBeforeAngle`) it starts to slow by as much, and it
/// lets go four turns on (`nRevBeforeFire`) at 30 degrees before the
/// target's bearing (`shootBeforeAngle`). It ends once slower than 180
/// degrees a second within 30 of rest (`stoppingAngularVelocityThresh`,
/// `stoppingAngularPositionThresh`), where the next throw starts
/// (`deriveAngleFromFrame`). Stepped a tick at a time, in thousandths of a
/// degree: the ticks to the throw, the ticks after it, and where it
/// stops.
pub fn disc_spin(dx: i64, dy: i64, start: i64) -> (i64, i64, i64) {
    disc_motion(dx, dy, start, |_, _, _| true)
}

/// The disc's angle (thousandths of a degree, counterclockwise from east)
/// `ticks` into a throw toward `(dx, dy)` from `start`, and whether the
/// arm is flung out: from the spring, half a turn short of the throw, to
/// the throw (`GunAnim`'s turn step draws the outstretched frames,
/// two steps on, while its flag is set). Before the throw begins and
/// once the disc has come to rest, the arm is drawn curled where it is.
pub fn disc_pose(dx: i64, dy: i64, start: i64, ticks: i64) -> (i64, bool) {
    let mut pose = None;
    let (_, _, end) = disc_motion(dx, dy, start, |tick, th, flung| {
        if tick >= ticks {
            pose = Some((th, flung));
            return false;
        }
        true
    });
    match pose {
        Some(p) if ticks > 0 => p,
        Some(_) => (start, false),
        None => (end, false),
    }
}

/// The throw of [`disc_spin`], tick by tick: `each(tick, angle, flung)`
/// is told where the disc is after each tick, and stops the run by
/// returning false.
fn disc_motion(dx: i64, dy: i64, start: i64, mut each: impl FnMut(i64, i64, bool) -> bool) -> (i64, i64, i64) {
    const D: i64 = 1000;
    let rest = DISC_REST;
    // The bearing counterclockwise from east, the board's y pointing down.
    let bearing = angle_of(dx, -dy);
    let throw = bearing - 30 * D + 4 * 360 * D;
    let (mut th, mut w, mut a) = (start, 180 * D, 180 * D);
    let (mut sprung, mut launch) = (false, None);
    for tick in 1..=60 * TICK_HZ {
        th += w / TICK_HZ;
        w += a / TICK_HZ;
        if launch.is_none() && !sprung && th >= throw - 180 * D {
            a = -a;
            sprung = true;
        }
        if launch.is_none() && th >= throw {
            launch = Some(tick);
        }
        if !each(tick, th.rem_euclid(360 * D), sprung && launch.is_none_or(|l| l == tick)) {
            return (launch.unwrap_or(0), 0, rest);
        }
        if let Some(l) = launch {
            if (w <= 180 * D && (th.rem_euclid(360 * D) - rest).abs() < 30 * D) || th < 0 {
                return (l, tick - l, th.rem_euclid(360 * D));
            }
        }
    }
    (launch.unwrap_or(0), 0, rest)
}

/// The angle of `(x, y)` counterclockwise from the x axis, in thousandths
/// of a degree from 0 to 360000, by integers alone (within about a
/// tenth of a degree).
pub fn angle_of(x: i64, y: i64) -> i64 {
    if x == 0 && y == 0 {
        return 0;
    }
    let (ax, ay) = (x.abs(), y.abs());
    // atan of the smaller over the larger, 0..=45 degrees: atan(z) in
    // degrees ~ 45z + z(1 - z)(14.02 + 3.80z) (z = small / large).
    let (lo, hi) = if ax >= ay { (ay, ax) } else { (ax, ay) };
    let z = lo * 1_000_000 / hi; // millionths
    let one = 1_000_000;
    let base = 45 * z / 1000;
    let corr = z / 1000 * ((one - z) / 1000) / 1000 * (14_020 + 3_800 * z / one) / 1000;
    let oct = base + corr;
    let first = if ax >= ay { oct } else { 90_000 - oct };
    match (x >= 0, y >= 0) {
        (true, true) => first,
        (false, true) => 180_000 - first,
        (false, false) => 180_000 + first,
        (true, false) => (360_000 - first) % 360_000,
    }
}

pub fn facing_of(dx: i64, dy: i64) -> u8 {
    if dx == 0 && dy == 0 {
        return 4;
    }
    // Compare against tan(22.5°) ~ 0.4142 using integers: 5/12 is close.
    let (ax, ay) = (dx.abs(), dy.abs());
    let diag = ax * 12 > ay * 5 && ay * 12 > ax * 5;
    match (dx >= 0, dy >= 0, diag, ax > ay) {
        (_, _, false, false) => {
            if dy < 0 {
                0
            } else {
                4
            }
        }
        (_, _, false, true) => {
            if dx > 0 {
                2
            } else {
                6
            }
        }
        (true, false, true, _) => 1,
        (true, true, true, _) => 3,
        (false, true, true, _) => 5,
        (false, false, true, _) => 7,
    }
}
