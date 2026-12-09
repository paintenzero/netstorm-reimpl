//! The front end, as the original builds it.
//!
//! The start screen is `titleMenu.gif` with `TitleMenuGump`'s buttons. Most of them open pages of `d/tell.english` in
//! the Tell viewer, as their commands name them: Campaign the `[Campaign]`
//! page (one entry per campaign guide, `d/guide*.english`, whose
//! `[Overview]` lists its missions), Demo `[DEMOVILLE]` (three demo
//! battles) and Credits the `[Credits]` pages. Help and Options open
//! pop-up menus at the button. Multiplayer (`GoMultiplayer`)
//! enters the Challenge area, the Serenisphere (`sphere.rs`). Intro plays
//! the intro movie (`intro.rs`). Before the start screen come the
//! publishers' logos, and on it the Welcome or tip page (`intro.rs`).
//!
//! The buttons use the sandy marble, fortGump `A01`. The start-screen marble
//! `K00` (from `startmen.gif`) was dithered for a palette that is not on the
//! disc: drawn with any palette that is (`nstool palette-fit fortGump 61`),
//! it comes out as coloured noise.

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::gump::{front_menu, popup_menu, spawn_tree, text_button, Align, El, Hit, Layout, MenuAction, UiFonts, RED, SCREEN_H, WHITE};
use crate::sprites::Sprites;
use crate::tell::{self, Page, Tell};
use crate::{AppState, Lobby, Settings, SharedRules, Start};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen {
    Main,
    /// The intro movie (`intro.rs`).
    Intro,
    /// One of the logos shown at startup, by its index in
    /// [`crate::intro::SPLASH`].
    Splash(usize),
}

/// The start screen's pop-up menus.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Popup {
    Help,
    Options,
}

#[derive(Clone, PartialEq)]
pub(crate) enum Act {
    Absorb,
    Go(Screen),
    Begin(Start),
    Quit,
    /// Open a page of `d/tell.english`.
    Page(&'static str),
    /// Something in the open page.
    Tell(Hit),
    /// Open a pop-up menu.
    Popup(Popup),
    /// Something in a pop-up menu.
    Menu(MenuAction),
    LobbyStart,
    LobbyCancel,
}

#[derive(Resource)]
pub struct Front {
    pub screen: Screen,
    pub error: Option<String>,
    /// Start this match as soon as the start screen is up (Restart Mission,
    /// Next Mission).
    pub auto: Option<Start>,
    /// The running demo was started by "Auto-Demo": any key or click
    /// returns to the start screen.
    pub attract: bool,
    /// Since when nobody touched the start screen.
    idle_since: Option<f64>,
    last_cursor: Option<Vec2>,
    hits: Vec<(Rect, Act)>,
    els: Vec<El>,
    root: Option<Entity>,
    /// The open Tell page.
    pub tell: Option<Tell>,
    /// The open pop-up menu and its open sub-menu.
    pub popup: Option<Popup>,
    sub: Option<usize>,
    /// Whether the intro movie is on the disc (the Intro button).
    pub intro_available: bool,
    /// The intro's picture while it plays.
    pub movie: Option<Handle<Image>>,
}

impl Default for Front {
    fn default() -> Self {
        Self {
            screen: Screen::Main,
            error: None,
            auto: None,
            attract: false,
            idle_since: None,
            last_cursor: None,
            hits: Vec::new(),
            els: Vec::new(),
            root: None,
            tell: None,
            popup: None,
            sub: None,
            intro_available: false,
            movie: None,
        }
    }
}

/// What the lobby dialog shows; filled by the networking system.
#[derive(Resource, Default)]
pub struct LobbyView {
    pub title: String,
    pub lines: Vec<String>,
    pub can_start: bool,
    pub start: bool,
    pub cancel: bool,
}

/// The original start-screen buttons in `TitleMenuGump`'s slots and what they do: Campaign, Multiplayer, Demo
/// and Help in the first row; then Edit (only with `mayEditMissions`, which
/// no release sets), Intro (only when the `introMovie` file exists),
/// Credits, Options and Quit.
fn main_buttons(intro: bool) -> [[(&'static str, Act); 4]; 2] {
    let intro = if intro { ("Intro", Act::Go(Screen::Intro)) } else { ("", Act::Absorb) };
    [
        [
            ("Campaign", Act::Page("Campaign")),
            ("Multiplayer", Act::Begin(Start::Sphere)),
            ("Demo", Act::Page("Demoville")),
            ("Help", Act::Popup(Popup::Help)),
        ],
        [intro, ("Credits", Act::Page("Credits")), ("Options", Act::Popup(Popup::Options)), ("Quit", Act::Quit)],
    ]
}

/// `TitleMenuGump`'s layout: every button as wide as
/// the widest, rows centred on the screen with 4 pixels between buttons,
/// the first at y = 190 and the second at y = 213.
fn main_layout(intro: bool) -> Vec<(&'static str, f32, f32, Act)> {
    let mut v = Vec::new();
    for (row, y) in main_buttons(intro).into_iter().zip([190.0, 213.0]) {
        let row: Vec<_> = row.into_iter().filter(|b| !b.0.is_empty()).collect();
        let total = row.len() as f32 * (BUTTON.x + 4.0) - 4.0;
        let mut x = ((640.0 - total) * 0.5).floor();
        for (label, act) in row {
            v.push((label, x, y, act));
            x += BUTTON.x + 4.0;
        }
    }
    v
}

/// A `TextButtonGump`, as on the start screen: 75 by 19 pixels.
const BUTTON: Vec2 = Vec2::new(75.0, 19.0);

fn button(l: &mut Layout<Act>, label: &str, x: f32, y: f32, w: f32, hover: Option<&Act>, act: Act) {
    text_button(l, label, x, y, w, BUTTON.y, hover == Some(&act), true);
    l.hit(x, y, w, BUTTON.y, act);
}

fn dialog(l: &mut Layout<Act>, x: f32, y: f32, w: f32, h: f32, title: &str) {
    l.panel(x, y, w, h);
    l.hit(x, y, w, h, Act::Absorb);
    l.text(title, x + 16.0, y + 10.0, w - 32.0, 22.0, 18.0, true, WHITE, Align::Left);
}

#[allow(clippy::too_many_arguments)]
pub fn front(
    mut commands: Commands,
    mut front: ResMut<Front>,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    fonts: Res<UiFonts>,
    mut window: Query<&mut Window, With<PrimaryWindow>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut typed: MessageReader<KeyboardInput>,
    mut settings: ResMut<Settings>,
    rules: Res<SharedRules>,
    mut lobby: ResMut<Lobby>,
    mut lobby_view: ResMut<LobbyView>,
    (state, mut next): (Res<State<AppState>>, ResMut<NextState<AppState>>),
    mut exit: MessageWriter<AppExit>,
    mut ui_scale: ResMut<UiScale>,
    time: Res<Time>,
) {
    let Ok(mut win) = window.single_mut() else { return };
    let scale = (win.height() / SCREEN_H).max(0.25);
    // The UI is laid out on the 640x480 canvas (`canvas.rs`), which is
    // pixel-doubled onto the window; `scale` only maps the cursor.
    if ui_scale.0 != 1.0 {
        ui_scale.0 = 1.0;
    }
    let sw = win.width() / scale;
    let ox = ((sw - 640.0) / 2.0).max(0.0);
    let cursor = win.cursor_position().map(|c| c / scale);
    let in_lobby = *state.get() == AppState::Lobby;
    let at_title = !in_lobby && front.screen == Screen::Main && front.tell.is_none() && front.popup.is_none();

    // "Auto-Demo": a minute without input at the start screen plays the
    // demo battle (`[BLANK]`: `$Timeout=60,StartDemo,DemoStormRages`).
    let now = time.elapsed_secs_f64();
    let touched = !typed.is_empty() || buttons.get_just_pressed().next().is_some() || cursor != front.last_cursor;
    front.last_cursor = cursor;
    if touched || !at_title || front.idle_since.is_none() {
        front.idle_since = Some(now);
    }
    let mut act: Option<Act> = front.auto.take().map(Act::Begin);
    let auto_demo = settings.prefs.auto_demo && settings.autotest.is_none() && settings.front_test.is_none();
    // `NETSTORM_AUTO_DEMO_SECS` shortens the wait (for testing).
    let wait = std::env::var("NETSTORM_AUTO_DEMO_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(AUTO_DEMO_AFTER);
    if act.is_none() && auto_demo && front.idle_since.is_some_and(|t| now - t > wait) {
        front.idle_since = None;
        front.attract = true;
        info!("Auto-Demo: starting the demo battle");
        act = Some(Act::Begin(Start::Demo(AUTO_DEMO.into())));
    }
    // A page's `$Timeout` (the credits turn their own pages).
    if let Some(t) = front.tell.as_mut() {
        let opened = *t.opened.get_or_insert(now);
        if let Some((secs, b)) = &t.doc.timeout {
            if now - opened >= *secs && settings.front_test.is_none() {
                t.opened = Some(f64::INFINITY);
                let b = b.clone();
                t.doc.buttons.push(b);
                let i = t.doc.buttons.len() - 1;
                act = Some(Act::Tell(Hit::TellButton(i)));
            }
        }
    }

    // Keyboard: Escape, Enter and F1.
    for ev in typed.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match &ev.logical_key {
            Key::Escape => {
                act = Some(if in_lobby {
                    Act::LobbyCancel
                } else if front.popup.is_some() || front.tell.is_some() || front.screen != Screen::Main {
                    Act::Go(Screen::Main)
                } else {
                    Act::Quit
                })
            }
            Key::Enter if in_lobby => act = Some(Act::LobbyStart),
            Key::F1 if at_title => act = Some(Act::Menu(MenuAction::GeneralHelp)),
            _ => {}
        }
    }
    let hover = cursor.and_then(|c| front.hits.iter().rev().find(|(r, _)| r.contains(c)).map(|(_, a)| a.clone()));
    if buttons.just_pressed(MouseButton::Left) {
        match hover.clone() {
            Some(h) => act = Some(h),
            // A click outside a pop-up menu closes it.
            None if front.popup.is_some() => act = Some(Act::Go(Screen::Main)),
            None => {}
        }
    }
    let globals = |k: &str| settings.prefs.global(k);
    if let Some(a) = act {
        match a {
            Act::Absorb => {}
            Act::Go(s) => {
                front.screen = s;
                front.error = None;
                front.tell = None;
                front.popup = None;
            }
            Act::Page(section) => {
                front.popup = None;
                front.tell = Some(Tell::new(Page::Tell(section.into(), Vec::new()), tell::build_with(&Page::Tell(section.into(), Vec::new()), None, &sprites, &globals), Vec::new()));
            }
            Act::Popup(p) => {
                front.popup = if front.popup == Some(p) { None } else { Some(p) };
                front.sub = None;
            }
            Act::Menu(MenuAction::Sub(i)) => front.sub = if front.sub == Some(i) { None } else { Some(i) },
            Act::Menu(m) => {
                front.popup = None;
                front.sub = None;
                let page = match m {
                    MenuAction::GeneralHelp => Some(Page::Help("F1Help".into())),
                    MenuAction::TechHelp => Some(Page::TechHelp(crate::techhelp::START.into(), None)),
                    MenuAction::Version => Some(Page::Tell("About".into(), Vec::new())),
                    _ => {
                        crate::gump::apply_option(&m, &mut settings, &mut win);
                        None
                    }
                };
                if let Some(page) = page {
                    let doc = tell::build_with(&page, None, &sprites, &|k| settings.prefs.global(k));
                    front.tell = Some(Tell::new(page, doc, Vec::new()));
                }
            }
            Act::Tell(hit) => {
                let globals = |k: &str| settings.prefs.global(k);
                let current = front.tell.take();
                let (page, start) = tell_hit(hit, current, &sprites, &globals);
                front.tell = page;
                match start {
                    Some(TellExit::Begin(s)) => act_begin(&mut front, &mut commands, &settings, &rules, &sprites, &mut lobby, &mut next, s),
                    Some(TellExit::Quit) => {
                        exit.write(AppExit::Success);
                    }
                    Some(TellExit::Tip(arg)) => {
                        if let Some(page) = tell::tell_tip(&mut settings.prefs.next_tip, &arg) {
                            let doc = tell::build_with(&page, None, &sprites, &|k| settings.prefs.global(k));
                            front.tell = Some(Tell::new(page, doc, Vec::new()));
                        }
                        settings.save_prefs();
                    }
                    // "No More Tips" (`Config,tellTips=0`).
                    Some(TellExit::Config(kv)) => {
                        if let Some((k, v)) = kv.split_once('=') {
                            settings.prefs.set_config(k, v);
                            settings.save_prefs();
                        }
                    }
                    None => {}
                }
            }
            Act::Begin(start) => act_begin(&mut front, &mut commands, &settings, &rules, &sprites, &mut lobby, &mut next, start),
            Act::Quit => {
                exit.write(AppExit::Success);
            }
            Act::LobbyStart => lobby_view.start = true,
            Act::LobbyCancel => lobby_view.cancel = true,
        }
    }
    // `<$Config,...>` of a page just shown.
    if let Some(t) = front.tell.as_mut() {
        if !t.doc.config.is_empty() {
            for (k, v) in t.doc.config.drain(..) {
                settings.prefs.set_config(&k, &v);
            }
            settings.save_prefs();
        }
    }

    let fullscreen = win.mode != bevy::window::WindowMode::Windowed;
    let mut l: Layout<Act> = Layout { els: Vec::new(), hits: Vec::new(), sprites: &mut sprites, images: &mut images };
    l.fill(0.0, 0.0, sw, SCREEN_H, Color::BLACK);
    if let Some(bg) = l.sprites.gif(l.images, "d/titleMenu.gif", None) {
        l.image(&bg, ox, 0.0, bg.w as f32, bg.h as f32, 1.0);
    }
    let h = hover.as_ref();
    if in_lobby {
        lobby_dialog(&mut l, &lobby_view, ox, h);
    } else if let Some(mut t) = front.tell.take() {
        tell::draw_at(&mut l, &mut t, h, ox, 640.0, 640.0, SCREEN_H, &Act::Tell);
        front.tell = Some(t);
    } else {
        match front.screen {
            Screen::Main => {
                for (label, x, y, a) in main_layout(front.intro_available) {
                    button(&mut l, label, ox + x, y, BUTTON.x, h, a);
                }
                // The pop-up opens with its top-left corner at the middle of
                // the button's top edge.
                if let Some(p) = front.popup {
                    let want = Act::Popup(p);
                    if let Some((_, x, y, _)) = main_layout(front.intro_available).into_iter().find(|b| b.3 == want) {
                        let items = front_menu(p == Popup::Help, &settings, fullscreen);
                        popup_menu(&mut l, &items, ox + x + BUTTON.x / 2.0, y, h, front.sub, &|h: Hit| match h {
                            Hit::Menu(m) => Act::Menu(m),
                            _ => Act::Absorb,
                        });
                    }
                }
            }
            Screen::Intro => {
                l.fill(0.0, 0.0, sw, SCREEN_H, Color::BLACK);
                if let Some(m) = &front.movie {
                    let img = crate::sprites::SpriteImage { handle: m.clone(), x0: 0, y0: 0, w: 640, h: 320 };
                    l.image(&img, ox, crate::intro::TOP, 640.0, 320.0, 1.0);
                }
            }
            // A 640x480 logo over the whole screen, in its own palette.
            Screen::Splash(i) => {
                l.fill(0.0, 0.0, sw, SCREEN_H, Color::BLACK);
                if let Some((gif, col)) = crate::intro::SPLASH.get(i) {
                    if let Some(img) = l.sprites.gif(l.images, gif, Some(col)) {
                        l.image(&img, ox, 0.0, img.w as f32, img.h as f32, 1.0);
                    }
                }
            }
        }
    }
    if let Some(e) = &front.error {
        l.text(e.clone(), ox, 450.0, 640.0, 18.0, 14.0, true, RED, Align::Center);
    }
    let Layout { els, hits, .. } = l;
    front.hits = hits;
    if els != front.els {
        if let Some(root) = front.root.take() {
            commands.entity(root).despawn();
        }
        front.root = Some(spawn_tree(&mut commands, &fonts, &mut images, &els));
        front.els = els;
    }
}

/// How a page's button leaves the start screen, or what it changes.
enum TellExit {
    Begin(Start),
    Quit,
    /// `TellTip` with its argument (the tip page's buttons).
    Tip(String),
    /// `Config,name=value`.
    Config(String),
}

/// Follows a hit in the open page: links and `Tell` buttons go to other
/// pages (`Blank` closes the viewer); `MissionBegin`, `StartDemo`,
/// `GoMultiplayer` and `RequestQuitApp` leave the start screen.
fn tell_hit(hit: Hit, current: Option<Tell>, sprites: &Sprites, globals: tell::Globals) -> (Option<Tell>, Option<TellExit>) {
    let Some(t) = current else { return (None, None) };
    let b = match &hit {
        Hit::TellLink(target) => return (tell::follow_from(Some(t), None, sprites, target, globals), None),
        Hit::TellBack => {
            let keep = t.clone();
            return (tell::back_from(Some(t), None, sprites, globals).or(Some(keep)), None);
        }
        Hit::TellClose => return (None, None),
        Hit::TellButton(i) => t.doc.buttons.get(*i).cloned(),
        Hit::TellMenu(i) => t.doc.menu.get(*i).map(|m| crate::markup::Button { label: m.label.clone(), action: m.action.clone(), target: m.target.clone() }),
        _ => return (Some(t), None),
    };
    let Some(b) = b else { return (Some(t), None) };
    let target = b.target.trim().to_string();
    match b.action.as_str() {
        "Tell" => (tell::follow_from(Some(t), None, sprites, &target, globals), None),
        "MissionBegin" => (None, Some(TellExit::Begin(Start::Mission(target)))),
        "StartDemo" => (None, Some(TellExit::Begin(Start::Demo(target)))),
        "GoMultiplayer" => (None, Some(TellExit::Begin(Start::Sphere))),
        "RequestQuitApp" | "QuitApp" => (None, Some(TellExit::Quit)),
        "TellTip" => (None, Some(TellExit::Tip(target))),
        "Config" => (None, Some(TellExit::Config(target))),
        _ => (None, None),
    }
}

#[allow(clippy::too_many_arguments)]
fn act_begin(
    front: &mut Front,
    commands: &mut Commands,
    settings: &Settings,
    rules: &SharedRules,
    sprites: &Sprites,
    lobby: &mut Lobby,
    next: &mut NextState<AppState>,
    start: Start,
) {
    front.error = None;
    if let Err(e) = crate::begin(commands, settings, rules, sprites, lobby, next, start) {
        front.error = Some(e);
    }
}

/// What `--front-test` captures, in order.
pub const TEST_VIEWS: [&str; 16] =
    ["splash0", "splash1", "main", "welcome", "welcome2", "tips", "campaign", "guide", "demo", "credits", "about", "help", "options", "intro", "techhelp", "techhelp-topic"];

/// Sets up one of [`TEST_VIEWS`].
pub fn test_view(front: &mut Front, view: &str, sprites: &Sprites, settings: &Settings) {
    front.screen = Screen::Main;
    front.popup = None;
    front.tell = None;
    let page = match view {
        "campaign" => Some(Page::Tell("Campaign".into(), Vec::new())),
        "guide" => Some(Page::Guide("guide2".into(), "Overview".into())),
        "demo" => Some(Page::Tell("Demoville".into(), Vec::new())),
        "credits" => Some(Page::Tell("Credits".into(), Vec::new())),
        "about" => Some(Page::Tell("About".into(), Vec::new())),
        "welcome" | "welcome2" => Some(Page::Tell("Welcome".into(), Vec::new())),
        "tips" => Some(tell::tips_page(3)),
        "techhelp" => Some(Page::TechHelp(crate::techhelp::START.into(), None)),
        // A topic with a picture.
        "techhelp-topic" => {
            let file = crate::techhelp::START;
            let hash = sprites.help_file(file).and_then(|h| h.topic_hash(h.topics.iter().position(|t| t.title == "Color Settings")?));
            Some(Page::TechHelp(file.into(), hash))
        }
        _ => None,
    };
    match view {
        "help" => front.popup = Some(Popup::Help),
        "options" => front.popup = Some(Popup::Options),
        "intro" => front.screen = Screen::Intro,
        "splash0" => front.screen = Screen::Splash(0),
        "splash1" => front.screen = Screen::Splash(1),
        _ => {}
    }
    if let Some(p) = page {
        let doc = tell::build_with(&p, None, sprites, &|k| settings.prefs.global(k));
        let mut t = Tell::new(p, doc, Vec::new());
        // Welcome's OK leads to its second page (three buttons with Back).
        if view == "welcome2" {
            t = tell::follow_from(Some(t), None, sprites, "Welcome2", &|k| settings.prefs.global(k)).expect("Welcome2");
        }
        // Scrolled to the topic's picture.
        if view == "techhelp-topic" {
            t.scroll = t.doc.lines.iter().position(|l| l.icon.is_some()).map_or(0, |i| i.saturating_sub(2));
        }
        front.tell = Some(t);
    }
}

/// Removes the front end when a match starts.
pub fn cleanup(mut commands: Commands, mut front: ResMut<Front>) {
    if let Some(root) = front.root.take() {
        commands.entity(root).despawn();
    }
    front.els.clear();
    front.hits.clear();
    front.screen = Screen::Main;
    front.tell = None;
    front.popup = None;
}

/// Seconds at the start screen before "Auto-Demo" starts the demo.
const AUTO_DEMO_AFTER: f64 = 60.0;

/// The battle Auto-Demo plays.
const AUTO_DEMO: &str = "DemoStormRages";

fn lobby_dialog(l: &mut Layout<Act>, view: &LobbyView, ox: f32, h: Option<&Act>) {
    let (x, y, w) = (ox + 150.0, 110.0, 340.0);
    let hh = 70.0 + view.lines.len() as f32 * 17.0 + 36.0;
    dialog(l, x, y, w, hh, if view.title.is_empty() { "Network Game" } else { &view.title });
    for (i, line) in view.lines.iter().enumerate() {
        l.text(line.clone(), x + 18.0, y + 40.0 + i as f32 * 17.0, w - 36.0, 17.0, 13.0, true, WHITE, Align::Left);
    }
    if view.can_start {
        button(l, "Start", x + 18.0, y + hh - 30.0, BUTTON.x, h, Act::LobbyStart);
    }
    button(l, "Cancel", x + w - 92.0, y + hh - 30.0, BUTTON.x, h, Act::LobbyCancel);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::Prefs;

    fn sprites() -> Option<Sprites> {
        let dir = ns_formats::find_game_dir()?;
        Some(Sprites::new(ns_formats::GameData::load(&dir, &[]).ok()?))
    }

    fn open(sprites: &Sprites, prefs: &Prefs, section: &str) -> Tell {
        let page = Page::Tell(section.into(), Vec::new());
        let doc = tell::build_with(&page, None, sprites, &|k| prefs.global(k));
        Tell::new(page, doc, Vec::new())
    }

    fn menu(t: &Tell) -> Vec<(String, Option<bool>, bool)> {
        t.doc.menu.iter().map(|m| (m.label.clone(), m.checked, m.enabled)).collect()
    }

    #[test]
    fn campaign_pages_follow_the_guides_and_saved_progress() {
        let Some(sprites) = sprites() else { return };
        let mut prefs = Prefs::default();
        let t = open(&sprites, &prefs, "Campaign");
        assert_eq!(t.doc.title, "Campaign");
        let labels: Vec<_> = menu(&t).into_iter().map(|m| m.0).collect();
        assert_eq!(labels, ["Early Missions", "---", "Struggle For Freedom", "A Nation Rises", "Complete Victory"]);
        // "Struggle For Freedom" leads to guide2's overview: its first
        // mission is open, the rest wait for the one before.
        let (g, exit) = tell_hit(Hit::TellMenu(2), Some(t), &sprites, &|k| prefs.global(k));
        assert!(exit.is_none());
        let g = g.unwrap();
        assert_eq!(g.page, Page::Guide("guide2".into(), "overview".into()));
        assert_eq!(g.doc.title, "Struggle For Freedom");
        let m = menu(&g);
        assert_eq!(m[0], ("1 The War Begins!".into(), Some(false), true));
        assert_eq!(m[1], ("2 Master of Whirligigs".into(), Some(false), false));
        // Winning The War Begins checks it and opens the next.
        prefs.set_config("DoneTheWarBegins", "1");
        assert_eq!(prefs.done, ["thewarbegins"]);
        let doc = tell::build_with(&g.page, None, &sprites, &|k| prefs.global(k));
        assert_eq!(doc.menu[0].checked, Some(true));
        assert!(doc.menu[1].enabled);
        // Picking a mission starts it; Back returns to the Campaign page.
        let (_, exit) = tell_hit(Hit::TellMenu(0), Some(g.clone()), &sprites, &|k| prefs.global(k));
        assert!(matches!(exit, Some(TellExit::Begin(Start::Mission(m))) if m == "TheWarBegins"));
        let back = g.doc.buttons.iter().position(|b| b.label == "Back").unwrap();
        let (c, _) = tell_hit(Hit::TellButton(back), Some(g), &sprites, &|k| prefs.global(k));
        assert_eq!(c.unwrap().doc.title, "Campaign");
    }

    #[test]
    fn demo_and_credits_pages() {
        let Some(sprites) = sprites() else { return };
        let prefs = Prefs::default();
        let d = open(&sprites, &prefs, "Demoville");
        let labels: Vec<_> = menu(&d).into_iter().map(|m| m.0).collect();
        assert_eq!(labels, ["The Storm Rages", "Demo of \"Guard My Back\"", "Demo of \"Dissolved Alliance\""]);
        let (_, exit) = tell_hit(Hit::TellMenu(1), Some(d), &sprites, &|k| prefs.global(k));
        assert!(matches!(exit, Some(TellExit::Begin(Start::Demo(m))) if m == "GuardMyBack"));
        // The credits turn their pages every 20 seconds, and More turns them
        // at once.
        let c = open(&sprites, &prefs, "Credits");
        assert_eq!(c.doc.title, "NetStorm Credits");
        let (secs, b) = c.doc.timeout.clone().unwrap();
        assert_eq!((secs, b.action.as_str(), b.target.as_str()), (20.0, "Tell", "Credits1"));
        let more = c.doc.buttons.iter().position(|b| b.label == "More").unwrap();
        let (c1, _) = tell_hit(Hit::TellButton(more), Some(c), &sprites, &|k| prefs.global(k));
        assert!(c1.unwrap().doc.lines.iter().any(|l| l.text().contains("John Miles")));
    }
}
