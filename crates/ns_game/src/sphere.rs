//! The Serenisphere: the original's Challenge area (`metaDisplay.cpp`),
//! where players meet and start multiplayer battles.
//!
//! The start screen's Multiplayer button (`GoMultiplayer`) comes here. As in
//! the original on a LAN:
//! - It first searches for a challenge server ("Contacting Challenge
//!   Server."). When none answers it opens `[AskLaunchRootServer]`, whose
//!   buttons (and 10-second `$Timeout`) make this machine the server
//!   ("LAN Server"), search again, or go back.
//! - Every player has a floating island. A left click sails it; a click on
//!   a Challenge Ring (`battleIsland`) joins the battle at the nearest free
//!   slot, which is also where that player's home will lie in the battle. A
//!   click on a Zone (`challengeIsland`) travels there; a right click asks
//!   first (`[QueryDecendToChalLevel]`). Leaving a ring asks too
//!   (`[QueryLeaveChalBattle]`, `[QueryLeaveJoinChalBattle]`).
//! - The left window lists the players in the zone ("Players in Zone %d"),
//!   or on the ring ("Players in Battle (Zone %d)") with their coloured
//!   boxes and connection lights (fortGump `L6`, lit `L7`), and under them
//!   the battle options. The first player on a ring is its BattleMaster: they
//!   change the options with a click, kick a player off with a right click
//!   (`Kickoff "%s"?`), and press "Start Battle" once everyone is checked.
//! - `[ChalIntro]` greets the player on arrival (F8 shows it again).
//!
//! The BattleMaster's game hosts the battle (`ns_net::Host`); the others
//! connect to it, and when it starts everyone leaves for the battle. Back
//! from the battle, the player returns to the same server.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Mutex;
use std::time::Duration;

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use ns_net::chal::{self, ChalClient, ChalMsg, ChalServer, SpherePlayer, OPTIONS, RINGS, SLOTS, ZONES, ZONE_H, ZONE_W};
use ns_net::{signal, Client, ClientState, Host, DEFAULT_PORT};
use ns_sim::MatchSetup;

use crate::gump::{check_mark, spawn_tree, text_button, Align, El, Face, Hit, Layout, UiFonts, FONT0, RED, SCREEN_H, WHITE, YELLOW};
use crate::session::{Game, Net};
use crate::sprites::{SpriteImage, Sprites};
use crate::tell::{self, Page, Tell};
use crate::{AppState, Settings, SharedRules, Start};

/// The left window's width (as in the later 1024x768 capture `ns_11`,
/// which draws the original's fonts and art at their own size).
pub const PANEL_W: f32 = 240.0;
const VIEW_W: f32 = 640.0 - PANEL_W;
/// How fast an island sails, in pixels a second.
const SAIL_SPEED: f32 = 150.0;
/// How long a LAN search lasts.
const SEARCH_SECS: f64 = 2.0;
/// The scale of the player islands: `metaDebris` ("a unit island with
/// stalagtites", `island.gif` #0) is not in this disc's `_shapes.shp`, so
/// the plain island `P09` and its stalactites stand in, at the size the
/// capture shows.
const ISLAND_SCALE: f32 = 0.6;
const ROW: f32 = 15.0;

#[derive(Clone, PartialEq, Debug)]
enum Act {
    Absorb,
    Tell(Hit),
    Sky,
    Ring(u8),
    Zone(u8),
    Player(u32),
    Ready,
    Option(usize),
    /// "Excluded Units:": the master picks a unit to exclude.
    Exclude,
    /// An excluded unit: the master may lift its exclusion.
    Unexclude(usize),
    Start,
}

/// The player's side of their ring's battle, peer to peer: the
/// BattleMaster's game hosts it in a signaling room on the server; the
/// others join that room.
enum Battle {
    Host(Host, String),
    Client(Client, String),
}

/// The scripted `--sphere-test` run: two computer-less "bots" that join the
/// player's ring.
struct Bot {
    chal: ChalClient,
    battle: Option<Client>,
    slot: u8,
}

struct TestRun {
    path: PathBuf,
    step: u32,
    at: f64,
    bots: Vec<Bot>,
}

#[derive(Resource, Default)]
pub struct Chal {
    /// This machine's challenge server, when it became one.
    server: Option<ChalServer>,
    client: Option<ChalClient>,
    /// The server to return to after a battle.
    addr: Option<String>,
    search: Option<Mutex<Receiver<Vec<SocketAddr>>>>,
    /// `--server` was tried.
    tried_server: bool,
    status: String,
    tell: Option<Tell>,
    battle: Option<Battle>,
    retry_at: f64,
    /// Where each island is drawn while it sails to its place.
    shown: HashMap<u32, Vec2>,
    /// The player the view follows when not the player's own.
    look: Option<u32>,
    intro_shown: bool,
    hits: Vec<(Rect, Act)>,
    els: Vec<El>,
    root: Option<Entity>,
    last: f64,
    test: Option<TestRun>,
    /// The types a battle can build, (name, description), by description.
    units: Vec<(String, String)>,
}

impl Chal {
    /// A type's description ("Wind Walker" for `windWalker`).
    fn unit_name(&self, name: &str) -> String {
        self.units.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or_else(|| name.to_string(), |(_, d)| d.clone())
    }
}

/// The colour names of `ns_sim::mapgen::COLORS`, 1-8, and the ring's pip
/// (`battleIsland` B00-B07: red, orange, green, yellow, blue, teal, white,
/// purple) for each.
fn pip(color: u8) -> &'static str {
    match color {
        1 => "B04",
        2 => "B00",
        3 => "B06",
        4 => "B02",
        5 => "B07",
        6 => "B03",
        7 => "B05",
        _ => "B01",
    }
}

fn color_name(color: u8) -> &'static str {
    ns_sim::mapgen::COLORS[(color.max(1) as usize - 1) % 8]
}

fn page(sprites: &Sprites, settings: &Settings, section: &str, params: Vec<String>) -> Tell {
    let p = Page::Tell(section.into(), params);
    let doc = tell::build_with(&p, None, sprites, &|k| settings.prefs.global(k));
    Tell::new(p, doc, Vec::new())
}

/// A page of the port's own for the messages the original showed in its
/// status line.
fn note(title: &str, body: &str) -> Tell {
    let src = format!("<h2>{title}</h2>\n{body}\n$Button=OK,LaunchRootServer,2\n");
    let doc = crate::markup::parse(&src, &|_| false, &Vec::new);
    Tell::new(Page::Tell("Note".into(), Vec::new()), doc, Vec::new())
}

impl Chal {
    fn connected(&mut self, c: ChalClient, settings: &Settings, sprites: &Sprites) {
        info!("Serenisphere: connected to {}", c.server);
        self.addr = Some(c.server.clone());
        self.client = Some(c);
        self.status.clear();
        self.shown.clear();
        if !self.intro_shown && (!settings.prefs.no_chal_intro || self.test.is_some()) {
            self.intro_shown = true;
            self.tell = Some(page(sprites, settings, "ChalIntro", vec!["1".into()]));
        }
    }

    fn become_server(&mut self, settings: &Settings, sprites: &Sprites, port: u16) {
        self.status = "Contacting Challenge Server.".into();
        match ChalServer::start(port, "LAN Server") {
            Ok(s) => {
                let addr = SocketAddr::from(([127, 0, 0, 1], s.addr.port()));
                info!("Serenisphere: serving on port {}", s.addr.port());
                self.server = Some(s);
                match ChalClient::connect(&addr.to_string(), &settings.name) {
                    Ok(c) => self.connected(c, settings, sprites),
                    Err(e) => self.tell = Some(note("Challenge Login Failed!", &e.to_string())),
                }
            }
            Err(e) => self.tell = Some(note("Challenge Login Failed!", &format!("Cannot become a challenge server: {e}"))),
        }
    }

    fn leave(&mut self) {
        self.client = None;
        self.battle = None;
        self.search = None;
        self.tell = None;
        self.look = None;
        self.status.clear();
    }
}

/// Screen position of a zone point, given the view centre.
fn to_screen(ox: f32, cam: Vec2, p: Vec2) -> Vec2 {
    Vec2::new(ox + PANEL_W + VIEW_W / 2.0 + p.x - cam.x, SCREEN_H / 2.0 + p.y - cam.y)
}

fn to_zone(ox: f32, cam: Vec2, s: Vec2) -> Vec2 {
    Vec2::new(s.x - ox - PANEL_W - VIEW_W / 2.0 + cam.x, s.y - SCREEN_H / 2.0 + cam.y)
}

/// The nearest slot of ring `r` that is free (or the player's own) to `at`.
fn nearest_slot(c: &ChalClient, r: u8, at: Vec2) -> Option<u8> {
    let (cx, cy) = chal::ring_pos(r as usize % RINGS);
    (0..SLOTS as u8)
        .filter(|&s| !c.sphere.players.iter().any(|p| p.id != c.you && p.ring == Some((r, s))))
        .min_by_key(|&s| {
            let (dx, dy) = chal::slot_offset(s as usize);
            let d = Vec2::new((cx + dx) as f32, (cy + dy) as f32) - at;
            (d.length_squared() * 16.0) as i64
        })
}

#[allow(clippy::too_many_arguments)]
pub fn sphere(
    mut commands: Commands,
    mut chal: ResMut<Chal>,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    fonts: Res<UiFonts>,
    window: Query<&Window, With<PrimaryWindow>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut typed: MessageReader<KeyboardInput>,
    mut settings: ResMut<Settings>,
    rules: Res<SharedRules>,
    mut next: ResMut<NextState<AppState>>,
    time: Res<Time>,
    mut audio: ResMut<Assets<AudioSource>>,
) {
    let Ok(win) = window.single() else { return };
    let scale = (win.height() / SCREEN_H).max(0.25);
    let sw = win.width() / scale;
    let ox = ((sw - 640.0) / 2.0).max(0.0);
    let cursor = win.cursor_position().map(|c| c / scale);
    let now = time.elapsed_secs_f64();
    let dt = (now - chal.last).clamp(0.0, 0.1) as f32;
    chal.last = now;
    let chal = &mut *chal;
    if chal.units.is_empty() {
        chal.units = rules.0.buildable().map(|r| (r.name.clone(), r.description.clone())).collect();
        chal.units.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    }

    // `--sphere-test`: skip the search and show the question at once.
    if settings.sphere_test.is_some() && chal.test.is_none() {
        chal.test = Some(TestRun { path: settings.sphere_test.clone().unwrap(), step: 0, at: now, bots: Vec::new() });
        chal.tell = Some(page(&sprites, &settings, "AskLaunchRootServer", Vec::new()));
    }

    // Find a server: the one returned to, `--server`, or the LAN.
    if chal.client.is_none() && chal.tell.is_none() {
        if chal.search.is_none() {
            let known = chal.addr.take().or_else(|| {
                let s = settings.server.clone().filter(|_| !chal.tried_server)?;
                chal.tried_server = true;
                Some(s)
            });
            match known.map(|a| ChalClient::connect(&a, &settings.name)) {
                Some(Ok(c)) => chal.connected(c, &settings, &sprites),
                _ => {
                    chal.status = "Contacting Challenge Server.".into();
                    chal.search = Some(Mutex::new(chal::discover_async(Duration::from_secs_f64(SEARCH_SECS))));
                }
            }
        } else {
            let found = chal.search.as_ref().and_then(|s| s.lock().unwrap().try_recv().ok());
            if let Some(found) = found {
                chal.search = None;
                let mut joined = false;
                for a in found {
                    chal.status = "Communicating with Challenge Server.".into();
                    if let Ok(c) = ChalClient::connect(&a.to_string(), &settings.name) {
                        chal.connected(c, &settings, &sprites);
                        joined = true;
                        break;
                    }
                }
                if !joined {
                    chal.status.clear();
                    chal.tell = Some(page(&sprites, &settings, "AskLaunchRootServer", Vec::new()));
                }
            }
        }
    }

    // The server's news.
    if let Some(c) = chal.client.as_mut() {
        c.poll();
        if c.closed {
            chal.client = None;
            chal.battle = None;
            chal.addr = None;
            chal.tell = Some(note("Challenge Server connection lost.", "The connection to the challenge server has been lost."));
        } else if std::mem::take(&mut c.kicked) && !settings.mute {
            // Kicked off a ring (`chalKickedoff.wav`).
            if let Some(b) = crate::view::sound_bytes(&sprites.data, "chalKickedoff.wav") {
                let h = audio.add(AudioSource { bytes: b.into() });
                commands.spawn((AudioPlayer::new(h), PlaybackSettings::DESPAWN));
            }
        }
    }

    // The battle link: the BattleMaster hosts, the others connect to it.
    if let Some(started) = link_battle(chal, &settings, now) {
        let (setup, you, net) = started;
        enter_battle(&mut commands, chal, &settings, &rules, &mut next, &setup, you, net);
        return;
    }

    // The test script; it presses Start Battle when everyone is ready.
    let mut press_start = test_step(chal, &mut settings, &sprites, &mut commands, now);

    // Islands sail towards their places.
    let (zone, my_pos) = match chal.client.as_ref().and_then(|c| c.me()) {
        Some(me) => (me.zone, Vec2::new(me.x as f32, me.y as f32)),
        None => (0, Vec2::new(ZONE_W as f32 / 2.0, ZONE_H as f32 / 2.0)),
    };
    if let Some(c) = chal.client.as_ref() {
        let live: Vec<(u32, Vec2, bool)> = c.sphere.players.iter().map(|p| (p.id, Vec2::new(p.x as f32, p.y as f32), p.zone == zone)).collect();
        chal.shown.retain(|id, _| live.iter().any(|l| l.0 == *id && l.2));
        for (id, to, here) in live {
            if !here {
                continue;
            }
            let at = chal.shown.entry(id).or_insert(to);
            let d = to - *at;
            let step = SAIL_SPEED * dt;
            *at = if d.length() <= step { to } else { *at + d.normalize() * step };
        }
    }
    let me_id = chal.client.as_ref().map_or(0, |c| c.you);
    let follow = chal.look.unwrap_or(me_id);
    let centre = chal.shown.get(&follow).copied().unwrap_or(my_pos);
    let cam = Vec2::new(centre.x.clamp(VIEW_W / 2.0, ZONE_W as f32 - VIEW_W / 2.0), centre.y.clamp(SCREEN_H / 2.0, ZONE_H as f32 - SCREEN_H / 2.0));

    // Input.
    let mut act: Option<(Act, bool)> = None;
    let mut escape = false;
    for ev in typed.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match &ev.logical_key {
            Key::Escape => escape = true,
            Key::F8 if chal.client.is_some() => chal.tell = Some(page(&sprites, &settings, "ChalIntro", Vec::new())),
            _ => {}
        }
    }
    let hover = cursor.and_then(|c| chal.hits.iter().rev().find(|(r, _)| r.contains(c)).map(|(_, a)| a.clone()));
    let right = buttons.just_pressed(MouseButton::Right);
    if buttons.just_pressed(MouseButton::Left) || right {
        if let Some(h) = hover.clone() {
            act = Some((h, right));
        }
    }
    // A page's `$Timeout` (Become Server after ten seconds).
    if let Some(t) = chal.tell.as_mut() {
        let opened = *t.opened.get_or_insert(now);
        if let Some((secs, b)) = t.doc.timeout.clone() {
            if now - opened >= secs && chal.test.is_none() {
                t.opened = Some(f64::INFINITY);
                t.doc.buttons.push(b);
                act = Some((Act::Tell(Hit::TellButton(t.doc.buttons.len() - 1)), false));
            }
        }
    }
    if escape {
        if chal.tell.is_some() {
            chal.tell = None;
        } else {
            chal.leave();
            next.set(AppState::Title);
            return;
        }
    }
    let at = cursor.map(|c| to_zone(ox, cam, c)).unwrap_or_default();
    if let Some((a, right)) = act {
        match do_act(chal, a, right, at, &mut settings, &sprites) {
            Flow::Stay => {}
            Flow::Leave => {
                chal.leave();
                next.set(AppState::Title);
                return;
            }
            Flow::Start => press_start = true,
        }
    }
    if press_start {
        if let Some((setup, net)) = start_battle(chal, &settings) {
            enter_battle(&mut commands, chal, &settings, &rules, &mut next, &setup, 1, net);
            return;
        }
    }
    // `<$Config,...>` of a page just shown.
    if let Some(t) = chal.tell.as_mut() {
        if !t.doc.config.is_empty() {
            for (k, v) in t.doc.config.drain(..) {
                settings.prefs.set_config(&k, &v);
            }
            settings.save_prefs();
        }
    }

    // Drawing.
    let mut l: Layout<Act> = Layout { els: Vec::new(), hits: Vec::new(), sprites: &mut sprites, images: &mut images };
    let h = hover.as_ref();
    draw_view(&mut l, chal, ox, cam, zone, h);
    draw_panel(&mut l, chal, ox, zone, h);
    if !chal.status.is_empty() {
        l.text(chal.status.clone(), ox + PANEL_W, 230.0, VIEW_W, 20.0, FONT0, true, WHITE, Align::Center);
    }
    // Outside the 640x480 screen: black.
    l.fill(0.0, 0.0, ox, SCREEN_H, Color::BLACK);
    l.fill(ox + 640.0, 0.0, sw, SCREEN_H, Color::BLACK);
    if let Some(mut t) = chal.tell.take() {
        tell::draw_at(&mut l, &mut t, h, ox, 640.0, 640.0, SCREEN_H, &Act::Tell);
        chal.tell = Some(t);
    }
    let Layout { els, hits, .. } = l;
    chal.hits = hits;
    if els != chal.els {
        if let Some(root) = chal.root.take() {
            commands.entity(root).despawn();
        }
        chal.root = Some(spawn_tree(&mut commands, &fonts, &mut images, &els));
        chal.els = els;
    }
}

/// Keeps the player's battle connection in step with their ring; returns the
/// battle to enter once it has started.
fn link_battle(chal: &mut Chal, settings: &Settings, now: f64) -> Option<(MatchSetup, u8, Net)> {
    let c = chal.client.as_mut()?;
    let me = c.me().cloned()?;
    let ring = me.ring.map(|(r, _)| r);
    let master = ring.is_some_and(|r| c.sphere.rings[r as usize].master == Some(c.you));
    match (ring, master) {
        (Some(r), true) => {
            if chal.battle.as_ref().is_some_and(|b| matches!(b, Battle::Host(h, _) if h.closed)) {
                chal.battle = None;
            }
            if !matches!(chal.battle, Some(Battle::Host(..))) && now >= chal.retry_at {
                // A fresh room each time, so an old one still closing is
                // never in the way.
                let room = format!("{}-{}-{}", c.you, r, (now * 1000.0) as u64);
                chal.battle = Some(Battle::Host(Host::rtc(&signal::host_url(&c.signal_base(), &room), &c.battle_ice(&settings.ice)), room));
                chal.retry_at = now + 2.0;
            }
            if let Some(Battle::Host(h, room)) = chal.battle.as_mut() {
                h.poll();
                if c.sphere.rings[r as usize].room != *room && now >= chal.retry_at {
                    c.send(ChalMsg::Host { room: room.clone() });
                    chal.retry_at = now + 1.0;
                }
            }
        }
        (Some(r), false) => {
            let want = c.battle_room(r);
            let same = matches!((&chal.battle, &want), (Some(Battle::Client(_, a)), Some(w)) if a == w);
            if !same {
                chal.battle = None;
                if let Some(w) = want {
                    if now >= chal.retry_at {
                        chal.retry_at = now + 2.0;
                        let b = Client::rtc(&signal::guest_url(&c.signal_base(), &w), &c.battle_ice(&settings.ice), &settings.name, &settings.profile.knowledge);
                        chal.battle = Some(Battle::Client(b, w));
                    }
                }
            }
            let mut linked = false;
            if let Some(Battle::Client(b, _)) = chal.battle.as_mut() {
                b.poll();
                match &b.state {
                    ClientState::Lobby(names) => linked = !names.is_empty(),
                    ClientState::Started { setup, you } => {
                        let (setup, you) = (setup.clone(), *you);
                        let Some(Battle::Client(b, _)) = chal.battle.take() else { unreachable!() };
                        return Some((setup, you, Net::Client(b)));
                    }
                    ClientState::Closed => chal.battle = None,
                }
            }
            if linked != me.linked {
                c.send(ChalMsg::Linked(linked));
            }
        }
        (None, _) => chal.battle = None,
    }
    None
}

/// The BattleMaster starts the battle: the players in the order the host
/// numbers them (the BattleMaster first), each with their ring colour and
/// slot, and the ring's options.
fn start_battle(chal: &mut Chal, settings: &Settings) -> Option<(MatchSetup, Net)> {
    let c = chal.client.as_mut()?;
    let me = c.me().cloned()?;
    let (r, _) = me.ring?;
    if !c.sphere.can_start(r) {
        return None;
    }
    let Some(Battle::Host(h, _)) = chal.battle.as_mut() else { return None };
    h.poll();
    let guests: Vec<(String, ns_sim::Knowledge)> = h.lobby().into_iter().zip(h.lobby_knowledge()).collect();
    let mut pool: Vec<SpherePlayer> = c.sphere.on_ring(r).into_iter().filter(|p| p.id != c.you).cloned().collect();
    let mut order = vec![me];
    let mut knows = vec![settings.profile.knowledge.clone()];
    for (g, k) in guests {
        let i = pool.iter().position(|p| p.name == g)?;
        order.push(pool.remove(i));
        knows.push(k);
    }
    if !pool.is_empty() {
        return None;
    }
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(settings.seed, |d| d.as_nanos() as u64);
    let mut setup = MatchSetup::skirmish(seed, order.len(), 0);
    for ((p, s), k) in order.iter().zip(setup.players.iter_mut()).zip(&knows) {
        s.name = p.name.clone();
        s.color = color_name(p.color).into();
        s.know(k);
    }
    setup.slots = order.iter().map(|p| p.ring.map_or(0, |(_, s)| s)).collect();
    setup.options = c.sphere.rings[r as usize].options.clone();
    setup.excluded = c.sphere.rings[r as usize].excluded.clone();
    let Some(Battle::Host(mut h, _)) = chal.battle.take() else { return None };
    h.start(&setup);
    c.send(ChalMsg::Start);
    info!("Serenisphere: battle of {} players, slots {:?}, options {:?}, excluded {:?}", setup.players.len(), setup.slots, setup.options, setup.excluded);
    Some((setup, Net::Host(h)))
}

#[allow(clippy::too_many_arguments)]
fn enter_battle(commands: &mut Commands, chal: &mut Chal, settings: &Settings, rules: &SharedRules, next: &mut NextState<AppState>, setup: &MatchSetup, you: u8, net: Net) {
    let mut g = Game::new(setup, rules.0.clone(), you, net);
    g.speed = settings.speed;
    g.origin = Start::Sphere;
    commands.insert_resource(g);
    // Leave the Serenisphere for the battle; come back to the same server.
    chal.client = None;
    chal.tell = None;
    chal.look = None;
    if let Some(t) = chal.test.as_mut() {
        t.step = 100;
    }
    next.set(AppState::Playing);
}

/// What a click leads to.
enum Flow {
    Stay,
    Leave,
    Start,
}

/// Carries out a click.
fn do_act(chal: &mut Chal, a: Act, right: bool, at: Vec2, settings: &mut Settings, sprites: &Sprites) -> Flow {
    let me = chal.client.as_ref().and_then(|c| c.me()).cloned();
    let on_ring = me.as_ref().and_then(|m| m.ring);
    let master = match (&chal.client, on_ring) {
        (Some(c), Some((r, _))) => c.sphere.rings[r as usize].master == Some(c.you),
        _ => false,
    };
    match a {
        Act::Absorb => {}
        Act::Tell(hit) => {
            if tell_hit(chal, hit, settings, sprites) {
                return Flow::Leave;
            }
        }
        Act::Sky => {
            chal.look = None;
            let target = format!("{}:{}", at.x.round() as i32, at.y.round() as i32);
            if on_ring.is_some() {
                chal.tell = Some(page(sprites, settings, "QueryLeaveChalBattle", vec![target]));
            } else if let Some(c) = chal.client.as_mut() {
                c.send(ChalMsg::Sail { x: at.x.round() as i32, y: at.y.round() as i32 });
            }
        }
        Act::Ring(r) => {
            let Some(slot) = chal.client.as_ref().and_then(|c| nearest_slot(c, r, at)) else { return Flow::Stay };
            if on_ring.is_some_and(|(q, _)| q == r) {
                return Flow::Stay;
            }
            if on_ring.is_some() {
                chal.tell = Some(page(sprites, settings, "QueryLeaveJoinChalBattle", vec![format!("{r}:{slot}")]));
            } else if let Some(c) = chal.client.as_mut() {
                c.send(ChalMsg::Join { ring: r, slot });
            }
        }
        Act::Zone(z) => {
            if me.as_ref().is_some_and(|m| m.zone == z) {
                return Flow::Stay;
            }
            if right || on_ring.is_some() {
                chal.tell = Some(page(sprites, settings, "QueryDecendToChalLevel", vec![(z + 1).to_string()]));
            } else if let Some(c) = chal.client.as_mut() {
                c.send(ChalMsg::Zone(z));
            }
        }
        Act::Player(id) => {
            if right && master && me.as_ref().is_some_and(|m| m.id != id) {
                let name = chal.client.as_ref().and_then(|c| c.sphere.player(id)).map(|p| p.name.clone()).unwrap_or_default();
                let src = format!("<h2>Kickoff \"{name}\"?</h2>\n$Button=Yes,KickoffPlayer,{id}\n$Button=No,DoNothing,0\n");
                let doc = crate::markup::parse(&src, &|_| false, &Vec::new);
                chal.tell = Some(Tell::new(Page::Tell("Kickoff".into(), Vec::new()), doc, Vec::new()));
            } else {
                chal.look = Some(id);
            }
        }
        Act::Ready => {
            if let (Some(c), Some(m)) = (chal.client.as_mut(), me) {
                c.send(ChalMsg::Ready(!m.ready));
            }
        }
        Act::Option(i) => {
            if let (true, Some(c), Some((r, _))) = (master, chal.client.as_mut(), on_ring) {
                let cur = c.sphere.rings[r as usize].options.get(i).copied().unwrap_or(0);
                let n = OPTIONS[i].1.len() as u8;
                c.send(ChalMsg::SetOption { index: i as u8, value: (cur + 1) % n });
            }
        }
        Act::Exclude => {
            let Some((r, _)) = on_ring.filter(|_| master) else { return Flow::Stay };
            let ex = chal.client.as_ref().map(|c| c.sphere.rings[r as usize].excluded.clone()).unwrap_or_default();
            let mut src = String::from("<h2>Exclude which unit?</h2>\n");
            for (name, desc) in &chal.units {
                if !ex.iter().any(|e| e.eq_ignore_ascii_case(name)) {
                    src.push_str(&format!("<a href=\"#{EXCLUDE}{name}\">{desc}</a><br>\n"));
                }
            }
            src.push_str("$Button=Cancel,DoNothing,0\n");
            let doc = crate::markup::parse(&src, &|_| false, &Vec::new);
            chal.tell = Some(Tell::new(Page::Tell("Exclude".into(), Vec::new()), doc, Vec::new()));
        }
        Act::Unexclude(i) => {
            let Some((r, _)) = on_ring.filter(|_| master) else { return Flow::Stay };
            let Some(name) = chal.client.as_ref().and_then(|c| c.sphere.rings[r as usize].excluded.get(i).cloned()) else { return Flow::Stay };
            // metaDisplay.cpp: "Remove exclusion of %s?", Yes / No.
            let src = format!("<h2>Remove exclusion of {}?</h2>\n$Button=Yes,Unexclude,{name}\n$Button=No,DoNothing,0\n", chal.unit_name(&name));
            let doc = crate::markup::parse(&src, &|_| false, &Vec::new);
            chal.tell = Some(Tell::new(Page::Tell("Unexclude".into(), Vec::new()), doc, Vec::new()));
        }
        Act::Start => return Flow::Start,
    }
    Flow::Stay
}

/// The link target prefix of the exclusion picker's entries.
const EXCLUDE: &str = "exclude:";

/// A button or link in the open page. Returns true to leave.
fn tell_hit(chal: &mut Chal, hit: Hit, settings: &mut Settings, sprites: &Sprites) -> bool {
    let Some(t) = chal.tell.take() else { return false };
    let globals = |k: &str| settings.prefs.global(k);
    let b = match &hit {
        Hit::TellLink(target) => {
            if let Some(unit) = target.strip_prefix(EXCLUDE) {
                if let Some(c) = chal.client.as_mut() {
                    c.send(ChalMsg::Exclude { unit: unit.to_string(), on: true });
                }
                return false;
            }
            chal.tell = tell::follow_from(Some(t), None, sprites, target, &globals);
            return false;
        }
        Hit::TellBack => {
            let keep = t.clone();
            chal.tell = tell::back_from(Some(t), None, sprites, &globals).or(Some(keep));
            return false;
        }
        Hit::TellClose => return false,
        Hit::TellButton(i) => t.doc.buttons.get(*i).cloned(),
        _ => {
            chal.tell = Some(t);
            return false;
        }
    };
    let Some(b) = b else { return false };
    let target = b.target.trim().to_string();
    let pair = |s: &str| -> Option<(i32, i32)> {
        let (a, b) = s.split_once(':')?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    };
    match b.action.as_str() {
        "LaunchRootServer" => match target.as_str() {
            "1" => chal.become_server(settings, sprites, if chal.test.is_some() { 0 } else { DEFAULT_PORT }),
            "0" => chal.search = None,
            _ => return true,
        },
        "Config" => {
            if let Some((k, v)) = target.split_once('=') {
                settings.prefs.set_config(k, v);
                settings.save_prefs();
            }
        }
        "Tell" => chal.tell = tell::follow_from(Some(t), None, sprites, &target, &globals),
        "ChalSailPos" => {
            if let (Some(c), Some((x, y))) = (chal.client.as_mut(), pair(&target)) {
                c.send(ChalMsg::Sail { x, y });
            }
        }
        "ChalSailJoinBattle" => {
            if let (Some(c), Some((r, s))) = (chal.client.as_mut(), pair(&target)) {
                c.send(ChalMsg::Join { ring: r as u8, slot: s as u8 });
            }
        }
        "DecendToChalLevel" => {
            if let (Some(c), Ok(z)) = (chal.client.as_mut(), target.parse::<u8>()) {
                c.send(ChalMsg::Zone(z.saturating_sub(1)));
            }
        }
        "Unexclude" => {
            if let Some(c) = chal.client.as_mut() {
                c.send(ChalMsg::Exclude { unit: target.clone(), on: false });
            }
        }
        "KickoffPlayer" => {
            if let (Some(c), Ok(id)) = (chal.client.as_mut(), target.parse::<u32>()) {
                c.send(ChalMsg::Kick(id));
            }
        }
        _ => {}
    }
    false
}

fn sprite(l: &mut Layout<Act>, ty: &str, label: &str) -> Option<SpriteImage> {
    l.sprites.by_label(l.images, ty, label)
}

/// Draws a sprite with its anchor at `p`, scaled by `s`.
fn put(l: &mut Layout<Act>, img: &SpriteImage, p: Vec2, s: f32) {
    l.image(img, p.x + img.x0 as f32 * s, p.y + img.y0 as f32 * s, img.w as f32 * s, img.h as f32 * s, 1.0);
}

fn draw_view(l: &mut Layout<Act>, chal: &Chal, ox: f32, cam: Vec2, zone: u8, hover: Option<&Act>) {
    let vx = ox + PANEL_W;
    l.fill(vx, 0.0, VIEW_W, SCREEN_H, Color::BLACK);
    // The battle sky, scrolling with the view.
    if let Some(sky) = l.sprites.gif(l.images, "d/Gifcloud.gif", Some("d/gifcloud.col")) {
        let (tw, th) = (sky.w as f32, sky.h as f32);
        let x0 = vx - (cam.x - VIEW_W / 2.0).rem_euclid(tw);
        let y0 = -(cam.y - SCREEN_H / 2.0).rem_euclid(th);
        let mut y = y0;
        while y < SCREEN_H {
            let mut x = x0;
            while x < vx + VIEW_W {
                l.image(&sky, x, y, tw, th, 1.0);
                x += tw;
            }
            y += th;
        }
    }
    l.hit(vx, 0.0, VIEW_W, SCREEN_H, Act::Sky);
    let Some(c) = chal.client.as_ref() else { return };
    let sphere = &c.sphere;
    let at = |p: (i32, i32)| to_screen(ox, cam, Vec2::new(p.0 as f32, p.1 as f32));

    // Zones, with their number and how busy they are.
    for z in 0..ZONES {
        let p = at(chal::zone_pos(z));
        if let Some(img) = sprite(l, "challengeIsland", "A00") {
            put(l, &img, p, 1.0);
            l.hit(p.x + img.x0 as f32, p.y + img.y0 as f32, img.w as f32, img.h as f32, Act::Zone(z));
        }
        let here = z == zone;
        l.text((z + 1).to_string(), p.x - 20.0, p.y - 8.0, 40.0, 16.0, FONT0, true, if here { YELLOW } else { WHITE }, Align::Center);
        let n = sphere.players.iter().filter(|p| p.zone == z).count();
        let label = if n == 0 { "Empty".to_string() } else { format!("Players:{n}  Avg Level:1") };
        let hot = hover == Some(&Act::Zone(z));
        l.text(label, p.x - 80.0, p.y + 16.0, 160.0, 16.0, FONT0, true, if hot { YELLOW } else { WHITE }, Align::Center);
    }

    // The rings of this zone, their pips and the players on them.
    let first = zone as usize * RINGS;
    for i in 0..RINGS {
        let r = (first + i) as u8;
        let centre = at(chal::ring_pos(i));
        if let Some(img) = sprite(l, "battleIsland", "A00") {
            put(l, &img, centre, 1.0);
            l.hit(centre.x + img.x0 as f32, centre.y + img.y0 as f32, img.w as f32, img.h as f32, Act::Ring(r));
        }
        for p in sphere.on_ring(r) {
            let Some((_, s)) = p.ring else { continue };
            let (dx, dy) = chal::slot_offset(s as usize);
            if let Some(img) = sprite(l, "battleIsland", pip(p.color)) {
                put(l, &img, centre + Vec2::new(dx as f32, dy as f32), 1.0);
            }
        }
    }

    // The islands, back to front.
    let mut here: Vec<&SpherePlayer> = sphere.players.iter().filter(|p| p.zone == zone).collect();
    here.sort_by(|a, b| {
        let ya = chal.shown.get(&a.id).map_or(a.y as f32, |v| v.y);
        let yb = chal.shown.get(&b.id).map_or(b.y as f32, |v| v.y);
        ya.total_cmp(&yb)
    });
    for p in here {
        let pos = chal.shown.get(&p.id).copied().unwrap_or(Vec2::new(p.x as f32, p.y as f32));
        // The island floats just above its place, clear of a ring's pip
        // (7 pixels above the socket), its stalactites (40 pixels) included.
        let base = to_screen(ox, cam, pos) + Vec2::new(46.0 * ISLAND_SCALE / 2.0, -40.0 * ISLAND_SCALE - 8.0);
        if let Some(img) = sprite(l, "islandstalag", "P09") {
            put(l, &img, base, ISLAND_SCALE);
        }
        if let Some(img) = sprite(l, "island", "P09") {
            put(l, &img, base, ISLAND_SCALE);
        }
        let top = base.y - 33.0 * ISLAND_SCALE;
        let colour = if p.ring.is_some() { crate::view::player_color(color_name(p.color)) } else { WHITE };
        let master = p.ring.is_some_and(|(r, _)| sphere.rings[r as usize].master == Some(p.id));
        let cx = base.x - 46.0 * ISLAND_SCALE / 2.0;
        let mut y = top - ROW * if master { 3.0 } else { 2.0 } - 2.0;
        let name = if p.id == c.you { format!("{} (you)", p.name) } else { p.name.clone() };
        l.text(name, cx - 90.0, y, 180.0, ROW, FONT0, true, colour, Align::Center);
        y += ROW;
        l.spans(vec![("Level ".into(), YELLOW), ("1".into(), WHITE)], cx - 30.0, y, 60.0, ROW, FONT0, true);
        y += ROW;
        if master {
            l.text("BATTLEMASTER", cx - 60.0, y, 120.0, ROW, FONT0, true, RED, Align::Center);
        }
    }
}

fn draw_panel(l: &mut Layout<Act>, chal: &Chal, ox: f32, zone: u8, hover: Option<&Act>) {
    let (x, w) = (ox, PANEL_W);
    l.fill(x, 0.0, w, SCREEN_H, Color::BLACK);
    crate::tell::marble(l, x, 0.0, w - 5.0, SCREEN_H, "A00", false, false);
    // The whammy bars: down the right edge, and across between the players
    // and the options (the window's halves).
    crate::tell::marble(l, x + w - 5.0, 0.0, 5.0, SCREEN_H, "A01", true, false);
    l.hit(x, 0.0, w, SCREEN_H, Act::Absorb);
    let Some(c) = chal.client.as_ref() else { return };
    let sphere = &c.sphere;
    let me = c.me();
    let ring = me.and_then(|m| m.ring).map(|(r, _)| r);
    let tx = x + 4.0;
    let tw = w - 12.0;
    l.text(sphere.name.clone(), tx, 2.0, tw, ROW, FONT0, true, WHITE, Align::Left);
    let heading = match ring {
        Some(_) => format!("Players in Battle (Zone {})", zone + 1),
        None => format!("Players in Zone {}", zone + 1),
    };
    l.text(heading, tx, 2.0 + ROW, tw, ROW, FONT0, true, WHITE, Align::Left);
    let mut y = 6.0 + ROW * 2.0;
    match ring {
        Some(r) => {
            let master = sphere.rings[r as usize].master;
            for p in sphere.on_ring(r) {
                // The coloured box (checked when ready) and the light that
                // comes on once connected to the BattleMaster.
                let col = crate::view::player_color(color_name(p.color));
                l.fill(tx, y + 2.0, 11.0, 11.0, Color::BLACK);
                l.fill(tx + 1.0, y + 3.0, 9.0, 9.0, col);
                check_mark(l, tx - 1.0, y + 1.0, p.ready);
                if p.id == c.you {
                    l.hit(tx, y, 13.0, ROW, Act::Ready);
                }
                if let Some(img) = l.gump(if p.linked { "L07" } else { "L06" }) {
                    l.image(&img, tx + 15.0, y + (ROW - img.h as f32) / 2.0, img.w as f32, img.h as f32, 1.0);
                }
                let hot = hover == Some(&Act::Player(p.id));
                let colour = if hot { YELLOW } else { WHITE };
                l.text(p.name.clone(), tx + 30.0, y, tw - 30.0, ROW, FONT0, true, colour, Align::Left);
                if master == Some(p.id) {
                    l.text("BATTLEMASTER", tx + 30.0, y, tw - 30.0, ROW, FONT0, true, RED, Align::Right);
                }
                l.hit(tx + 30.0, y, tw - 30.0, ROW, Act::Player(p.id));
                y += ROW;
            }
            // The options, in the lower half.
            let mid = SCREEN_H * 0.5;
            crate::tell::marble(l, x, mid - 2.5, w - 5.0, 5.0, "A01", false, true);
            let mut y = mid + 6.0;
            let opts = &sphere.rings[r as usize].options;
            let is_master = master == Some(c.you);
            for (i, (name, values)) in OPTIONS.iter().enumerate() {
                let v = values[opts.get(i).copied().unwrap_or(0) as usize % values.len()];
                let mut lx = tx;
                let name = match name.strip_prefix("~[IfortGump.3]") {
                    Some(rest) => {
                        if let Some(img) = l.gump("A03") {
                            l.image(&img, lx, y + (ROW - img.h as f32) / 2.0, img.w as f32, img.h as f32, 1.0);
                            lx += img.w as f32;
                        }
                        rest.to_string()
                    }
                    None => name.to_string(),
                };
                let hot = is_master && hover == Some(&Act::Option(i));
                l.spans(vec![(format!("{name}:"), if hot { WHITE } else { YELLOW }), (format!(" {v}"), WHITE)], lx, y, tw, ROW, FONT0, true);
                if is_master {
                    l.hit(tx, y, tw, ROW, Act::Option(i));
                }
                y += ROW;
            }
            // "~y~EExcluded Units:", then "~y~E%d) ~N~w%s" per unit or
            // "None" (metaDisplay.cpp).
            let hot = is_master && hover == Some(&Act::Exclude);
            l.text("Excluded Units:", tx, y, tw, ROW, FONT0, true, if hot { WHITE } else { YELLOW }, Align::Left);
            if is_master {
                l.hit(tx, y, tw, ROW, Act::Exclude);
            }
            y += ROW;
            let ex = &sphere.rings[r as usize].excluded;
            if ex.is_empty() {
                l.styled(vec![("None".into(), WHITE)], tx, y, tw, ROW, FONT0, false, Face::Sans, Some(Color::BLACK), Align::Left);
            }
            for (i, unit) in ex.iter().enumerate() {
                if y > SCREEN_H - 40.0 {
                    break;
                }
                let hot = is_master && hover == Some(&Act::Unexclude(i));
                l.spans(vec![(format!("{}) ", i + 1), YELLOW), (chal.unit_name(unit), if hot { YELLOW } else { WHITE })], tx, y, tw, ROW, FONT0, true);
                if is_master {
                    l.hit(tx, y, tw, ROW, Act::Unexclude(i));
                }
                y += ROW;
            }
            if is_master {
                let ok = sphere.can_start(r);
                let (bw, bh) = (100.0, 19.0);
                let (bx, by) = (x + (w - 5.0 - bw) / 2.0, SCREEN_H - bh - 8.0);
                text_button(l, "Start Battle", bx, by, bw, bh, hover == Some(&Act::Start), ok);
                if ok {
                    l.hit(bx, by, bw, bh, Act::Start);
                }
            }
        }
        None => {
            let mut here: Vec<&SpherePlayer> = sphere.players.iter().filter(|p| p.zone == zone).collect();
            here.sort_by_key(|p| p.id);
            for p in here {
                let hot = hover == Some(&Act::Player(p.id)) || chal.look == Some(p.id);
                l.text(p.name.clone(), tx, y, tw, ROW, FONT0, true, if hot { YELLOW } else { WHITE }, Align::Left);
                l.hit(tx, y, tw, ROW, Act::Player(p.id));
                y += ROW;
            }
        }
    }
}

/// Takes the Serenisphere's window down when leaving it.
pub fn cleanup(mut commands: Commands, mut chal: ResMut<Chal>) {
    if let Some(root) = chal.root.take() {
        commands.entity(root).despawn();
    }
    chal.els.clear();
    chal.hits.clear();
}

/// `--sphere-test PATH`: becomes the server, lets two bots join the
/// player's ring, and captures `PATH-ask`, `-intro`, `-zone`, `-ring` and,
/// once the battle starts, `-battle`. Returns true to press Start Battle.
fn test_step(chal: &mut Chal, settings: &mut Settings, sprites: &Sprites, commands: &mut Commands, now: f64) -> bool {
    let Some(t) = chal.test.as_ref() else { return false };
    if t.step >= 100 {
        return false;
    }
    let (step, wait, path) = (t.step, now - t.at, t.path.clone());
    let shot = |commands: &mut Commands, name: &str| {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("sphere").to_string();
        let file = path.with_file_name(format!("{stem}-{name}.png"));
        println!("sphere test: {name} -> {}", file.display());
        commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(file));
    };
    let mut advance = true;
    match step {
        0 if wait > 1.0 => shot(commands, "ask"),
        1 if wait > 0.5 => {
            chal.tell = None;
            chal.become_server(settings, sprites, 0);
        }
        2 if wait > 1.0 => shot(commands, "intro"),
        3 if wait > 0.5 => {
            chal.tell = None;
            let port = chal.server.as_ref().map_or(0, |s| s.addr.port());
            let t = chal.test.as_mut().unwrap();
            for (i, (name, slot)) in [("Storm Lord 2", 3), ("Storm Lord 3", 6)].into_iter().enumerate() {
                if let Ok(mut b) = ChalClient::connect(&format!("127.0.0.1:{port}"), name) {
                    b.send(ChalMsg::Sail { x: 300 + i as i32 * 150, y: 480 + i as i32 * 40 });
                    t.bots.push(Bot { chal: b, battle: None, slot });
                }
            }
        }
        4 if wait > 2.5 => shot(commands, "zone"),
        5 if wait > 0.5 => {
            if let Some(c) = chal.client.as_mut() {
                c.send(ChalMsg::Join { ring: 1, slot: 0 });
            }
        }
        6 => {
            // The bots join once the ring has its BattleMaster, connect to
            // the BattleMaster's game and check their boxes; then the player
            // checks theirs.
            advance = false;
            let hosted = chal.client.as_ref().is_some_and(|c| !c.sphere.rings[1].room.is_empty());
            // The BattleMaster excludes the first two units (again until
            // the server's echo shows them; a repeat changes nothing).
            let units: Vec<String> = chal.units.iter().take(2).map(|u| u.0.clone()).collect();
            if let Some(c) = chal.client.as_mut().filter(|c| c.sphere.rings[1].master == Some(c.you) && c.sphere.rings[1].excluded.is_empty()) {
                for u in &units {
                    c.send(ChalMsg::Exclude { unit: u.clone(), on: true });
                }
            }
            let t = chal.test.as_mut().unwrap();
            for b in t.bots.iter_mut() {
                b.chal.poll();
                let mine = b.chal.me().cloned();
                let on = mine.as_ref().is_some_and(|m| m.ring.is_some());
                if hosted && !on {
                    b.chal.send(ChalMsg::Join { ring: 1, slot: b.slot });
                }
                if b.battle.is_none() && on {
                    if let (Some(room), Some(m)) = (b.chal.battle_room(1), mine.as_ref()) {
                        let url = signal::guest_url(&b.chal.signal_base(), &room);
                        b.battle = Some(Client::rtc(&url, &b.chal.battle_ice(&settings.ice), &m.name, &crate::profile::Profile::new(&m.name).knowledge));
                    }
                }
                if let Some(c) = b.battle.as_mut() {
                    c.poll();
                    let linked = matches!(&c.state, ClientState::Lobby(n) if !n.is_empty());
                    if linked && mine.as_ref().is_some_and(|m| !m.linked || !m.ready) {
                        b.chal.send(ChalMsg::Linked(true));
                        b.chal.send(ChalMsg::Ready(true));
                    }
                }
            }
            if let Some(c) = chal.client.as_mut() {
                let ring = c.sphere.on_ring(1);
                let others_ready = ring.len() == 3 && ring.iter().filter(|p| p.id != c.you).all(|p| p.ready && p.linked);
                if others_ready && c.me().is_some_and(|m| !m.ready) && wait > 1.0 {
                    c.send(ChalMsg::Ready(true));
                }
                advance = c.sphere.can_start(1);
            }
            if wait > 20.0 {
                eprintln!("sphere test: the bots never got ready");
                std::process::exit(1);
            }
        }
        7 => {
            // Once every island has sailed to its slot.
            let settled = chal.client.as_ref().is_some_and(|c| c.sphere.players.iter().all(|p| chal.shown.get(&p.id).is_some_and(|v| v.distance(Vec2::new(p.x as f32, p.y as f32)) < 0.5)));
            advance = settled && wait > 1.0;
            if advance {
                shot(commands, "ring");
            }
        }
        8 if wait > 0.5 => {
            do_act(chal, Act::Exclude, false, Vec2::ZERO, settings, sprites);
        }
        9 if wait > 1.0 => shot(commands, "exclude"),
        10 if wait > 0.5 => {
            chal.tell = None;
            if let Some(t) = chal.test.as_mut() {
                t.step = 11;
            }
            return true;
        }
        _ => advance = false,
    }
    if advance {
        if let Some(t) = chal.test.as_mut() {
            t.step += 1;
            t.at = now;
        }
    }
    false
}

/// `--sphere-test`: the battle the test started, captured a few seconds in.
pub fn test_battle(mut commands: Commands, mut chal: ResMut<Chal>, game: Option<Res<Game>>, time: Res<Time>, mut exit: MessageWriter<AppExit>, mut since: Local<Option<f64>>) {
    let Some(t) = chal.test.as_mut() else { return };
    if t.step < 100 || t.path.as_os_str().is_empty() {
        return;
    }
    let now = time.elapsed_secs_f64();
    let start = *since.get_or_insert(now);
    // Keep the bots' battle connections taking in the turns.
    for b in t.bots.iter_mut() {
        if let Some(c) = b.battle.as_mut() {
            c.poll();
            while c.next_turn().is_some() {}
        }
    }
    if t.step == 100 && now - start > 3.0 {
        if let Some(g) = game {
            let homes: Vec<String> = g.world.players.iter().map(|p| format!("{} ({})", p.name, p.color)).collect();
            let w = &g.world;
            println!(
                "sphere test: battle players {homes:?}, piece slots {}, unit refresh {} ticks, generator range {}, geyser yield {}, kill reward {}%, excluded {:?}",
                w.piece_slots, w.unit_refresh, w.generator_range, w.geyser_yield, w.kill_reward, w.excluded
            );
        }
        let stem = t.path.file_stem().and_then(|s| s.to_str()).unwrap_or("sphere").to_string();
        let file = t.path.with_file_name(format!("{stem}-battle.png"));
        println!("sphere test: battle -> {}", file.display());
        commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(file));
        t.step = 101;
    } else if t.step == 101 && now - start > 4.5 {
        exit.write(AppExit::Success);
    }
}
