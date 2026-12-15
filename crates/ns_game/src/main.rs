//! NetStorm engine client.
//!
//! ```text
//! netstorm [--game DIR] [--mod DIR]... [--seed N] [--ai N] [--mute]
//!          [--skirmish | --mission NAME | --host [PORT] | --join HOST[:PORT]] [--name NAME]
//!          [--server HOST[:PORT]] [--stun URL]... [--turn URL]... [--turn-user U] [--turn-pass P]
//!          [--autopilot] [--autotest SECONDS] [--screenshot PATH]
//!          [--front-test PATH] [--sphere-test PATH] [--speed X]
//!          [--pieces CANON,...] [--stock TYPE,...]
//!          [--tabs] [--sound-probe]
//! ```

mod ambient;
mod canvas;
mod front;
mod gdifont;
mod gump;
mod hud;
mod intro;
mod markup;
mod music;
mod prefs;
mod profile;
mod session;
mod sphere;
mod sprites;
mod techhelp;
mod tell;
mod tutorial;
mod view;

use std::path::PathBuf;
use std::sync::Arc;

use bevy::prelude::*;
use bevy::window::{PresentMode, WindowResolution};
use ns_formats::GameData;
use ns_net::{Client, ClientState, Host, DEFAULT_PORT};
use ns_sim::{MatchSetup, Rules, TICK_HZ};

use hud::{MainCamera, Ui};
use session::{Game, Net};
use sprites::Sprites;
use view::ViewState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, States)]
enum AppState {
    #[default]
    Title,
    Lobby,
    /// The Serenisphere (`sphere.rs`).
    Sphere,
    Playing,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Start {
    Menu,
    Skirmish,
    /// A demo: the named mission with the computer on every seat
    /// (`StartDemo`, from the start screen's Demo page and Auto-Demo).
    Demo(String),
    Mission(String),
    Host(u16),
    Join(String),
    /// The Serenisphere, the Multiplayer button's Challenge area.
    Sphere,
}

/// The public Serenisphere: matchmaking only, battles go peer to peer.
pub const PUBLIC_SERVER: &str = "wss://netstorm.crowdpc.net";

#[derive(Resource, Clone)]
pub struct Settings {
    start: Start,
    seed: u64,
    ais: usize,
    name: String,
    pub mute: bool,
    autotest: Option<f64>,
    screenshot: Option<PathBuf>,
    front_test: Option<PathBuf>,
    /// `--sphere-test`: a scripted visit to the Serenisphere.
    sphere_test: Option<PathBuf>,
    /// The challenge server to contact before searching the LAN: `--server`,
    /// the Options' `server=`, or [`PUBLIC_SERVER`] (`--server none`: the
    /// LAN only).
    server: Option<String>,
    /// The STUN and TURN servers of the Serenisphere's peer-to-peer battles:
    /// the Options' (`stun=`, `turn=`, `turnUser=`, `turnPass=`), or
    /// `--stun`, `--turn`, `--turn-user` and `--turn-pass`.
    pub ice: ns_net::Ice,
    speed: f64,
    autopilot: bool,
    /// The Options; saved when changed unless this is a test run.
    pub prefs: prefs::Prefs,
    /// `--sound-probe`: play test tones from fixed screen positions.
    sound_probe: bool,
    /// `--tabs`: show the H tab column, which the original never shows.
    pub tabs: bool,
    /// `--pieces`: the skirmish player's bar slots, as canon numbers (`-`
    /// for an empty slot); with `--autotest` the player is not handed to
    /// the AI, so the bar stays as given for its screenshot.
    pieces: Option<Vec<Option<u8>>>,
    /// `--stock`: items waiting in the skirmish player's bar, by type name
    /// (kept like `--pieces` under `--autotest`).
    stock: Option<Vec<String>>,
    /// The Knowledge, Altar, Rank and record kept between multiplayer
    /// battles.
    pub profile: profile::Profile,
}

impl Settings {
    /// Saves the Options (not during `--autotest` or `--front-test`).
    pub fn save_prefs(&self) {
        if self.autotest.is_none() && self.front_test.is_none() && !self.sound_probe {
            self.prefs.save(!self.mute);
        }
    }
}

#[derive(Resource)]
struct SharedRules(Arc<Rules>);

enum Pending {
    Host(Host),
    Client(Client),
}

#[derive(Resource)]
struct Lobby(Option<Pending>);


fn parse_args() -> (Option<PathBuf>, Vec<PathBuf>, Settings) {
    let mut game = None;
    let mut mods = Vec::new();
    let mut s = Settings {
        start: Start::Menu,
        seed: 1997,
        ais: 1,
        name: std::env::var("USERNAME").unwrap_or_else(|_| "Storm Lord".into()),
        mute: false,
        autotest: None,
        screenshot: None,
        front_test: None,
        sphere_test: None,
        server: None,
        ice: ns_net::Ice::default(),
        speed: 1.0,
        autopilot: false,
        prefs: prefs::Prefs::default(),
        sound_probe: false,
        tabs: false,
        pieces: None,
        stock: None,
        profile: profile::Profile::new(""),
    };
    let (mut stun, mut turn, mut turn_user, mut turn_pass) = (Vec::new(), Vec::new(), None, None);
    let mut it = std::env::args().skip(1).peekable();
    while let Some(a) = it.next() {
        let mut val = || it.next().unwrap_or_else(|| panic!("{a} needs a value"));
        match a.as_str() {
            "--game" => game = Some(PathBuf::from(val())),
            "--mod" => mods.push(PathBuf::from(val())),
            "--seed" => s.seed = val().parse().expect("--seed N"),
            "--ai" => s.ais = val().parse().expect("--ai N"),
            "--name" => s.name = val(),
            "--mute" => s.mute = true,
            "--autopilot" => s.autopilot = true,
            "--skirmish" => s.start = Start::Skirmish,
            "--mission" => s.start = Start::Mission(val()),
            "--host" => {
                let port = it.peek().and_then(|p| p.parse().ok());
                if port.is_some() {
                    it.next();
                }
                s.start = Start::Host(port.unwrap_or(DEFAULT_PORT));
            }
            "--join" => {
                let mut addr = val();
                if !addr.contains(':') {
                    addr = format!("{addr}:{DEFAULT_PORT}");
                }
                s.start = Start::Join(addr);
            }
            "--autotest" => s.autotest = Some(val().parse().expect("--autotest SECONDS")),
            "--screenshot" => s.screenshot = Some(PathBuf::from(val())),
            "--front-test" => s.front_test = Some(PathBuf::from(val())),
            "--sphere-test" => {
                s.sphere_test = Some(PathBuf::from(val()));
                s.start = Start::Sphere;
            }
            "--server" => s.server = Some(val()),
            "--stun" => stun.push(val()),
            "--turn" => turn.push(val()),
            "--turn-user" => turn_user = Some(val()),
            "--turn-pass" => turn_pass = Some(val()),
            "--speed" => s.speed = val().parse().expect("--speed X"),
            "--sound-probe" => s.sound_probe = true,
            "--tabs" => s.tabs = true,
            "--pieces" => s.pieces = Some(val().split(',').map(|c| c.parse().ok()).collect()),
            "--stock" => s.stock = Some(val().split(',').filter(|t| !t.is_empty()).map(str::to_string).collect()),
            "--help" | "-h" => {
                println!("{}", include_str!("main.rs").lines().take(11).collect::<Vec<_>>().join("\n"));
                std::process::exit(0);
            }
            other => panic!("unknown argument {other}"),
        }
    }
    if s.sound_probe {
        // Default options, but no music, wind or tip page in the recording.
        s.start = Start::Skirmish;
        s.prefs = prefs::Prefs { music: false, wind: false, tips: false, ..prefs::Prefs::default() };
    } else if s.autotest.is_none() && s.front_test.is_none() && s.sphere_test.is_none() {
        let (prefs, sound) = prefs::Prefs::load();
        s.prefs = prefs;
        s.profile = profile::Profile::load(&s.name);
        if sound == Some(false) {
            s.mute = true;
        }
    }
    if s.server.is_none() && s.autotest.is_none() && s.front_test.is_none() && s.sphere_test.is_none() {
        s.server = Some(if s.prefs.server.is_empty() { PUBLIC_SERVER.to_string() } else { s.prefs.server.clone() });
    }
    if s.server.as_deref() == Some("none") {
        s.server = None;
    }
    s.ice = s.prefs.ice();
    if !stun.is_empty() {
        // `--stun none`: host and LAN addresses only.
        stun.retain(|u| u != "none");
        s.ice.stun = stun;
    }
    if !turn.is_empty() {
        s.ice.turn = turn;
    }
    s.ice.username = turn_user.or(s.ice.username);
    s.ice.credential = turn_pass.or(s.ice.credential);
    if !s.profile.keep {
        s.profile = profile::Profile::new(&s.name);
    }
    if s.autotest.is_some() {
        if s.start == Start::Menu {
            s.start = Start::Skirmish;
        }
        s.mute = true;
        // Network seats are played by the autopilot, whose moves travel as
        // real inputs; local seats are switched to the in-tick AI.
        s.autopilot = true;
    }
    (game, mods, s)
}

fn main() {
    let (game_dir, mods, settings) = parse_args();
    let dir = game_dir.or_else(ns_formats::find_game_dir).unwrap_or_else(|| {
        eprintln!("Original NetStorm data not found. Pass --game <CD or install dir> or set NETSTORM_DIR.");
        std::process::exit(1);
    });
    let mod_refs: Vec<&std::path::Path> = mods.iter().map(PathBuf::as_path).collect();
    let data = GameData::load(&dir, &mod_refs).unwrap_or_else(|e| {
        eprintln!("cannot load NetStorm data from {}: {e}", dir.display());
        std::process::exit(1);
    });
    for p in &data.problems {
        eprintln!("data warning: {p}");
    }
    let rules = Arc::new(Rules::from_data(&data));
    println!(
        "NetStorm data: {} types, {} shape banks, {} missions from {}",
        data.types.len(),
        data.shapes.banks.len(),
        data.missions().len(),
        dir.display()
    );

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(ImagePlugin::default_nearest())
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "NetStorm".into(),
                    resolution: WindowResolution::new(1280, 960),
                    present_mode: PresentMode::AutoVsync,
                    ..default()
                }),
                ..default()
            }),
    )
    .add_plugins(canvas::CanvasPlugin)
    .insert_resource(ClearColor(Color::srgb(0.35, 0.55, 0.85)))
    .insert_resource(Sprites::new(data))
    .insert_resource(SharedRules(rules))
    .insert_resource(settings)
    .insert_resource(Lobby(None))
    .init_resource::<sphere::Chal>()
    .init_resource::<Ui>()
    .init_resource::<gump::Gumps>()
    .init_resource::<music::Music>()
    .add_systems(Update, music::music)
    .init_resource::<ViewState>()
    .init_state::<AppState>()
    .add_systems(Startup, (setup_camera, gump::load_fonts, boot, intro::start).chain())
    .init_resource::<front::Front>()
    .init_resource::<front::LobbyView>()
    .add_systems(Update, front::front.run_if(|s: Res<State<AppState>>| matches!(s.get(), AppState::Title | AppState::Lobby)))
    .add_systems(Update, intro::intro.after(front::front).run_if(in_state(AppState::Title)))
    .add_systems(Update, lobby.run_if(in_state(AppState::Lobby)))
    .add_systems(OnEnter(AppState::Sphere), front::cleanup)
    .add_systems(Update, sphere::sphere.run_if(in_state(AppState::Sphere)))
    .add_systems(OnExit(AppState::Sphere), sphere::cleanup)
    .add_systems(Update, sphere::test_battle.run_if(in_state(AppState::Playing)))
    .add_systems(Update, front_test.run_if(|s: Res<State<AppState>>| matches!(s.get(), AppState::Title | AppState::Lobby)))
    .add_systems(OnEnter(AppState::Playing), front::cleanup)
    .add_systems(OnExit(AppState::Playing), (left_battle, end_match).chain())
    .add_systems(OnEnter(AppState::Playing), (view::spawn_sky, hud::setup_hud, hud::focus_camera))
    .add_systems(
        Update,
        (
            gump::gumps,
            attract,
            leave_match,
            hud::input,
            session::advance,
            view::sync_terrain,
            view::sync_units,
            view::sync_marks,
            view::sync_projectiles,
            view::sync_cargo,
            view::consume_events,
            view::animate_effects,
            view::rays,
            view::animate_bolts,
            (view::sync_fields, view::sync_runes, view::sync_dudes, view::sync_arms),
            hud::ghost,
            hud::update_hud,
            autotest,
            sound_probe,
            keep_profile,
        )
            .chain()
            .run_if(in_state(AppState::Playing)),
    )
    .add_systems(Update, view::ambience.after(view::consume_events).run_if(in_state(AppState::Playing)))
    // `runAmbientSound` runs on every pass of the original's main loop.
    .add_systems(Update, ambient::ambient)
    .add_systems(OnExit(AppState::Playing), |mut c: Commands| c.remove_resource::<ambient::SkyPalette>());
    app.run();
}

/// `--sound-probe`: with the battle paused and the camera still, plays a
/// test tone through the board-sound path from the right edge of the
/// screen, the left edge and the centre, then from the right edge with
/// Speaker Swap L/R on, printing the wall-clock time of each so that a
/// recording of the sound card's output can be checked channel by channel.
#[allow(clippy::too_many_arguments)]
fn sound_probe(
    mut commands: Commands,
    mut settings: ResMut<Settings>,
    mut game: ResMut<Game>,
    mut audio: ResMut<Assets<AudioSource>>,
    window: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut cam: Query<&mut Transform, With<MainCamera>>,
    time: Res<Time>,
    mut exit: MessageWriter<AppExit>,
    mut step: Local<(u8, Option<Handle<AudioSource>>)>,
) {
    if !settings.sound_probe {
        return;
    }
    let now = time.elapsed_secs_f64();
    game.paused = true;
    let Ok(mut t) = cam.single_mut() else { return };
    t.translation = Vec3::new(2000.0, -1500.0, t.translation.z);
    t.scale = Vec3::ONE;
    let win_w = window.single().map(|w| w.width()).unwrap_or(1280.0);
    let half = win_w * t.scale.x / 2.0;
    let plan: [(f64, &str, f32, bool); 4] = [(3.0, "right", half, false), (5.0, "left", -half, false), (7.0, "centre", 0.0, false), (9.5, "right-swapped", half, true)];
    let i = step.0 as usize;
    if i < plan.len() {
        let (at, label, dx, swap) = plan[i];
        settings.prefs.swap = swap;
        // Give the listener a moment to take the swapped ears.
        if now >= at {
            let h = step.1.get_or_insert_with(|| audio.add(AudioSource { bytes: view::test_tone().into() })).clone();
            let volume = bevy::audio::Volume::Linear(settings.prefs.volume as f32 / 5.0);
            view::spawn_sound(&mut commands, h, Some(Vec2::new(2000.0 + dx, -1500.0)), volume, view::sound_scale(win_w, t.scale.x));
            let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
            println!("probe: {label} at {wall:.3}");
            step.0 += 1;
        }
    } else if now >= 12.0 {
        exit.write(AppExit::Success);
    }
}

/// "Main Menu", "Leave Battle", "Restart Mission" and "Next Mission":
/// back to the start screen, which starts the next match if there is one.
fn leave_match(mut gumps: ResMut<gump::Gumps>, mut front: ResMut<front::Front>, game: Option<Res<Game>>, mut next: ResMut<NextState<AppState>>) {
    if let Some(then) = gumps.leave.take() {
        front.screen = front::Screen::Main;
        front.attract = false;
        // A battle begun in the Serenisphere returns there.
        if then.is_none() && game.is_some_and(|g| g.origin == Start::Sphere) {
            next.set(AppState::Sphere);
            return;
        }
        front.auto = then;
        next.set(AppState::Title);
    }
}

/// A demo started by "Auto-Demo" ends at any key or click, or a few
/// seconds after the battle is decided.
fn attract(
    front: Res<front::Front>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    game: Option<Res<Game>>,
    time: Res<Time>,
    mut over_at: Local<Option<f64>>,
    mut gumps: ResMut<gump::Gumps>,
) {
    if !front.attract {
        *over_at = None;
        return;
    }
    let now = time.elapsed_secs_f64();
    let over = game.is_some_and(|g| g.world.winner.is_some());
    if over && over_at.is_none() {
        *over_at = Some(now);
    }
    let done = over_at.is_some_and(|t| now - t > 8.0);
    if done || keys.get_just_pressed().next().is_some() || buttons.get_just_pressed().next().is_some() {
        gumps.leave = Some(None);
        *over_at = None;
    }
}

/// Takes the board and the in-game interface down after a match.
#[allow(clippy::type_complexity)]
/// Multiplayer play keeps what the Furies give the moment they give it
/// (Knowledge, an Altar Upgrade, a Rank), and counts the battle once it
/// is decided for this player.
fn keep_profile(mut settings: ResMut<Settings>, mut game: ResMut<Game>) {
    let Some(mut k) = profile_seat(&game) else { return };
    k.home = settings.profile.knowledge.home;
    k.fort = settings.profile.knowledge.fort.clone();
    let mut changed = k != settings.profile.knowledge;
    settings.profile.knowledge = k;
    let p = game.world.player(game.me).unwrap();
    if !game.counted && (game.world.winner.is_some() || !p.alive) {
        let won = game.world.victorious(game.me) && !game.world.drawn;
        game.counted = true;
        // The home island goes on to the next battle as it stands.
        settings.profile.knowledge.fort = game.world.fort_of(game.me);
        settings.profile.games += 1;
        settings.profile.wins += won as u32;
        changed = true;
    }
    if changed {
        settings.profile.save();
    }
}

/// Leaving a multiplayer battle before it is decided still counts it.
fn left_battle(mut settings: ResMut<Settings>, game: Option<Res<Game>>) {
    let Some(game) = game else { return };
    if profile_seat(&game).is_some() && !game.counted {
        settings.profile.games += 1;
        settings.profile.knowledge.fort = game.world.fort_of(game.me);
        settings.profile.save();
    }
}

/// The local seat's Knowledge, when it plays with the profile (a human in
/// multiplayer play who started with his Knowledge).
fn profile_seat(game: &Game) -> Option<ns_sim::Knowledge> {
    let p = game.world.player(game.me)?;
    if !game.world.multiplayer || game.mission.is_some() || p.tech.is_empty() || p.basics.is_empty() || p.ai.is_some() {
        return None;
    }
    Some(ns_sim::Knowledge { tech: p.tech.clone(), altar: p.altar_level, rank: p.rank, basics: p.basics.clone(), home: 0, fort: Vec::new() })
}

fn end_match(
    mut commands: Commands,
    mut gumps: ResMut<gump::Gumps>,
    mut ui: ResMut<Ui>,
    mut view_state: ResMut<ViewState>,
    board: Query<Entity, Or<(With<Sprite>, With<hud::HudText>, With<view::Ambience>)>>,
    mut cam: Query<&mut Transform, With<MainCamera>>,
) {
    for e in &board {
        commands.entity(e).despawn();
    }
    gumps.teardown(&mut commands);
    *ui = Ui::default();
    *view_state = ViewState::default();
    if let Ok(mut t) = cam.single_mut() {
        *t = Transform::default();
    }
    // Dropping the session closes its network connections.
    commands.remove_resource::<Game>();
}

fn setup_camera(mut commands: Commands) {
    // The listener's ears are set by `view::ambience` (Speaker Swap L/R).
    commands.spawn((Camera2d, MainCamera, SpatialListener::new(1280.0)));
}

/// `--front-test PATH`: screenshot every start-screen dialog, then exit.
fn front_test(
    mut commands: Commands,
    settings: Res<Settings>,
    sprites: Res<Sprites>,
    mut front: ResMut<front::Front>,
    state: Res<State<AppState>>,
    mut frame: Local<u32>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(path) = &settings.front_test else { return };
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("front");
    *frame += 1;
    if *state.get() == AppState::Lobby {
        // Started with --host: capture the lobby dialog instead.
        if *frame == 60 {
            let out = path.with_file_name(format!("{stem}-lobby.png"));
            println!("front-test: {}", out.display());
            commands
                .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(out));
        } else if *frame >= 90 {
            exit.write(AppExit::Success);
        }
        return;
    }
    let views = front::TEST_VIEWS;
    let i = (*frame / 40) as usize;
    if i >= views.len() {
        if *frame >= views.len() as u32 * 40 + 30 {
            exit.write(AppExit::Success);
        }
        return;
    }
    if *frame % 40 == 1 {
        front::test_view(&mut front, views[i], &sprites, &settings);
    }
    if *frame % 40 == 30 {
        let out = path.with_file_name(format!("{stem}-{}.png", views[i]));
        println!("front-test: {}", out.display());
        commands
            .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
            .observe(bevy::render::view::screenshot::save_to_disk(out));
    }
}

/// Applies command-line start options.
fn boot(
    mut commands: Commands,
    settings: Res<Settings>,
    rules: Res<SharedRules>,
    sprites: Res<Sprites>,
    mut lobby: ResMut<Lobby>,
    mut next: ResMut<NextState<AppState>>,
) {
    let start = settings.start.clone();
    if let Err(e) = begin(&mut commands, &settings, &rules, &sprites, &mut lobby, &mut next, start) {
        eprintln!("{e}");
    }
}

/// A mission's players on its fort (`loadFort`, else the fort named after
/// the mission); the generated map when it has none.
fn mission_setup(data: &ns_formats::GameData, name: &str, seed: u64, m: &ns_formats::MissionScript) -> MatchSetup {
    let fort = m.get("loadFort").map(|f| f.trim().trim_matches('"').to_string()).unwrap_or_else(|| name.to_string());
    match data.fort(&fort) {
        Some(Ok(f)) => MatchSetup::from_mission_fort(seed, m, &f),
        Some(Err(e)) => {
            eprintln!("{fort}.fort: {e}");
            MatchSetup::from_mission(seed, m)
        }
        None => MatchSetup::from_mission(seed, m),
    }
}

fn begin(
    commands: &mut Commands,
    settings: &Settings,
    rules: &SharedRules,
    sprites: &Sprites,
    lobby: &mut Lobby,
    next: &mut NextState<AppState>,
    start: Start,
) -> Result<(), String> {
    let origin = start.clone();
    match start {
        Start::Menu => {}
        Start::Demo(name) => {
            let Some(m) = sprites.data.mission(&name, "english") else {
                return Err(format!("No demo {name}"));
            };
            let mut setup = mission_setup(&sprites.data, &name, settings.seed, &m);
            setup.players[0].ai = true;
            let mut g = Game::new(&setup, rules.0.clone(), 1, Net::Local);
            g.speed = settings.speed;
            g.say(0.0, m.title().unwrap_or(&name).to_string());
            g.origin = origin;
            g.mission = Some(name.clone());
            commands.insert_resource(g);
            next.set(AppState::Playing);
        }
        Start::Skirmish => {
            let mut setup = MatchSetup::skirmish(settings.seed, 1, settings.ais.max(1));
            setup.players[0].name = settings.name.clone();
            if settings.autotest.is_some() && settings.pieces.is_none() && settings.stock.is_none() {
                setup.players[0].ai = true; // watch two AIs fight
            } else {
                setup.players[0].know(&settings.profile.knowledge);
            }
            // `NS_AUTOTEST_STAGE=altar3`: the player brings a level 3 Altar.
            if settings.autotest.is_some() && std::env::var("NS_AUTOTEST_STAGE").is_ok_and(|v| v == "altar3") {
                setup.players[0].altar = 3;
            }
            let mut g = Game::new(&setup, rules.0.clone(), 1, Net::Local);
            if let Some(p) = settings.pieces.as_ref().and_then(|_| g.world.players.iter_mut().find(|p| p.id == g.me)) {
                for (slot, c) in p.pieces.iter_mut().zip(settings.pieces.iter().flatten()) {
                    *slot = c.map(|c| c % ns_sim::bridge::PIECES.len() as u8);
                }
            }
            if let Some(p) = settings.stock.as_ref().and_then(|_| g.world.players.iter_mut().find(|p| p.id == g.me)) {
                p.stock = settings.stock.clone().unwrap_or_default();
            }
            g.speed = settings.speed;
            g.autopilot = settings.autopilot && settings.autotest.is_none();
            g.origin = origin;
            commands.insert_resource(g);
            next.set(AppState::Playing);
        }
        Start::Mission(name) => {
            let Some(m) = sprites.data.mission(&name, "english") else {
                eprintln!("no mission {name}; available: {:?}", sprites.data.missions());
                if settings.autotest.is_some() {
                    std::process::exit(2);
                }
                return Err(format!("No mission {name}"));
            };
            println!("Mission: {}", m.title().unwrap_or(&name));
            let mut setup = mission_setup(&sprites.data, &name, settings.seed, &m);
            if settings.autotest.is_some() {
                setup.players[0].ai = true;
            }
            let mut g = Game::new(&setup, rules.0.clone(), 1, Net::Local);
            g.speed = settings.speed;
            g.say(0.0, m.title().unwrap_or(&name).to_string());
            g.origin = origin;
            g.mission = Some(name.clone());
            commands.insert_resource(g);
            next.set(AppState::Playing);
        }
        Start::Host(port) => match Host::listen(port) {
            Ok(h) => {
                println!("Hosting on port {}", h.addr.port());
                lobby.0 = Some(Pending::Host(h));
                next.set(AppState::Lobby);
            }
            Err(e) => return Err(format!("Cannot host on port {port}: {e}")),
        },
        Start::Sphere => next.set(AppState::Sphere),
        Start::Join(addr) => match Client::connect(addr.as_str(), &settings.name, &settings.profile.knowledge) {
            Ok(c) => {
                lobby.0 = Some(Pending::Client(c));
                next.set(AppState::Lobby);
            }
            Err(e) => return Err(format!("Cannot join {addr}: {e}")),
        },
    }
    Ok(())
}

/// Network lobby: the host waits for guests and starts the match; guests
/// wait for the start. The dialog itself is drawn by [`front`].
fn lobby(
    mut commands: Commands,
    settings: Res<Settings>,
    rules: Res<SharedRules>,
    mut lobby: ResMut<Lobby>,
    mut view: ResMut<front::LobbyView>,
    mut next: ResMut<NextState<AppState>>,
) {
    if std::mem::take(&mut view.cancel) {
        lobby.0 = None;
        *view = front::LobbyView::default();
        next.set(AppState::Title);
        return;
    }
    match lobby.0.take() {
        Some(Pending::Host(mut host)) => {
            host.poll();
            let guests = host.lobby();
            view.title = "Host a Network Game".into();
            view.lines = vec![format!("Waiting for players on port {}.", host.addr.port()), String::new(), format!("{} (you)", settings.name)];
            view.lines.extend(guests.iter().cloned());
            view.lines.push(String::new());
            view.lines.push(format!("Computer players: {}", settings.ais));
            view.can_start = true;
            let auto = settings.autotest.is_some() && !guests.is_empty();
            if std::mem::take(&mut view.start) || auto {
                let mut setup = MatchSetup::skirmish(settings.seed, 1 + guests.len(), settings.ais);
                setup.players[0].name = settings.name.clone();
                setup.players[0].know(&settings.profile.knowledge);
                for (i, (g, k)) in guests.iter().zip(host.lobby_knowledge()).enumerate() {
                    setup.players[i + 1].name = g.clone();
                    setup.players[i + 1].know(&k);
                }
                host.start(&setup);
                let mut g = Game::new(&setup, rules.0.clone(), 1, Net::Host(host));
                g.autopilot = settings.autopilot;
                g.speed = settings.speed;
                commands.insert_resource(g);
                next.set(AppState::Playing);
            } else {
                lobby.0 = Some(Pending::Host(host));
            }
        }
        Some(Pending::Client(mut c)) => {
            c.poll();
            match &c.state {
                ClientState::Lobby(names) => {
                    view.title = "Join a Network Game".into();
                    view.lines = vec!["Connected. Waiting for the host to start...".into(), String::new()];
                    view.lines.extend(names.iter().cloned());
                    view.can_start = false;
                    lobby.0 = Some(Pending::Client(c));
                }
                ClientState::Started { setup, you } => {
                    let (setup, you) = (setup.clone(), *you);
                    let mut g = Game::new(&setup, rules.0.clone(), you, Net::Client(c));
                    g.autopilot = settings.autopilot;
                    commands.insert_resource(g);
                    next.set(AppState::Playing);
                }
                ClientState::Closed => {
                    view.lines = vec!["The host closed the connection.".into()];
                    view.can_start = false;
                }
            }
        }
        None => {}
    }
}

/// `--autotest SECONDS`: run the match unattended, save a screenshot and a
/// JSON report, then exit (non-zero if nothing happened).
fn autotest(
    mut commands: Commands,
    mut settings: ResMut<Settings>,
    mut ui: ResMut<Ui>,
    mut game: ResMut<Game>,
    time: Res<Time>,
    mut exit: MessageWriter<AppExit>,
    mut cam: Query<&mut Transform, With<hud::MainCamera>>,
    mut gumps: ResMut<gump::Gumps>,
    sprites: Res<Sprites>,
    mut stats: Local<(u32, u8, f64)>,
    // Restart Mission after a mission's report: (0 no, 1 restarting, 2
    // shot taken), when, and the first match's result.
    mut restart: Local<(u8, f64, bool)>,
    mut greeted: Local<bool>,
    // The Altar shots taken: 1 the captive, 2 the Sacrifice.
    mut altar_shots: Local<(u8, f64, f64)>,
) {
    let Some(limit) = settings.autotest else { return };
    let game = &mut *game;
    let mut chats = Vec::new();
    let now = time.elapsed_secs_f64();
    if restart.0 > 0 {
        // The restarted mission is running: capture it, then finish.
        let path = settings.screenshot.clone().unwrap_or_else(|| PathBuf::from("autotest.png"));
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("autotest").to_string();
        if restart.0 == 1 && now - restart.1 > 2.5 {
            let shot = path.with_file_name(format!("{stem}-restart.png"));
            println!("autotest: restarted {:?} at tick {} -> {}", game.mission, game.world.tick, shot.display());
            commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(shot));
            *restart = (2, now, restart.2);
        } else if restart.0 == 2 && now - restart.1 > 1.0 {
            exit.write(if restart.2 { AppExit::Success } else { AppExit::from_code(3) });
        }
        return;
    }
    // A greeting early on, so that chat between network peers is on screen
    // before the battle can be decided.
    if !*greeted && game.world.tick as f64 / TICK_HZ as f64 >= 3.0 && game.world.winner.is_none() {
        *greeted = true;
        let me = game.world.player(game.me).map(|p| p.name.clone()).unwrap_or_default();
        game.issue(ns_sim::CommandKind::Chat { to: 0, text: format!("{me} greets the battle") });
    }
    // `NS_AUTOTEST_STAGE=altar` (local games): an Altar beside the Priest
    // with the enemy Priest chained on it, to see the Sacrifice drawn.
    if altar_shots.0 == 0
        && altar_shots.1 == 0.0
        && matches!(game.net, session::Net::Local)
        && game.world.tick >= 2 * TICK_HZ as u64
        && std::env::var("NS_AUTOTEST_STAGE").is_ok_and(|v| v == "altar")
    {
        altar_shots.1 = -1.0;
        let me = game.me;
        let w = &mut game.world;
        let is_priest = |w: &ns_sim::World, e: &ns_sim::world::Entity| w.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Priest);
        let mine = w.entities.values().find(|e| e.owner == Some(me) && is_priest(w, e)).map(|e| (e.x, e.y));
        let my_priest = w.entities.values().find(|e| e.owner == Some(me) && is_priest(w, e)).map(|e| e.id);
        let theirs = w.entities.values().find(|e| e.owner.is_some_and(|o| o != me) && is_priest(w, e)).map(|e| e.id);
        if let (Some((px, py)), Some(captive)) = (mine, theirs) {
            let mut spots: Vec<(i32, i32)> = (-16..=10).flat_map(|dy| (-16..=10).map(move |dx| (px + dx, py + dy))).collect();
            spots.sort_by_key(|&(x, y)| ((x + 3 - px).pow(2) + (y + 3 - py).pow(2), y, x));
            let spots = spots.into_iter();
            let land = |w: &ns_sim::World, x: i32, y: i32| (y..y + 7).all(|cy| (x..x + 7).all(|cx| w.cell(cx, cy).is_some_and(|c| matches!(c.ground, ns_sim::world::Ground::Island(_)))));
            let ok: Vec<(i32, i32)> = spots.filter(|&(x, y)| land(w, x, y)).collect();
            let altar = ok.into_iter().find_map(|(x, y)| w.spawn("altar", Some(me), x, y));
            if let Some(a) = altar {
                let c = w.entities.get_mut(&captive).unwrap();
                c.stunned = true;
                c.held_by = Some(a);
                c.path.clear();
                // Our Priest is sent to the Altar to perform it.
                if let Some(p) = my_priest {
                    w.entities.get_mut(&p).unwrap().job = ns_sim::world::Job::Attend(a);
                }
                let e = &w.entities[&a];
                println!("autotest: staged a captive on Altar {a} at ({}, {}), complete {}, Priest at ({px}, {py})", e.x, e.y, e.complete());
            }
        }
    }
    // `NS_AUTOTEST_STAGE=fence` (local games): two Barricade posts and a
    // selected Sun Cannon beside the Priest, shot as `-fence.png`.
    if altar_shots.0 == 0
        && matches!(game.net, session::Net::Local)
        && game.world.tick >= 2 * TICK_HZ as u64
        && std::env::var("NS_AUTOTEST_STAGE").is_ok_and(|v| v == "fence")
    {
        let me = game.me;
        let w = &mut game.world;
        if altar_shots.1 == 0.0 {
            let priest = w.entities.values().find(|e| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Priest)).map(|e| (e.x, e.y));
            if let Some((px, py)) = priest {
                let land = |w: &ns_sim::World, x: i32, y: i32| (y..y + 3).all(|cy| (x..x + 3).all(|cx| w.cell(cx, cy).is_some_and(|c| c.ground != ns_sim::world::Ground::Sky)));
                let spots: Vec<(i32, i32)> = (-12..=6).flat_map(|dy| (-12..=6).map(move |dx| (px + dx, py + dy))).collect();
                let pair = spots.iter().copied().find(|&(x, y)| land(w, x, y) && land(w, x + 8, y) && w.footprint_free(x, y, 3, 3) && w.footprint_free(x + 8, y, 3, 3));
                if let Some((x, y)) = pair {
                    w.spawn("sunfence", Some(me), x, y);
                    w.spawn("sunfence", Some(me), x + 8, y);
                    let c = spots.iter().copied().find(|&(cx, cy)| land(w, cx, cy) && w.footprint_free(cx, cy, 3, 3) && (cy - y).abs() > 3);
                    if let Some((cx, cy)) = c {
                        ui.selected = w.spawn("suncannon", Some(me), cx, cy);
                    }
                    if let Ok(mut t) = cam.single_mut() {
                        t.translation.x = (x + 5) as f32 * sprites::CELL_W;
                        t.translation.y = -((y + 1) as f32 * sprites::CELL_H);
                    }
                    println!("autotest: staged fences at ({x}, {y})");
                }
            }
            altar_shots.1 = now;
        } else if now - altar_shots.1 > 1.5 {
            let path = settings.screenshot.clone().unwrap_or_else(|| PathBuf::from("autotest.png"));
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("autotest").to_string();
            let shot = path.with_file_name(format!("{stem}-fence.png"));
            println!("autotest: fence at tick {} -> {}", game.world.tick, shot.display());
            commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(shot));
            altar_shots.0 = 9;
        }
    }
    // `NS_AUTOTEST_STAGE=stream` (local games): a Sun Workshop beside the
    // Priest and a Sun Cannon laid from it a few cells off; the Storm Power
    // Stream is shot on its way as `-stream.png`.
    if altar_shots.0 == 0
        && matches!(game.net, session::Net::Local)
        && game.world.tick >= 2 * TICK_HZ as u64
        && std::env::var("NS_AUTOTEST_STAGE").is_ok_and(|v| v == "stream")
    {
        let me = game.me;
        let w = &mut game.world;
        if altar_shots.1 == 0.0 {
            let priest = w.entities.values().find(|e| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Priest)).map(|e| (e.x, e.y));
            let shop_type = w.rules.units.values().find(|r| r.workshop && r.theme == Some(ns_formats::Theme::Sun) && r.has_art).map(|r| r.name.clone());
            if let (Some((px, py)), Some(shop_type)) = (priest, shop_type) {
                let land = |w: &ns_sim::World, x: i32, y: i32, n: i32| (y..y + n).all(|cy| (x..x + n).all(|cx| w.cell(cx, cy).is_some_and(|c| c.ground != ns_sim::world::Ground::Sky)));
                let spots: Vec<(i32, i32)> = (-14..=8).flat_map(|dy| (-14..=8).map(move |dx| (px + dx, py + dy))).collect();
                let ok: Vec<(i32, i32)> = spots.iter().copied().filter(|&(x, y)| land(w, x, y, 4)).collect();
                let shop = ok.into_iter().find_map(|(x, y)| w.spawn(&shop_type, Some(me), x, y));
                if let Some(shop) = shop {
                    w.entities.get_mut(&shop).unwrap().work = vec!["sunCannon".into()];
                    let (sx, sy) = (w.entities[&shop].x, w.entities[&shop].y);
                    let ok: Vec<(i32, i32)> = spots.iter().copied().filter(|&(x, y)| land(w, x, y, 3) && ((x - sx).abs() + (y - sy).abs()) >= 9).collect();
                    let far = ok.into_iter().find_map(|(x, y)| w.spawn("suncannon", Some(me), x, y));
                    if let Some(u) = far {
                        w.entities.get_mut(&u).unwrap().built_permille = 0;
                        let (ux, uy) = (w.entities[&u].x, w.entities[&u].y);
                        if let Ok(mut t) = cam.single_mut() {
                            t.translation.x = ((sx + ux) / 2 + 2) as f32 * sprites::CELL_W;
                            t.translation.y = -(((sy + uy) / 2 + 2) as f32 * sprites::CELL_H);
                        }
                        println!("autotest: staged a stream from ({sx}, {sy}) to ({ux}, {uy})");
                    }
                }
            }
            altar_shots.1 = now;
        } else if now - altar_shots.1 > 0.35 {
            let path = settings.screenshot.clone().unwrap_or_else(|| PathBuf::from("autotest.png"));
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("autotest").to_string();
            let shot = path.with_file_name(format!("{stem}-stream.png"));
            println!("autotest: stream at tick {} -> {}", game.world.tick, shot.display());
            commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(shot));
            altar_shots.0 = 9;
        }
    }
    // `NS_AUTOTEST_STAGE=dudes` (local games): a Sun Workshop near the
    // Priest destroyed, its Nimbians running for the Temple; a second later
    // an explosion among them sets them alight. Shot as `-dudes.png`.
    if altar_shots.0 == 0
        && matches!(game.net, session::Net::Local)
        && game.world.tick >= 2 * TICK_HZ as u64
        && std::env::var("NS_AUTOTEST_STAGE").is_ok_and(|v| v == "dudes")
    {
        let me = game.me;
        let w = &mut game.world;
        if altar_shots.1 == 0.0 {
            let priest = w.entities.values().find(|e| e.owner == Some(me) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Priest)).map(|e| (e.x, e.y));
            let shop_type = w.rules.units.values().find(|r| r.workshop && r.theme == Some(ns_formats::Theme::Sun) && r.has_art).map(|r| r.name.clone());
            if let (Some((px, py)), Some(shop_type)) = (priest, shop_type) {
                let land = |w: &ns_sim::World, x: i32, y: i32, n: i32| (y..y + n).all(|cy| (x..x + n).all(|cx| w.cell(cx, cy).is_some_and(|c| c.ground != ns_sim::world::Ground::Sky)));
                // As far from the Priest (and so the Temple) as there is room.
                let mut ok: Vec<(i32, i32)> = (-24..=24).flat_map(|dy| (-24..=24).map(move |dx| (px + dx, py + dy))).filter(|&(x, y)| land(w, x, y, 8)).collect();
                ok.sort_by_key(|&(x, y)| std::cmp::Reverse((x - px).pow(2) + (y - py).pow(2)));
                if let Some(shop) = ok.into_iter().find_map(|(x, y)| w.spawn(&shop_type, Some(me), x, y)) {
                    let (sx, sy) = (w.entities[&shop].x, w.entities[&shop].y);
                    w.harm(shop, i64::MAX / 4, None);
                    if let Ok(mut t) = cam.single_mut() {
                        t.translation.x = (sx + 3) as f32 * sprites::CELL_W;
                        t.translation.y = -((sy + 3) as f32 * sprites::CELL_H);
                    }
                    println!("autotest: {} Nimbians out of a Workshop at ({sx}, {sy})", w.dudes.len());
                }
            }
            altar_shots.1 = now;
        } else if altar_shots.2 == 0.0 && now - altar_shots.1 > 0.6 {
            if let Some(d) = w.dudes.first() {
                let (x, y) = d.cell();
                w.kaboom(x, y);
            }
            altar_shots.2 = now;
        } else if altar_shots.2 > 0.0 && now - altar_shots.2 > 1.2 {
            let path = settings.screenshot.clone().unwrap_or_else(|| PathBuf::from("autotest.png"));
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("autotest").to_string();
            let shot = path.with_file_name(format!("{stem}-dudes.png"));
            println!("autotest: {} Nimbians, {} alight, at tick {} -> {}", w.dudes.len(), w.dudes.iter().filter(|d| d.burning()).count(), w.tick, shot.display());
            commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(shot));
            altar_shots.0 = 9;
        }
    }
    // A captive on an Altar, and its Sacrifice: the camera goes there and
    // a shot of each is saved (`-captive.png`, `-sacrifice.png`).
    {
        let w = &game.world;
        let altar = w.entities.values().find(|a| {
            w.rules.get(&a.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Altar) && w.entities.values().any(|p| p.held_by == Some(a.id))
        });
        if let Some(a) = altar {
            let want = if a.runes >= 2 { 2 } else { 1 };
            // The camera goes there first; the shot follows a second later.
            if want > altar_shots.0 {
                if let Ok(mut t) = cam.single_mut() {
                    let (cx, cy) = a.center();
                    t.translation.x = cx as f32 / ns_sim::UNIT as f32 * sprites::CELL_W;
                    t.translation.y = -(cy as f32 / ns_sim::UNIT as f32 * sprites::CELL_H);
                }
            }
            if want > altar_shots.0 && altar_shots.1 <= 0.0 {
                altar_shots.1 = now;
            } else if want > altar_shots.0 && now - altar_shots.1 > 1.0 {
                let path = settings.screenshot.clone().unwrap_or_else(|| PathBuf::from("autotest.png"));
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("autotest").to_string();
                let shot = path.with_file_name(format!("{stem}-{}.png", if want == 2 { "sacrifice" } else { "captive" }));
                println!("autotest: altar at tick {} -> {}", w.tick, shot.display());
                commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(shot));
                *altar_shots = (want, 0.0, 0.0);
            }
        }
    }
    let w = &game.world;
    let sim_secs = w.tick as f64 / TICK_HZ as f64;
    let shot_at = (limit * 0.5).min(60.0);
    let path = settings.screenshot.clone().unwrap_or_else(|| PathBuf::from("autotest.png"));
    let shoot = |commands: &mut Commands, path: PathBuf| {
        println!("autotest: screenshot at tick {} -> {}", w.tick, path.display());
        commands
            .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
            .observe(bevy::render::view::screenshot::save_to_disk(path));
    };
    // Stages: close-up of the home island, the production window with its
    // cost menu, the menu bar with an info gump, then the whole board.
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("autotest").to_string();
    let named = |suffix: &str| path.with_file_name(format!("{stem}-{suffix}.png"));
    match stats.1 {
        0 if sim_secs >= shot_at || w.winner.is_some() => {
            shoot(&mut commands, path.clone());
            *stats = (stats.0, 1, now);
        }
        1 if now - stats.2 > 0.5 => {
            gumps.outcome_closed = true;
            gumps.production = true;
            let first = hud::palette(&game).first().map(|r| r.name.clone());
            gumps.popup = first.map(|n| (n, Vec2::new(250.0, 160.0)));
            *stats = (stats.0, 2, now);
        }
        2 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("production"));
            *stats = (stats.0, 3, now);
        }
        3 if now - stats.2 > 0.4 => {
            gumps.production = false;
            gumps.popup = None;
            gumps.menu = Some(3);
            let me = game.me;
            let temple = w.entities.values().find(|e| e.owner == Some(me) && e.foot_x >= 5).map(|e| e.id);
            gumps.info = temple.map(|id| (gump::Info::Unit(id), Vec2::new(330.0, 70.0)));
            *stats = (stats.0, 4, now);
        }
        4 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("menus"));
            *stats = (stats.0, 5, now);
        }
        5 if now - stats.2 > 0.4 => {
            // The Chat Window with a public and a private message, and a
            // unit's help page in the Tell viewer.
            gumps.menu = None;
            gumps.info = None;
            gumps.chat = true;
            gumps.chat_input = "allies: on my way".into();
            let other = w.players.iter().find(|p| p.id != game.me).map(|p| p.name.clone()).unwrap_or_default();
            let unit = hud::palette(game).iter().find(|r| r.theme.is_some()).map(|r| r.name.clone()).unwrap_or("priest".into());
            for text in ["Greetings, Furies!".to_string(), format!("{other}: shall we ally?")] {
                let (to, text) = tell::recipients(game, &text);
                chats.push(ns_sim::CommandKind::Chat { to, text });
            }
            // A mission shows its briefing (F8) instead.
            // `NS_AUTOTEST_STAGE=sacmenu`: the Sacrifice menu instead.
            let page = match &game.mission {
                Some(m) => tell::Page::Mission(m.clone(), String::new()),
                None if std::env::var("NS_AUTOTEST_STAGE").is_ok_and(|v| v == "sacmenu") => {
                    let w = &game.world;
                    let upgrade = if w.can_upgrade_altar(game.me) { "1" } else { "" };
                    tell::Page::Tell("SacrificeMenu".into(), vec![String::new(), w.gift_altar_level(game.me).to_string(), upgrade.into()])
                }
                None => tell::Page::Help(format!("{unit}Type")),
            };
            // Network peers show their Chat Window unobstructed.
            if matches!(game.net, session::Net::Local) {
                tell::open(&mut gumps, game, &sprites, page);
            }
            *stats = (stats.0, 6, now);
        }
        6 if now - stats.2 > 0.6 => {
            shoot(&mut commands, named("tell"));
            *stats = (stats.0, 7, now);
        }
        7 if now - stats.2 > 0.4 => {
            gumps.tell = None;
            gumps.chat = false;
            gumps.chat_shown = false;
            gumps.bar = true;
            gumps.menu = Some(0);
            *stats = (stats.0, 8, now);
        }
        8 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("game-menu"));
            *stats = (stats.0, 9, now);
        }
        9 if now - stats.2 > 0.4 => {
            gumps.menu = Some(2);
            gumps.sub = Some(gump::OPT_VOLUME);
            *stats = (stats.0, 10, now);
        }
        10 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("options"));
            *stats = (stats.0, 11, now);
        }
        11 if now - stats.2 > 0.4 => {
            gumps.menu = None;
            gumps.sub = None;
            gumps.bar = false;
            tell::open(&mut gumps, game, &sprites, tell::Page::Players);
            *stats = (stats.0, 12, now);
        }
        12 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("players"));
            *stats = (stats.0, 13, now);
        }
        13 if now - stats.2 > 0.4 => {
            // The bottom tab panel (`--tabs`), folded, under the Stat page.
            settings.tabs = true;
            tell::open(&mut gumps, game, &sprites, tell::Page::Stats);
            *stats = (stats.0, 14, now);
        }
        14 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("stats"));
            // A chat line from another player selects the Chat tab
            // (commandSelectMyTab), which opens the panel.
            if let Some(from) = w.players.iter().map(|p| p.id).find(|&id| id != game.me) {
                game.chat.push(session::ChatLine { from, to: 0, private: false, text: "Your tabs are showing".into(), at: now });
            }
            *stats = (stats.0, 100, now);
        }
        100 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("tabs-chat"));
            *stats = (stats.0, 15, now);
        }
        15 if now - stats.2 > 0.4 => {
            gumps.tell = None;
            gumps.chat = false;
            settings.tabs = false;
            if let Ok(mut t) = cam.single_mut() {
                t.translation.x = w.width as f32 * sprites::CELL_W / 2.0;
                t.translation.y = -(w.height as f32 * sprites::CELL_H / 2.0);
                t.scale = Vec3::splat(1.15);
            }
            *stats = (stats.0, 16, now);
        }
        16 if now - stats.2 > 0.3 => {
            shoot(&mut commands, named("overview"));
            *stats = (stats.0, 17, now);
        }
        17 if now - stats.2 > 0.4 => {
            // "Did You Know?", the startup tip page.
            if let Ok(mut t) = cam.single_mut() {
                t.scale = Vec3::splat(0.5);
            }
            tell::open(&mut gumps, game, &sprites, tell::tips_page(3));
            *stats = (stats.0, 18, now);
        }
        18 if now - stats.2 > 0.5 => {
            shoot(&mut commands, named("tips"));
            *stats = (stats.0, 19, now);
        }
        19 if now - stats.2 > 0.4 => {
            // "Declare a Draw" (not in missions): every seat this process
            // plays offers one; network peers each offer their own.
            gumps.tell = None;
            if w.winner.is_none() && game.mission.is_none() {
                let local = matches!(game.net, session::Net::Local);
                for p in w.players.iter().filter(|p| p.alive && (local || p.id == game.me)) {
                    game.outbox.push(ns_sim::Command { player: p.id, kind: ns_sim::CommandKind::Draw { on: true } });
                }
                println!("autotest: declaring a draw");
                *stats = (stats.0, 20, now);
            } else {
                *stats = (stats.0, 21, now);
            }
        }
        20 if game.world.drawn || now - stats.2 > 6.0 => {
            println!("autotest: drawn={} at tick {}", game.world.drawn, game.world.tick);
            *stats = (stats.0, 21, now);
        }
        21 if now - stats.2 > 0.6 => {
            shoot(&mut commands, named("draw"));
            *stats = (stats.0, 22, now);
        }
        22 if now - stats.2 > 0.4 => {
            // "Cursor Snap To Grid": a bridge piece held with the cursor
            // 85% into a cell, snapped and then gliding.
            gumps.tell = None;
            gumps.outcome_closed = true;
            let first = w.pieces(game.me).iter().position(Option::is_some);
            ui.tool = first.map_or(hud::Tool::Sell, hud::Tool::Bridge);
            if let Ok(t) = cam.single() {
                let (cx, cy) = ((t.translation.x / sprites::CELL_W).floor(), (-t.translation.y / sprites::CELL_H).floor());
                ui.pin = Some(Vec2::new((cx + 0.85) * sprites::CELL_W, -(cy + 0.85) * sprites::CELL_H));
            }
            settings.prefs.snap = true;
            *stats = (stats.0, 23, now);
        }
        23 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("snap-on"));
            settings.prefs.snap = false;
            *stats = (stats.0, 24, now);
        }
        24 if now - stats.2 > 0.4 => {
            shoot(&mut commands, named("snap-off"));
            settings.prefs.snap = true;
            *stats = (stats.0, 25, now);
        }
        25 if now - stats.2 > 0.4 => {
            ui.pin = None;
            ui.tool = hud::Tool::None;
            *stats = (stats.0, 26, now);
        }
        _ => {}
    }
    let w = &game.world;
    let done = sim_secs >= limit || w.winner.is_some();
    // Give the screenshot a moment to reach the disk.
    if done && stats.1 == 26 && now - stats.2 > 1.0 {
        stats.0 += 1;
        if stats.0 == 1 {
            let bridges = w.cells.iter().filter(|c| matches!(c.ground, ns_sim::Ground::Bridge(_))).count();
            let report = format!(
                "{{\"role\":\"{}\",\"tick\":{},\"sim_seconds\":{:.1},\"winner_team\":{},\"entities\":{},\"bridge_cells\":{},\"desync\":{},\"players\":[{}],\"checksum\":\"{:016x}\"}}",
                match game.net {
                    session::Net::Local => "local",
                    session::Net::Host(_) => "host",
                    session::Net::Client(_) => "client",
                },
                w.tick,
                sim_secs,
                w.winner.map(|t| t.to_string()).unwrap_or("null".into()),
                w.entities.len(),
                bridges,
                game.desync.map(|t| t.to_string()).unwrap_or("null".into()),
                w.players
                    .iter()
                    .map(|p| format!("{{\"name\":\"{}\",\"alive\":{},\"storm_power\":{}}}", p.name, p.alive, p.storm_power))
                    .collect::<Vec<_>>()
                    .join(","),
                w.checksum()
            );
            println!("autotest report: {report}");
            let _ = std::fs::write(path.with_extension("json"), &report);
            let ok = w.tick > 0 && w.entities.len() > 2 && bridges > 0 && game.desync.is_none();
            if game.mission.is_some() {
                // Then "Restart Mission" from the Game menu.
                println!("autotest: Restart Mission");
                gumps.leave = Some(Some(game.origin.clone()));
                *restart = (1, now, ok);
            } else if settings.front_test.is_some() {
                // With --front-test: leave through "Main Menu" and capture
                // the start screens (checks that the match is taken down).
                println!("autotest: {}; leaving to the main menu", if ok { "ok" } else { "FAILED" });
                gumps.leave = Some(None);
            } else {
                exit.write(if ok { AppExit::Success } else { AppExit::from_code(3) });
            }
        }
    }
    for c in chats {
        game.issue(c);
    }
}
