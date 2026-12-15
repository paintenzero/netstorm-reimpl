//! The original in-game interface, rebuilt from the CD's `fortGump`, `mana`
//! and `icon` art, from the strings and layout constants in NetStorm.exe and
//! from the in-game help (`d/help.english`, "NetStorm User Interface").
//!
//! The screen is laid out in the original 640x480 pixel space, drawn into a
//! 480-row canvas and pixel-doubled onto the window (`canvas.rs`):
//!
//! * **Combat gump** (`CombatGump.cpp`, `ProductionGump::initialize`). An 80-pixel bar down the left edge: the stone
//!   "protractor" texture (fortGump `A02`) and the Storm Power box (`A04`).
//!   The amount is drawn in 20-pixel bold Arial (font 3), yellow below 2000
//!   and red below 1000 ("Storm Power Available Window"), followed by the
//!   storm crystal (`A03`). Below them sit the bridge pieces two by two,
//!   then the produced items, and at the bottom the Sky Overview.
//! * **Knowledge window** (F6, "View Knowledge"): rows of knowledge per
//!   element with marble cells. Units you cannot afford show red. Clicking a
//!   cell opens the cost menu (`FortGump::build`), right-click
//!   opens its help.
//! * **Menu bar** (`MenuGump.cpp`): Game, View,
//!   Options, Players and About, with the original items and hot keys,
//!   check marks and sub-menus. Escape shows it.
//! * **Info gumps** (right-click): a marble panel with the `I00`-`I03`
//!   corner ornaments. Units list owner, alignment and class with "View
//!   Learned Knowledge", "Salvage gains N", "About" and "Player >"; players
//!   list their priest and alliances with "View Player Info", "Ignore chat",
//!   "Find Priest!", "Send 1000" and "Request/Break Alliance".
//! * **Chat Window** (F3) and the **Tell** viewer for help pages, mission
//!   briefings and the player list: see [`crate::tell`].
//!
//! Fonts are the original's: GDI Arial 14/20 bold and 12/14 regular, loaded from the system. Liberation Sans is the
//! metric-compatible fallback.

use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::ui::widget::NodeImageMode;
use bevy::window::{MonitorSelection, PrimaryWindow, WindowMode};
use ns_formats::Theme;
use ns_sim::bridge::PIECES;
use ns_sim::world::{bit, EntityId, Ground, GIFT, MAX_PIECES};
use ns_sim::{CommandKind, Kind, PlayerId, UnitRules};

use crate::hud::{palette, MainCamera, Tool, Ui};
use crate::session::{Game, Net};
use crate::sprites::{SpriteImage, Sprites, Tint, CELL_H, CELL_W};
use crate::tell::{self, Page, Tell};

/// Height of the original screen; the UI is scaled so this fills the window.
pub const SCREEN_H: f32 = 480.0;
/// Width of the combat gump.
pub const BAR_W: f32 = 80.0;
pub(crate) const MENU_H: f32 = 16.0;
const MENU_TITLES: [&str; 5] = ["Game", "View", "Options", "Players", "About"];
/// The bridge pieces' ContentsViewGump: its top, one slot's cell and the
/// scale its pieces are drawn at (`ProductionGump::initialize`).
const PIECE_Y: f32 = 26.0;
const PIECE_CELL: Vec2 = Vec2::new(40.0, 36.0);
const PIECE_SCALE: f32 = 0.63;
/// The units' ContentsViewGump (one column, at least six rows) sits under
/// the pieces' three rows of 36 and reaches the Sky Overview's whammy bar:
/// `ProductionGump`'s layout sets its height to the
/// bar's less its top, so on a 480-line screen each of the six rows is
/// 266 / 6 pixels tall.
const UNIT_Y: f32 = PIECE_Y + 3.0 * 36.0;
const UNIT_H: f32 = MINIMAP_BAR_Y - UNIT_Y;
/// The Sky Overview fills the bar below the whammy bar at y = 400
/// (UberGump constructor): 480 - 405 rows.
const MINIMAP_H: f32 = 75.0;
/// The horizontal whammy bar above the Sky Overview: 80x5 at y = 400, marble
/// A01, top and bottom edges (flags 0x2A00000).
const MINIMAP_BAR_Y: f32 = 400.0;
/// Font slot 0 (initFonts: a 14-pixel cell, weight 700) as an em size:
/// Arial's em is 2048/2288 of its cell.
pub(crate) const FONT0: f32 = 12.5;
/// Font slot 3 (a 20-pixel cell, bold) as an em size.
const FONT3: f32 = 20.0 * 2048.0 / 2288.0;
/// Seconds between steps of the shown Storm Power (one gump idle at the
/// original's 30 frames a second).
const POWER_STEP: f64 = 1.0 / 30.0;
const CELL: Vec2 = Vec2::new(72.0, 110.0);
const ROW_H: f32 = 16.0;

pub(crate) const WHITE: Color = Color::srgb(1.0, 1.0, 1.0);
/// `colorYellow` and `colorRed`: `findColor` of (255,255,22) and
/// (255,22,22) in `gifcloud.col`, entries 218 and 254. Retail captures show
/// the Storm Power digits in exactly these, and white in (255,255,255).
pub(crate) const YELLOW: Color = Color::srgb_u8(239, 188, 45);
pub(crate) const GOLD: Color = Color::srgb(0.91, 0.75, 0.36);
pub(crate) const RED: Color = Color::srgb_u8(255, 0, 0);

#[derive(Resource, Clone)]
pub struct UiFonts {
    pub regular: Handle<Font>,
    pub bold: Handle<Font>,
    pub serif: Handle<Font>,
    pub serif_bold: Handle<Font>,
    pub mono: Handle<Font>,
    /// Text rendered with GDI (`gdifont.rs`), by what was rendered.
    pub bitmaps: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<TextKey, Option<TextImage>>>>,
}

/// A text element as `gdifont::render` draws it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct TextKey {
    spans: Vec<(String, [u8; 4])>,
    style: crate::gdifont::Style,
    wrap: Option<u32>,
    align: Align,
    shadow: Option<[u8; 4]>,
}

fn rgba8(c: Color) -> [u8; 4] {
    let s = c.to_srgba();
    [s.red, s.green, s.blue, s.alpha].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The GDI rendering of a text element as an image and its size, cached;
/// `None` where GDI is not available.
/// A GDI-rendered text block and where its first baseline is.
#[derive(Clone)]
pub struct TextImage {
    image: Handle<Image>,
    w: f32,
    h: f32,
    ascent: f32,
    /// The measured width (advance plus shadow), without the padding.
    advance: f32,
}

fn text_image(
    fonts: &UiFonts,
    images: &mut Assets<Image>,
    spans: &[(String, Color)],
    face: Face,
    size: f32,
    bold: bool,
    wrap: Option<f32>,
    align: Align,
    shadow: Option<Color>,
) -> Option<TextImage> {
    let key = TextKey {
        spans: spans.iter().map(|(s, c)| (s.clone(), rgba8(*c))).collect(),
        style: crate::gdifont::Style::from_em(face, size, bold),
        wrap: wrap.map(|w| w.max(1.0).floor() as u32),
        align,
        shadow: shadow.map(rgba8),
    };
    let mut cache = fonts.bitmaps.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hit) = cache.get(&key) {
        return hit.clone();
    }
    if cache.len() > 4096 {
        cache.clear();
    }
    let made = crate::gdifont::render(&key.spans, &key.style, key.wrap, align, key.shadow).map(|b| {
        let mut img = crate::sprites::make_image(b.w, b.h, b.rgba);
        img.sampler = bevy::image::ImageSampler::nearest();
        TextImage { image: images.add(img), w: b.w as f32, h: b.h as f32, ascent: b.ascent as f32, advance: b.advance as f32 }
    });
    cache.insert(key, made.clone());
    made
}

/// A typeface of the original's font slots (`initFonts`): the configurable `fontFaceName` (Arial in the released
/// builds, Times New Roman in the May 1997 screenshots) and Courier New.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Face {
    Sans,
    Serif,
    Mono,
}

/// The drop shadow most gumps draw under their text.
pub(crate) const SHADOW: Option<Color> = Some(Color::srgba(0.0, 0.0, 0.0, 0.85));

/// Loads Arial, Times New Roman and Courier New (or their Liberation
/// equivalents) from the system font folders.
pub fn load_fonts(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(w) = std::env::var("WINDIR") {
        dirs.push(std::path::Path::new(&w).join("Fonts"));
    }
    for d in [
        "C:/Windows/Fonts",
        "/usr/share/fonts/truetype/msttcorefonts",
        "/usr/share/fonts/truetype/liberation",
        "/usr/share/fonts/truetype/liberation2",
        "/usr/share/fonts/liberation-sans",
        "/usr/share/fonts/liberation",
        "/Library/Fonts",
        "/System/Library/Fonts/Supplemental",
    ] {
        dirs.push(d.into());
    }
    let mut find = |names: &[&str]| -> Handle<Font> {
        for d in &dirs {
            for n in names {
                if let Ok(bytes) = std::fs::read(d.join(n)) {
                    return fonts.add(Font::from_bytes(bytes));
                }
            }
        }
        Handle::default()
    };
    let regular = find(&["arial.ttf", "Arial.ttf", "LiberationSans-Regular.ttf"]);
    let bold = find(&["arialbd.ttf", "Arial Bold.ttf", "Arial_Bold.ttf", "LiberationSans-Bold.ttf"]);
    let serif = find(&["times.ttf", "Times New Roman.ttf", "LiberationSerif-Regular.ttf"]);
    let serif_bold = find(&["timesbd.ttf", "Times New Roman Bold.ttf", "LiberationSerif-Bold.ttf"]);
    let mono = find(&["cour.ttf", "Courier New.ttf", "LiberationMono-Regular.ttf"]);
    commands.insert_resource(UiFonts { regular, bold, serif, serif_bold, mono, bitmaps: Default::default() });
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
    /// A `TextButtonGump` label (`draw`): inside the
    /// outline, (width - 2 - text width) / 2 + 2 from the button's left,
    /// the text width without the shadow's column.
    Button,
}

/// One drawn element in logical screen pixels. The tree is rebuilt only
/// when the list changes.
#[derive(Clone, PartialEq)]
pub(crate) enum El {
    Img { img: Handle<Image>, x: f32, y: f32, w: f32, h: f32, alpha: f32, tile: bool },
    Fill { x: f32, y: f32, w: f32, h: f32, color: Color },
    Outline { x: f32, y: f32, w: f32, h: f32, color: Color },
    Text { spans: Vec<(String, Color)>, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool, align: Align, icon: Option<(Handle<Image>, f32, f32)>, shadow: Option<Color>, face: Face },
    /// Text with a picture inside it: `head`, the picture, then `tail`.
    Inline { head: Vec<(String, Color)>, icon: (Handle<Image>, f32, f32), tail: Vec<(String, Color)>, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool },
}

#[derive(Clone, PartialEq, Debug)]
pub enum MenuAction {
    // Game
    Objectives,
    Restart,
    MainMenu,
    Quit,
    // View
    HideBuildings,
    ToggleChat,
    Home,
    ViewPriest,
    Knowledge,
    HideOwnership,
    PlayerList,
    // Options
    WindowMode,
    ToggleSound,
    Music,
    Wind,
    Swap,
    Volume(u8),
    MusicVolume(u8),
    EdgeScroll,
    Snap,
    AutoDemo,
    Tips,
    Pause,
    Faster,
    Slower,
    // Players
    PlayerMenu(PlayerId),
    ViewPlayerInfo(PlayerId),
    IgnoreChat(PlayerId),
    FindPriest(PlayerId),
    Send(PlayerId),
    Ally(PlayerId, bool),
    /// A confirmation page of `d/tell.english` ("Leave Battle In Shame").
    Confirm(String),
    /// "Declare a Draw" (offer, or withdraw the offer).
    Draw,
    // About
    GeneralHelp,
    /// "Technical Help" on the start screen's Help menu.
    TechHelp,
    Version,
    // Unit menu
    About(String),
    Salvage(EntityId),
    /// "Drop Storm Crystal": the walker puts its crystal down.
    DropCrystal(EntityId),
    /// Fill a Workshop's Production Slot with Knowledge.
    Slot(EntityId, String),
    Upgrade(EntityId),
    /// A transport lets its captive Priest go.
    Release(EntityId),
    /// A transport (or the Priest) casts its Spell.
    Cast(EntityId),
    /// The Priest prays for Devastation (multiplayer only).
    Pray(EntityId),
    Meltdown(EntityId),
    /// An entry shown greyed out, which does nothing.
    Greyed,
    /// The Priest is to raise this Temple or Altar: choose where.
    Raise(String),
    /// Open the sub-menu of item `n` of the open menu.
    Sub(usize),
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Hit {
    Absorb,
    Piece(usize),
    Stock(String),
    Minimap,
    Cell(String),
    Build(String),
    MenuTitle(usize),
    Menu(MenuAction),
    CloseOutcome,
    TellLink(String),
    TellButton(usize),
    /// A `$Menu` or `$Checked` entry of the open page.
    TellMenu(usize),
    TellBack,
    TellClose,
    Chat,
    /// A chat list tab of the bottom tab panel (`--tabs`).
    Tool(usize),
    /// The bottom tab panel's up arrow: open the panel, or scroll back.
    PanelUp,
    /// The bottom tab panel's down arrow: scroll on, or fold the panel.
    PanelDown,
    /// The marble bar above the Chat Window: drag to resize it.
    ChatBar,
    /// The Chat Window's scroll arrows.
    ChatUp,
    ChatDown,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Info {
    Unit(EntityId),
    Player(PlayerId),
}

#[derive(Resource)]
pub struct Gumps {
    /// The Knowledge window (F6).
    pub production: bool,
    pub minimap: bool,
    /// The menu bar is shown (Escape).
    pub bar: bool,
    pub menu: Option<usize>,
    /// Open sub-menu (index of its item in the open menu).
    pub sub: Option<usize>,
    pub popup: Option<(String, Vec2)>,
    pub info: Option<(Info, Vec2)>,
    /// Help page, briefing or list in the Tell viewer.
    pub tell: Option<Tell>,
    /// Typing into the Chat Window: its input line is shown and takes the
    /// keyboard (Enter).
    pub chat: bool,
    /// The Chat Window strip is up (F3, Enter, or an incoming line).
    pub chat_shown: bool,
    /// Height of the Chat Window strip, set by dragging the bar above it.
    pub chat_h: f32,
    /// Dragging the bar above the Chat Window: the cursor's offset from
    /// the bar's top.
    chat_drag: Option<f32>,
    pub chat_input: String,
    /// F2: buildings are drawn translucent.
    pub hide_buildings: bool,
    /// F7: island ownership markers are hidden.
    pub hide_ownership: bool,
    /// Shift+digit screen positions.
    pub bookmarks: [Option<Vec2>; 10],
    cycle: usize,
    /// Leave the battle: to the start screen, or restart with this start.
    pub(crate) leave: Option<Option<crate::Start>>,
    /// The mission briefing was shown.
    pub briefed: bool,
    /// A tutorial's scripted steps (`tutorialNumber`).
    pub tutorial: Option<crate::tutorial::Tutorial>,
    /// "View Home Temple" was used this frame (a tutorial step listens).
    pub viewed_home: bool,
    /// The cursor is over the interface; the board ignores mouse input.
    pub over: bool,
    pub debug: bool,
    /// The victory or defeat picture was dismissed.
    pub outcome_closed: bool,
    /// When this player offered a draw; withdrawn unanswered after
    /// [`DRAW_WAIT`] seconds ("DrawNotAccepted").
    pub draw_at: Option<f64>,
    /// The "Draw" page was shown.
    draw_told: bool,
    /// A mission's `[Succeeded]` or `[Failed]` page has been shown.
    mission_told: bool,
    pub cursor: Option<Vec2>,
    /// `--tabs`: the bottom tab panel is shown (set each frame).
    pub tabs: bool,
    /// `--tabs`: the panel is open (80 pixels) rather than folded.
    pub panel_open: bool,
    /// `--tabs`: the selected chat list tab ([`CHAT_LISTS`]).
    pub chat_list: usize,
    /// `--tabs`: the players on the Friends, List 1, List 2 and List 3 tabs.
    pub lists: [u32; 4],
    /// How many chat lines the Chat Window (or `--tabs` panel) is scrolled back.
    pub chat_scroll: usize,
    /// When the newest chat line seen by the tab column arrived.
    chat_seen: f64,
    hits: Vec<(Rect, Hit)>,
    els: Vec<El>,
    root: Option<Entity>,
    minimap_img: Option<Handle<Image>>,
    /// What the minimap image was last built from (tick / 10, scroll,
    /// view box).
    minimap_key: Option<(u64, IVec2, IRect)>,
    /// The Sky Overview's scroll in its own pixels (MinimapGump +0xa0/+0xa4).
    minimap_scroll: IVec2,
    /// The view box it was last centred on.
    minimap_view: Option<IRect>,
    /// The left button went down on the Sky Overview and is still held.
    minimap_drag: bool,
    /// The board area right of the combat gump, in board cells.
    view: Rect,
    /// The Storm Power amount shown and when it last moved.
    power_shown: Option<(i64, f64)>,
    /// The box's flash (flashMoney): steps left and
    /// when the last one was taken. The amount is hidden on odd steps.
    power_flash: Option<(u32, f64)>,
}

impl Default for Gumps {
    fn default() -> Self {
        Self {
            production: false,
            minimap: true,
            bar: false,
            menu: None,
            sub: None,
            popup: None,
            info: None,
            tell: None,
            chat: false,
            chat_shown: false,
            chat_h: tell::CHAT_STRIP,
            chat_drag: None,
            chat_input: String::new(),
            hide_buildings: false,
            hide_ownership: false,
            bookmarks: [None; 10],
            cycle: 0,
            leave: None,
            briefed: false,
            tutorial: None,
            viewed_home: false,
            over: false,
            debug: false,
            outcome_closed: false,
            draw_at: None,
            draw_told: false,
            mission_told: false,
            cursor: None,
            tabs: false,
            panel_open: false,
            chat_list: 1,
            lists: [0; 4],
            chat_scroll: 0,
            chat_seen: 0.0,
            hits: Vec::new(),
            els: Vec::new(),
            root: None,
            minimap_img: None,
            minimap_key: None,
            minimap_scroll: IVec2::ZERO,
            minimap_view: None,
            minimap_drag: false,
            view: Rect::default(),
            power_shown: None,
            power_flash: None,
        }
    }
}

impl Gumps {
    pub fn open_info(&mut self, info: Info, at: Vec2) {
        self.info = Some((info, at));
        self.menu = None;
        self.sub = None;
        self.popup = None;
    }

    /// Takes down the interface tree (the match is over).
    pub fn teardown(&mut self, commands: &mut Commands) {
        if let Some(root) = self.root.take() {
            commands.entity(root).despawn();
        }
        *self = Gumps::default();
    }
}

/// Element order, labels and lit mana gems (`mana.type`: wind, rain,
/// thunder, sun; lines 4-7 are the lit ones) of the knowledge rows.
const ELEMENTS: [(Theme, &str, &str); 4] =
    [(Theme::Sun, "SUN", "A08"), (Theme::Wind, "WIND", "A05"), (Theme::Rain, "RAIN", "A06"), (Theme::Thunder, "THUN.", "A07")];

pub(crate) fn theme_name(t: Option<Theme>) -> &'static str {
    match t {
        Some(Theme::Sun) => "Sun",
        Some(Theme::Wind) => "Wind",
        Some(Theme::Rain) => "Rain",
        Some(Theme::Thunder) => "Thunder",
        None => "None",
    }
}

fn class_name(k: Kind) -> &'static str {
    match k {
        Kind::Shooter => "Weapon",
        Kind::Aviary => "Aviary",
        Kind::Battery => "Energy",
        Kind::Blocker | Kind::Fence => "Defense",
        Kind::Factory => "Factory",
        Kind::Priest => "Priest",
        Kind::Altar => "Temple",
        Kind::Geyser => "Geyser",
        Kind::Nugget => "Nugget",
        Kind::Mobile => "Unit",
        Kind::Spell | Kind::Obelisk => "Spell",
        Kind::Other => "Structure",
    }
}

/// Element list and hit regions under construction.
pub(crate) struct Layout<'a, H = Hit> {
    pub els: Vec<El>,
    pub hits: Vec<(Rect, H)>,
    pub sprites: &'a mut Sprites,
    pub images: &'a mut Assets<Image>,
}

impl<H> Layout<'_, H> {
    pub fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.els.push(El::Fill { x, y, w, h, color });
    }
    pub fn outline(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.els.push(El::Outline { x, y, w, h, color });
    }
    pub fn image(&mut self, img: &SpriteImage, x: f32, y: f32, w: f32, h: f32, alpha: f32) {
        self.els.push(El::Img { img: img.handle.clone(), x, y, w, h, alpha, tile: false });
    }
    /// A texture tiled over a box from the screen's origin, as
    /// `drawPanelRect` does: the texel at screen (x, y) is (x mod w, y mod h)
    /// wherever the box is. (Checked on the retail 1.05 screenshot: of every
    /// phase, (0, 0) fits all three whammy bars best.)
    pub fn tiled(&mut self, img: &SpriteImage, x: f32, y: f32, w: f32, h: f32) {
        let dx = (x.round() as i32).rem_euclid(img.w.max(1) as i32) as u32;
        let dy = (y.round() as i32).rem_euclid(img.h.max(1) as i32) as u32;
        let handle = self.sprites.rolled(self.images, img, dx, dy);
        self.els.push(El::Img { img: handle, x, y, w, h, alpha: 1.0, tile: true });
    }
    pub fn gump(&mut self, label: &str) -> Option<SpriteImage> {
        self.sprites.by_label(self.images, "fortGump", label)
    }
    /// A fortGump frame through the light or dark lookaside.
    pub fn gump_shaded(&mut self, label: &str, light: bool) -> Option<SpriteImage> {
        self.sprites.by_label_shaded(self.images, "fortGump", label, light)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, s: impl Into<String>, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool, color: Color, align: Align) {
        self.els.push(El::Text { spans: vec![(s.into(), color)], x, y, w, h, size, bold, align, icon: None, shadow: SHADOW, face: Face::Sans });
    }
    #[allow(clippy::too_many_arguments)]
    pub fn spans(&mut self, spans: Vec<(String, Color)>, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool) {
        self.els.push(El::Text { spans, x, y, w, h, size, bold, align: Align::Left, icon: None, shadow: SHADOW, face: Face::Sans });
    }
    /// Text in a given face, with an optional drop shadow colour.
    #[allow(clippy::too_many_arguments)]
    pub fn styled(&mut self, spans: Vec<(String, Color)>, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool, face: Face, shadow: Option<Color>, align: Align) {
        self.els.push(El::Text { spans, x, y, w, h, size, bold, align, icon: None, shadow, face });
    }
    /// Text without the drop shadow (a `TC` without flag 2, as in the Chat
    /// Window's `StyledTextGump`).
    #[allow(clippy::too_many_arguments)]
    pub fn plain_spans(&mut self, spans: Vec<(String, Color)>, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool) {
        self.els.push(El::Text { spans, x, y, w, h, size, bold, align: Align::Left, icon: None, shadow: None, face: Face::Sans });
    }
    pub fn hit(&mut self, x: f32, y: f32, w: f32, h: f32, hit: H) {
        self.hits.push((Rect::new(x, y, x + w, y + h), hit));
    }
    /// A sprite scaled down to fit the box, centred.
    pub fn fit(&mut self, img: &SpriteImage, x: f32, y: f32, w: f32, h: f32, alpha: f32) {
        let s = (w / img.w as f32).min(h / img.h as f32).min(1.0);
        let (iw, ih) = (img.w as f32 * s, img.h as f32 * s);
        self.image(img, x + (w - iw) / 2.0, y + (h - ih) / 2.0, iw, ih, alpha);
    }
    /// A marble panel with the dialog corner ornaments (fortGump I00-I03).
    pub fn panel(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.fill(x - 1.0, y - 1.0, w + 2.0, h + 2.0, Color::srgba(0.0, 0.0, 0.0, 0.8));
        if let Some(m) = self.gump("A00") {
            self.tiled(&m, x, y, w, h);
        }
        for (label, cx, cy) in [("I00", x, y), ("I01", x + w, y), ("I02", x + w, y + h), ("I03", x, y + h)] {
            if let Some(c) = self.gump(label) {
                self.image(&c, cx + c.x0 as f32, cy + c.y0 as f32, c.w as f32, c.h as f32, 1.0);
            }
        }
    }
    /// The darker inset that holds a gump's actions.
    pub fn inset(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.fill(x, y, w, h, Color::srgba(0.0, 0.0, 0.0, 0.25));
        self.outline(x, y, w, h, Color::srgba(1.0, 1.0, 1.0, 0.25));
    }
}

fn unit_icon(sprites: &mut Sprites, images: &mut Assets<Image>, name: &str) -> Option<SpriteImage> {
    let line = sprites.type_frames(name)?.default;
    sprites.get(images, name, line, false)
}

/// The frame line a `CanonGump` shows for a type that is not a bridge:
/// `CanonDecoder` takes the four-way shooters
/// (`unitUsesCanons`: thunder and rain cannons, wind archers and blockers)
/// through `fourWayShooterCan`, a single `L0` cell, and every other type as
/// its one frame, the `gumpframe` line when it has one (sun archers, bulfs,
/// sun walkers and balloons) and otherwise its default.
fn gump_line(sprites: &Sprites, name: &str) -> Option<usize> {
    let def = &sprites.data.unit(name)?.def;
    let shooter = ["thunderCannon", "rainCannon", "windArcher", "windBlocker"].iter().any(|t| t.eq_ignore_ascii_case(name));
    let by_label = |label: &str| def.frames.iter().position(|f| f.label.eq_ignore_ascii_case(label));
    if shooter {
        return by_label("L00");
    }
    def.frames.iter().position(|f| f.flags.iter().any(|g| g.eq_ignore_ascii_case("gumpframe"))).or(Some(def.default_frame()))
}

/// Marble under a selected item, three pixels in from its cell's corner
/// (`CanonGump::draw`; `marbleFrame` is A00).
fn marble_under(l: &mut Layout, cell: Rect) {
    if let Some(m) = l.gump("A00") {
        l.tiled(&m, cell.min.x + 3.0, cell.min.y + 3.0, cell.width() - 3.0, cell.height() - 3.0);
    }
}

/// `CanonGump::pop` and the
/// `ArtGump`s it makes: `tiles` (board cell, frame line) of `type_name`
/// drawn in `cell`. `getCanonDim` bounds each tile's frame by
/// its canvas, (dx + 2) by (dy + 2) from the hotspot back (the shape
/// header's `dx`, `dy`, `hot_x`, `hot_y`), and the union's right and bottom
/// never above 0. Without a fixed `scale` the box is shrunk to fit the
/// cell with two pixels to spare, never enlarged. The box is centred two
/// pixels right of and below the cell's middle, each tile 16 by 11 pixels
/// times the scale from the last; screen positions are whole pixels, so
/// each tile's position is rounded down, then its hotspot, and VFX draws
/// the scaled bitmap from there ([`Sprites::scaled_line`]). (Checked on the
/// retail captures: bridge pieces and units match index for index.)
fn draw_canon(l: &mut Layout, type_name: &str, tiles: &[(i32, i32, usize)], cell: Rect, scale: Option<f32>, tint: Tint) {
    let head = |line: usize| {
        let bank = l.sprites.data.unit(type_name)?.bank?;
        let f = l.sprites.data.shapes.banks[bank].frames.get(line)?;
        Some((f.hot_x as f32, f.hot_y as f32, f.canvas_x1 as f32, f.canvas_y1 as f32))
    };
    let (mut x0, mut y0, mut x1, mut y1) = (1000.0f32, 1000.0f32, 0.0f32, 0.0f32);
    let mut placed = Vec::new();
    for &(bx, by, line) in tiles {
        let Some((hx, hy, dx, dy)) = head(line) else { continue };
        let (px, py) = (bx as f32 * CELL_W, by as f32 * CELL_H);
        x0 = x0.min(px - hx);
        y0 = y0.min(py - hy);
        x1 = x1.max(px - hx + dx + 2.0);
        y1 = y1.max(py - hy + dy + 2.0);
        placed.push((px, py, hx, hy, line));
    }
    if placed.is_empty() {
        return;
    }
    let (bw, bh) = (x1 - x0, y1 - y0);
    let s = scale.unwrap_or_else(|| {
        let (sx, sy) = ((bw + 2.0) / cell.width(), (bh + 2.0) / cell.height());
        if sx > 1.0 || sy > 1.0 { 1.0 / sx.max(sy) } else { 1.0 }
    });
    let ox = cell.min.x + (cell.width() - bw * s) * 0.5 + 2.0;
    let oy = cell.min.y + (cell.height() - bh * s) * 0.5 + 2.0;
    for (px, py, hx, hy, line) in placed {
        let Some(img) = l.sprites.scaled_line(l.images, type_name, line, tint, s) else { continue };
        let x = ((ox + px * s).floor() + hx * s).floor() + img.x0 as f32;
        let y = ((oy + py * s).floor() + hy * s).floor() + img.y0 as f32;
        l.image(&img, x, y, img.w as f32, img.h as f32, 1.0);
    }
}

/// Estimated width of a string in the original fonts.
pub(crate) fn text_width(s: &str, size: f32, bold: bool) -> f32 {
    s.chars().count() as f32 * size * if bold { 0.56 } else { 0.5 }
}

/// Width of bold sans text at `size` as it will be drawn: measured with
/// GDI where it is at hand, else estimated.
fn drawn_width(s: &str, size: f32) -> f32 {
    let style = crate::gdifont::Style::from_em(Face::Sans, size, true);
    crate::gdifont::measure(&[(s.to_string(), [255; 4])], &style, None).map_or_else(|| text_width(s, size, true), |(w, _)| w as f32 + 2.0)
}

#[allow(clippy::too_many_arguments)]
pub fn gumps(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    fonts: Res<UiFonts>,
    mut window: Query<&mut Window, With<PrimaryWindow>>,
    (buttons, keys): (Res<ButtonInput<MouseButton>>, Res<ButtonInput<KeyCode>>),
    (mut typed, mut wheel): (MessageReader<KeyboardInput>, MessageReader<MouseWheel>),
    mut ui: ResMut<Ui>,
    mut gumps: ResMut<Gumps>,
    mut ui_scale: ResMut<UiScale>,
    mut cam: Query<&mut Transform, With<MainCamera>>,
    mut exit: MessageWriter<AppExit>,
    mut settings: ResMut<crate::Settings>,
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
    let sh = SCREEN_H;
    let cursor = win.cursor_position().map(|c| c / scale);
    gumps.cursor = cursor;
    let now = time.elapsed_secs_f64();

    // The mission briefing opens when the battle starts. Other battles open
    // with nothing: the original tells its tips ("Tell Tips at Startup")
    // at the start screen (`intro.rs`), never in a battle.
    if !gumps.briefed {
        gumps.briefed = true;
        let number = game.mission.as_ref().and_then(|m| sprites.data.mission(m, "english")).and_then(|s| s.int("tutorialNumber"));
        gumps.tutorial = number.and_then(crate::tutorial::Tutorial::new);
        if settings.autotest.is_none() {
            let demo = matches!(game.origin, crate::Start::Demo(_));
            if let (Some(m), true) = (game.mission.clone(), demo) {
                // A demo opens with its mission's `[Demo]` page.
                let has = sprites.data.mission(&m, "english").is_some_and(|s| s.pages.iter().any(|(n, _)| tell::names(n).any(|x| x.eq_ignore_ascii_case("Demo"))));
                if has {
                    tell::open(&mut gumps, &game, &sprites, Page::Mission(m, "Demo".into()));
                }
            } else if let Some(m) = game.mission.clone() {
                tell::open(&mut gumps, &game, &sprites, Page::Mission(m, String::new()));
            }
        }
    }
    // The tutorial's step: F4 and a picked bridge piece are its cues; the
    // next page opens once the player is done with the last.
    if let (Some(mut t), Some(m)) = (gumps.tutorial.take(), game.mission.clone()) {
        let picked = matches!(ui.tool, Tool::Bridge(_));
        let cue = if std::mem::take(&mut gumps.viewed_home) {
            Some(crate::tutorial::Cue::ViewHome)
        } else if picked {
            Some(crate::tutorial::Cue::PickBridge)
        } else {
            game.cue.take()
        };
        // Still after the win: a Sacrifice ends the battle, and the
        // tutorial's last page follows it.
        if game.world.winner.is_none() || game.world.victorious(game.me) {
            let (refuse, page) = t.step(&mut game, cue, now);
            if refuse && picked {
                ui.tool = Tool::None;
                tell::open(&mut gumps, &game, &sprites, Page::Mission(m.clone(), "NoBridgeYet".into()));
            }
            if let Some(page) = page.filter(|_| settings.autotest.is_none()) {
                tell::open(&mut gumps, &game, &sprites, Page::Mission(m.clone(), page.into()));
            }
        }
        if let Some(page) = t.page_due(now, ui.tool != Tool::None) {
            if settings.autotest.is_none() {
                tell::open(&mut gumps, &game, &sprites, Page::Mission(m, page));
            }
        }
        gumps.tutorial = Some(t);
    }
    // A draw offer nobody answered is withdrawn.
    let my_draw = game.world.player(game.me).is_some_and(|p| p.draw);
    match gumps.draw_at {
        Some(_) if !my_draw || game.world.winner.is_some() => gumps.draw_at = None,
        Some(t) if now - t > DRAW_WAIT => {
            gumps.draw_at = None;
            game.issue(CommandKind::Draw { on: false });
            tell::open(&mut gumps, &game, &sprites, Page::Tell("DrawNotAccepted".into(), Vec::new()));
        }
        None if my_draw => gumps.draw_at = Some(now),
        _ => {}
    }
    // Everybody agreed to a draw: the "Draw" page replaces the outcome picture.
    if game.world.drawn && !gumps.draw_told {
        gumps.draw_told = true;
        tell::open(&mut gumps, &game, &sprites, Page::Tell("BattleOver5".into(), Vec::new()));
    }
    // A mission's end: once the victory or defeat picture is closed, the
    // mission's own `[Succeeded]` or `[Failed]` page, whose `<$Config,
    // Done{mission.fileName}=1>` unlocks the next mission of the campaign.
    // A win counts as done even where the script would set it later (the
    // tutorials' last pages, which their scripted steps lead to).
    if let (Some(m), Some(_)) = (game.mission.clone(), game.world.winner) {
        let demo = matches!(game.origin, crate::Start::Demo(_));
        if !gumps.mission_told && gumps.outcome_closed && !game.world.drawn && !demo {
            gumps.mission_told = true;
            let won = game.world.victorious(game.me);
            if won && settings.autotest.is_none() {
                settings.prefs.set_config(&format!("Done{m}"), "1");
                settings.save_prefs();
            }
            let section = if won { "Succeeded" } else { "Failed" };
            if sprites.data.mission(&m, "english").is_some_and(|s| s.pages.iter().any(|(n, _)| tell::names(n).any(|x| x.eq_ignore_ascii_case(section)))) {
                tell::open(&mut gumps, &game, &sprites, Page::Mission(m, section.into()));
            }
        }
    }
    // A Sacrifice in multiplayer play: the Furies' reward to the
    // sacrificer, the news to everybody else.
    if gumps.tell.is_none() && !game.sacrifices.is_empty() {
        let (victim, by) = game.sacrifices.remove(0);
        if game.world.multiplayer {
            let name = |p: PlayerId| game.world.player(p).map(|p| p.name.clone()).unwrap_or_default();
            let page = if by == game.me {
                let w = &game.world;
                if w.player(game.me).is_some_and(|p| p.tech.is_empty()) {
                    // Knowing everything from the start (a battle without
                    // a profile): Storm Power.
                    game.issue(CommandKind::Reward { tech: String::new() });
                    Page::Tell("SacrificeForStormpower".into(), Vec::new())
                } else {
                    // {param.2}: the Altar's level; {param.3}: an Upgrade
                    // is on offer.
                    let upgrade = if w.can_upgrade_altar(game.me) { "1" } else { "" };
                    Page::Tell("SacrificeMenu".into(), vec![String::new(), w.gift_altar_level(game.me).to_string(), upgrade.into()])
                }
            } else if victim == game.me {
                Page::Tell("MultiplayerPriestDead".into(), vec![name(by), String::new()])
            } else {
                Page::Tell("MultiplayerOtherPriestDead".into(), vec![name(victim), name(by)])
            };
            tell::open(&mut gumps, &game, &sprites, page);
        }
    }
    // An alliance request waits for an answer.
    if gumps.tell.is_none() && !game.alliance_offers.is_empty() {
        let from = game.alliance_offers.remove(0);
        if !game.world.counts_as_ally(game.me, from) {
            let name = game.world.player(from).map(|p| p.name.clone()).unwrap_or_default();
            tell::open(&mut gumps, &game, &sprites, Page::Tell("AllianceRequested".into(), vec![name, from.to_string()]));
        }
    }

    // The bottom tab panel (`--tabs`) opens when the chat is typed into and
    // when a line arrives from another player (ChatGump::popupChatText
    // sends commandSelectMyTab to its BottomTabGump).
    gumps.tabs = settings.tabs;
    if settings.tabs && gumps.chat {
        gumps.panel_open = true;
    }
    if let Some(c) = game.chat.last().filter(|c| c.at > gumps.chat_seen) {
        gumps.chat_seen = c.at;
        if settings.tabs && c.from != game.me {
            gumps.panel_open = true;
            gumps.chat_scroll = 0;
        }
        // Every line brings the Chat Window up (ToggleBottomGump 1).
        if !settings.tabs {
            gumps.chat_shown = true;
            gumps.chat_scroll = 0;
        }
    }
    if !settings.tabs && gumps.chat {
        gumps.chat_shown = true;
    }

    // Typing into the Chat Window takes the keyboard.
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let chat_was = gumps.chat;
    if gumps.chat {
        tell::chat_keys(&mut gumps, &mut game, typed.read(), now);
    } else {
        typed.clear();
        hotkeys(&keys, shift, ctrl, &mut game, &mut ui, &mut gumps, &sprites, &mut cam, &mut commands, now);
    }
    if keys.just_pressed(KeyCode::F3) {
        toggle_chat(&mut gumps, settings.tabs);
        game.ui_sounds.push("opengump.wav".into());
    }
    // Enter starts typing and brings the Chat Window up.
    if !chat_was && !settings.tabs && keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]) && gumps.tell.is_none() {
        gumps.chat = true;
        gumps.chat_shown = true;
    }
    if keys.just_pressed(KeyCode::Escape) && !chat_was {
        if gumps.sub.is_some() {
            gumps.sub = None;
        } else if gumps.popup.is_some() {
            gumps.popup = None;
        } else if gumps.menu.is_some() {
            gumps.menu = None;
        } else if gumps.tell.is_some() {
            gumps.tell = None;
        } else if gumps.info.is_some() {
            gumps.info = None;
        } else if gumps.production {
            gumps.production = false;
        } else if ui.tool != Tool::None {
            ui.tool = Tool::None;
        } else {
            // "Escape brings up an options menu at the top of the screen."
            gumps.bar = !gumps.bar;
        }
    }

    // Hit testing against the regions of the last layout (topmost last).
    let hover = cursor.and_then(|c| gumps.hits.iter().rev().find(|(r, _)| r.contains(c)).map(|(_, h)| h.clone()));
    let menubar = gumps.bar || gumps.menu.is_some() || cursor.is_some_and(|c| c.y < 4.0 && c.x > BAR_W);
    gumps.over = hover.is_some() || (menubar && cursor.is_some_and(|c| c.y < MENU_H));

    // The wheel scrolls a Tell page or the Chat Window under the cursor.
    for ev in wheel.read() {
        if let (Some(t), Some(c)) = (gumps.tell.as_mut(), cursor) {
            if t.area.contains(c) {
                t.scroll = if ev.y > 0.0 { t.scroll.saturating_sub(1) } else { (t.scroll + 1).min(t.max_scroll) };
                continue;
            }
        }
        if matches!(hover, Some(Hit::Chat | Hit::ChatUp | Hit::ChatDown)) {
            scroll_chat(&mut gumps, &game, ev.y > 0.0);
        }
    }

    // The board area the player sees, for the Sky Overview's view box.
    if let Ok(t) = cam.single() {
        let s = t.scale.x;
        let half = win.size() * s / 2.0;
        let (cx, cy) = (t.translation.x, -t.translation.y);
        gumps.view = Rect::new(
            (cx - half.x + BAR_W * scale * s) / CELL_W,
            (cy - half.y) / CELL_H,
            (cx + half.x) / CELL_W,
            (cy + half.y) / CELL_H,
        );
    }
    // Holding the button on the Sky Overview keeps moving the view.
    if gumps.minimap_drag {
        match cursor {
            Some(c) if buttons.pressed(MouseButton::Left) => minimap_goto(&mut gumps, &mut cam, c, sh),
            _ => gumps.minimap_drag = false,
        }
    }

    // Dragging the bar above the Chat Window resizes it, keeping the bar
    // 25 pixels from the top and bottom of the screen (WhammyBarGump
    // extents 0x19 and backBufferH - 0x19).
    if let (Some(off), Some(c)) = (gumps.chat_drag, cursor) {
        if buttons.pressed(MouseButton::Left) {
            let bar = (c.y - off).clamp(25.0, sh - 25.0);
            gumps.chat_h = sh - bar - tell::WHAMMY;
        } else {
            gumps.chat_drag = None;
        }
    }

    if buttons.just_pressed(MouseButton::Left) {
        match hover.clone() {
            Some(h) => click(h, cursor.unwrap_or_default(), &mut game, &mut ui, &mut gumps, &sprites, &mut cam, &mut exit, &mut settings, &mut win, now),
            None => {
                // A click on the board closes transient gumps.
                gumps.popup = None;
                gumps.menu = None;
                gumps.sub = None;
                gumps.info = None;
                if !menubar {
                    gumps.production = false;
                }
            }
        }
    }
    if buttons.just_pressed(MouseButton::Right) {
        match &hover {
            // "Right-click on any unit in this window to get more information."
            Some(Hit::Cell(n)) | Some(Hit::Stock(n)) | Some(Hit::Build(n)) => {
                let page = Page::Help(format!("{n}Type"));
                tell::open(&mut gumps, &game, &sprites, page);
            }
            Some(_) => {
                gumps.popup = None;
                gumps.menu = None;
                gumps.sub = None;
            }
            None => {}
        }
    }

    // Build this frame's layout.
    // `$Timeout=Seconds,Action,Target`: `DoNothing` closes the page,
    // `Tell` goes on to another.
    let mut timed_out = None;
    if let Some(t) = gumps.tell.as_mut() {
        let opened = *t.opened.get_or_insert(now);
        if let Some((secs, b)) = &t.doc.timeout {
            if now - opened >= *secs {
                timed_out = Some(b.clone());
            }
        }
    }
    if let Some(b) = timed_out {
        if b.action.eq_ignore_ascii_case("Tell") {
            tell::follow(&mut gumps, &game, &sprites, &b.target);
        } else {
            gumps.tell = None;
        }
    }
    let mut l = Layout { els: Vec::new(), hits: Vec::new(), sprites: &mut sprites, images: &mut images };
    combat_gump(&mut l, &game, &ui, &mut gumps, hover.as_ref(), sh, now);
    if gumps.production {
        production_window(&mut l, &game, hover.as_ref(), sw, sh);
    }
    if let Some((name, at)) = gumps.popup.clone() {
        cost_menu(&mut l, &game, &name, at, hover.as_ref(), sw, sh);
    }
    // `--tabs` puts the chat in the bottom tab panel.
    if settings.tabs {
        tab_panel(&mut l, &game, &gumps, hover.as_ref(), buttons.pressed(MouseButton::Left), now, sw, sh);
    } else {
        tell::chat_window(&mut l, &game, &gumps, now, sw, sh);
    }

    if let Some((info, at)) = gumps.info.clone() {
        if !info_gump(&mut l, &game, &info, at, hover.as_ref(), sw, sh) {
            gumps.info = None;
        }
    }
    messages(&mut l, &game, &gumps, &time, sw);
    // Tell pages sit over the game messages.
    if let Some(mut t) = gumps.tell.take() {
        tell::refresh(&mut t, &game);
        // `<$Config,Name=Value>`: saved once, when the page is first shown.
        if !t.doc.config.is_empty() && settings.autotest.is_none() {
            for (k, v) in t.doc.config.drain(..) {
                settings.prefs.set_config(&k, &v);
            }
            settings.save_prefs();
        }
        tell::draw(&mut l, &mut t, &game, hover.as_ref(), sw, sh);
        gumps.tell = Some(t);
    }
    if menubar {
        menu_bar(&mut l, &game, &gumps, hover.as_ref(), sw, &settings, win.mode != WindowMode::Windowed);
    }
    if !gumps.outcome_closed {
        outcome(&mut l, &game, sw, sh);
    }
    tooltip(&mut l, &game, hover.as_ref(), cursor, sw);
    let Layout { els, hits, .. } = l;
    gumps.hits = hits;
    if els != gumps.els {
        if let Some(root) = gumps.root.take() {
            commands.entity(root).despawn();
        }
        gumps.root = Some(spawn_tree(&mut commands, &fonts, &mut images, &els));
        gumps.els = els;
    }
}

/// The original keyboard commands ("NetStorm User Interface" in the help).
#[allow(clippy::too_many_arguments)]
fn hotkeys(
    keys: &ButtonInput<KeyCode>,
    shift: bool,
    ctrl: bool,
    game: &mut Game,
    ui: &mut Ui,
    gumps: &mut Gumps,
    sprites: &Sprites,
    cam: &mut Query<&mut Transform, With<MainCamera>>,
    commands: &mut Commands,
    now: f64,
) {
    let pressed = |k| keys.just_pressed(k);
    if pressed(KeyCode::F1) {
        let is_help = gumps.tell.as_ref().is_some_and(|t| matches!(t.page, Page::Help(_)));
        if is_help {
            gumps.tell = None;
        } else {
            tell::open(gumps, game, sprites, Page::Help("F1Help".into()));
        }
    }
    if pressed(KeyCode::F2) {
        gumps.hide_buildings = !gumps.hide_buildings;
    }
    if pressed(KeyCode::F4) || pressed(KeyCode::KeyH) {
        center_on_home(game, cam);
        gumps.viewed_home = true;
    }
    if (pressed(KeyCode::F5) && !ctrl) || pressed(KeyCode::KeyP) {
        find_priest(game, game.me, cam);
    }
    if pressed(KeyCode::F6) || pressed(KeyCode::KeyC) {
        gumps.production = !gumps.production;
        gumps.popup = None;
        game.ui_sounds.push("opengump.wav".into());
    }
    if pressed(KeyCode::F7) {
        if shift {
            let path = format!("netstorm-{}.png", game.world.tick);
            commands
                .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(path));
        } else {
            gumps.hide_ownership = !gumps.hide_ownership;
        }
    }
    if pressed(KeyCode::F8) && game.mission.is_some() {
        let m = game.mission.clone().unwrap();
        tell::open(gumps, game, sprites, briefing(gumps, m));
    }
    if pressed(KeyCode::F9) {
        if shift {
            toggle_pause(game, now);
        } else {
            tell::open(gumps, game, sprites, Page::Players);
        }
    }
    if pressed(KeyCode::Pause) {
        toggle_pause(game, now);
    }
    if pressed(KeyCode::F11) {
        gumps.debug = !gumps.debug;
    }
    if pressed(KeyCode::KeyM) {
        gumps.minimap = !gumps.minimap;
    }
    // TAB: "Cycle through the last five units you've placed."
    if pressed(KeyCode::Tab) {
        let ids: Vec<EntityId> = game.recent.iter().rev().filter(|id| game.world.entities.contains_key(id)).copied().collect();
        if !ids.is_empty() {
            gumps.cycle = (gumps.cycle + 1) % ids.len();
            let e = &game.world.entities[&ids[gumps.cycle]];
            look_at(cam, e.x, e.y);
        }
    }
    // Ctrl-F5 or N: "Cycle through all of your Transports."
    if (pressed(KeyCode::F5) && ctrl) || pressed(KeyCode::KeyN) {
        let w = &game.world;
        let ids: Vec<EntityId> = w
            .entities
            .values()
            .filter(|e| e.owner == Some(game.me) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Mobile))
            .map(|e| e.id)
            .collect();
        if !ids.is_empty() {
            gumps.cycle = (gumps.cycle + 1) % ids.len();
            let e = &w.entities[&ids[gumps.cycle]];
            look_at(cam, e.x, e.y);
        }
    }
    // U: "Jump to the position of your most recently lost unit."
    if pressed(KeyCode::KeyU) {
        if let Some((x, y)) = game.last_lost {
            look_at(cam, x, y);
        }
    }
    // Shift+digit remembers the screen position, the digit returns to it.
    const DIGITS: [KeyCode; 10] = [
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    for (i, k) in DIGITS.iter().enumerate() {
        if !pressed(*k) {
            continue;
        }
        let Ok(mut t) = cam.single_mut() else { continue };
        if shift {
            gumps.bookmarks[i] = Some(t.translation.truncate());
        } else if let Some(p) = gumps.bookmarks[i] {
            t.translation.x = p.x;
            t.translation.y = p.y;
        }
    }
    let _ = ui;
}

fn toggle_pause(game: &mut Game, now: f64) {
    if matches!(game.net, Net::Local) {
        game.paused = !game.paused;
        if game.paused {
            game.say(now, "Game Paused!");
        }
    }
}

fn look_at(cam: &mut Query<&mut Transform, With<MainCamera>>, x: i32, y: i32) {
    if let Ok(mut t) = cam.single_mut() {
        t.translation.x = x as f32 * CELL_W;
        t.translation.y = -(y as f32) * CELL_H;
    }
}

fn find_priest(game: &Game, p: PlayerId, cam: &mut Query<&mut Transform, With<MainCamera>>) {
    let w = &game.world;
    let priest = w.entities.values().find(|e| e.owner == Some(p) && w.rules.get(&e.type_name).is_some_and(|r| r.kind == Kind::Priest));
    if let Some(e) = priest {
        look_at(cam, e.x, e.y);
    }
}

#[allow(clippy::too_many_arguments)]
fn click(
    hit: Hit,
    cursor: Vec2,
    game: &mut Game,
    ui: &mut Ui,
    gumps: &mut Gumps,
    sprites: &Sprites,
    cam: &mut Query<&mut Transform, With<MainCamera>>,
    exit: &mut MessageWriter<AppExit>,
    settings: &mut crate::Settings,
    win: &mut Window,
    now: f64,
) {
    match hit {
        Hit::Absorb => {}
        Hit::Chat => gumps.chat = true,
        Hit::PanelUp if !gumps.panel_open => gumps.panel_open = true,
        Hit::PanelUp => gumps.chat_scroll = (gumps.chat_scroll + 1).min(game.chat.len().saturating_sub(1)),
        Hit::PanelDown if gumps.chat_scroll > 0 => gumps.chat_scroll -= 1,
        Hit::PanelDown => {
            gumps.panel_open = false;
            gumps.chat = false;
        }
        Hit::ChatBar => {
            let bar = SCREEN_H - gumps.chat_h - tell::WHAMMY;
            gumps.chat_drag = Some(cursor.y - bar);
        }
        Hit::ChatUp => scroll_chat(gumps, game, true),
        Hit::ChatDown => scroll_chat(gumps, game, false),
        Hit::Tool(i) => {
            game.ui_sounds.push("button.wav".into());
            gumps.chat_list = i;
        }
        Hit::Piece(slot) => {
            ui.tool = if ui.tool == Tool::Bridge(slot) { Tool::None } else { Tool::Bridge(slot) };
            game.ui_sounds.push("getPiece.wav".into());
        }
        Hit::Stock(name) => {
            ui.tool = Tool::Drop(name);
            game.ui_sounds.push("getPiece.wav".into());
        }
        Hit::Minimap => {
            gumps.minimap_drag = true;
            minimap_goto(gumps, cam, cursor, SCREEN_H);
        }
        Hit::Cell(name) => {
            // ProductionGump::handleEvent: an item the
            // player cannot afford flashes the Storm Power box first.
            let power = game.world.player(game.me).map(|p| p.storm_power).unwrap_or(0);
            if palette(game).iter().any(|u| u.name == name && u.cost > power) {
                gumps.power_flash = Some((10, now));
            }
            gumps.popup = Some((name, cursor));
            game.ui_sounds.push("openSubGump.wav".into());
        }
        Hit::Build(name) => {
            game.issue(CommandKind::Produce { type_name: name });
            gumps.popup = None;
            game.ui_sounds.push("opengump.wav".into());
        }
        Hit::MenuTitle(i) => {
            gumps.menu = if gumps.menu == Some(i) { None } else { Some(i) };
            gumps.sub = None;
            game.ui_sounds.push("select.wav".into());
        }
        Hit::Menu(action) => {
            if let MenuAction::Sub(i) = action {
                gumps.sub = if gumps.sub == Some(i) { None } else { Some(i) };
                return;
            }
            if let MenuAction::Raise(name) = action {
                ui.tool = Tool::Raise(name);
                gumps.info = None;
                game.ui_sounds.push("getPiece.wav".into());
                return;
            }
            gumps.menu = None;
            gumps.sub = None;
            menu_action(action, cursor, game, gumps, sprites, cam, exit, settings, win, now);
        }
        Hit::CloseOutcome => gumps.outcome_closed = true,
        Hit::TellLink(target) => tell::follow(gumps, game, sprites, &target),
        Hit::TellBack => tell::back(gumps, game, sprites),
        Hit::TellClose => gumps.tell = None,
        Hit::TellButton(_) | Hit::TellMenu(_) => {
            let Some(t) = gumps.tell.clone() else { return };
            let b = match hit {
                Hit::TellButton(i) => t.doc.buttons.get(i).cloned(),
                Hit::TellMenu(i) => t.doc.menu.get(i).map(|m| crate::markup::Button { label: m.label.clone(), action: m.action.clone(), target: m.target.clone() }),
                _ => None,
            };
            let Some(b) = b else { return };
            game.ui_sounds.push("button.wav".into());
            let target = b.target.trim().trim_end_matches('.');
            match b.action.as_str() {
                "Tell" => tell::follow(gumps, game, sprites, &b.target),
                // `SacrificeMenu`: a unit chosen, or (its timeout) Storm
                // Power.
                "Reward" if target == ns_sim::world::REWARD_ALTAR => {
                    game.issue(CommandKind::Reward { tech: target.to_string() });
                    tell::open(gumps, game, sprites, Page::Tell("AltarUpgrade".into(), Vec::new()));
                }
                "Reward" if target == ns_sim::world::REWARD_RANK => {
                    game.issue(CommandKind::Reward { tech: target.to_string() });
                    let rank = game.world.player(game.me).map_or(1, |p| (p.rank + 1).min(ns_sim::world::MAX_RANK));
                    tell::open(gumps, game, sprites, Page::Tell("NewRank".into(), vec![format!("<!\"{}.{rank}\">", crate::tell::RANK_PICTURE)]));
                }
                "Reward" => {
                    game.issue(CommandKind::Reward { tech: target.to_string() });
                    let r = game.world.rules.get(target).cloned();
                    let name = r.as_ref().map_or(target.to_string(), |r| r.description.clone());
                    let pic = r.map(|r| format!("<!\"{}.0\">", r.name)).unwrap_or_default();
                    tell::open(gumps, game, sprites, Page::Tell("NewTech".into(), vec![format!("global.newTechName={name}"), format!("global.newTechPic={pic}")]));
                }
                "RequestStormpower" => {
                    game.issue(CommandKind::Reward { tech: String::new() });
                    tell::open(gumps, game, sprites, Page::Tell("SacrificeForStormpower".into(), Vec::new()));
                }
                "ShowTechnology" => {
                    gumps.tell = None;
                    gumps.production = true;
                }
                "ConfirmAlliance" => {
                    if let Ok(p) = target.parse() {
                        game.issue(CommandKind::Ally { with: p, on: true });
                    }
                    gumps.tell = None;
                }
                "ViewPriest" => {
                    if let Ok(p) = target.parse() {
                        find_priest(game, p, cam);
                    }
                    gumps.tell = None;
                }
                "Salvage" => {
                    if let Ok(e) = target.parse() {
                        game.issue(CommandKind::Sell { entity: e });
                    }
                    gumps.tell = None;
                }
                "QuitApp" | "RequestQuitApp" => {
                    exit.write(AppExit::Success);
                }
                // In a briefing reviewed during the mission, "Play Mission"
                // returns to it; "Next Mission" starts the next one.
                "MissionBegin" => {
                    let current = game.mission.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(target));
                    if target.is_empty() || target == "0" || current {
                        gumps.tell = None;
                    } else {
                        gumps.leave = Some(Some(crate::Start::Mission(target.to_string())));
                    }
                }
                "MissionRestart" => gumps.leave = Some(Some(game.origin.clone())),
                // The tip page: 1 prior, 2 next, 3 OK (the next startup
                // shows the following tip).
                "TellTip" => {
                    gumps.tell = None;
                    if let Some(page) = tell::tell_tip(&mut settings.prefs.next_tip, target) {
                        tell::open(gumps, game, sprites, page);
                    }
                    settings.save_prefs();
                }
                // "No More Tips" (`tellTips=0`).
                "Config" => {
                    if let Some(v) = target.strip_prefix("tellTips=") {
                        settings.prefs.tips = v != "0";
                        settings.save_prefs();
                    }
                    gumps.tell = None;
                }
                "LeaveBattle" | "MissionAbort" | "GoMultiplayer" => {
                    // Leaving a battle that is still going is a surrender.
                    let alive = game.world.player(game.me).is_some_and(|p| p.alive);
                    if alive && game.world.winner.is_none() && game.mission.is_none() {
                        game.issue(CommandKind::Surrender);
                    }
                    gumps.leave = Some(None);
                }
                _ => gumps.tell = None,
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn menu_action(
    action: MenuAction,
    cursor: Vec2,
    game: &mut Game,
    gumps: &mut Gumps,
    sprites: &Sprites,
    cam: &mut Query<&mut Transform, With<MainCamera>>,
    exit: &mut MessageWriter<AppExit>,
    settings: &mut crate::Settings,
    win: &mut Window,
    now: f64,
) {
    game.ui_sounds.push("select.wav".into());
    match action {
        MenuAction::Greyed => {}
        MenuAction::Objectives => {
            if let Some(m) = game.mission.clone() {
                tell::open(gumps, game, sprites, briefing(gumps, m));
            }
        }
        MenuAction::Restart => gumps.leave = Some(Some(game.origin.clone())),
        MenuAction::Draw => {
            let on = !game.world.player(game.me).is_some_and(|p| p.draw);
            game.issue(CommandKind::Draw { on });
            gumps.draw_at = on.then_some(now);
        }
        MenuAction::MainMenu => gumps.leave = Some(None),
        MenuAction::Quit => {
            exit.write(AppExit::Success);
        }
        MenuAction::HideBuildings => gumps.hide_buildings = !gumps.hide_buildings,
        MenuAction::ToggleChat => toggle_chat(gumps, gumps.tabs),
        MenuAction::Home => {
            center_on_home(game, cam);
            gumps.viewed_home = true;
        }
        MenuAction::ViewPriest => find_priest(game, game.me, cam),
        MenuAction::Knowledge => gumps.production = !gumps.production,
        MenuAction::HideOwnership => gumps.hide_ownership = !gumps.hide_ownership,
        MenuAction::PlayerList => tell::open(gumps, game, sprites, Page::Players),
        MenuAction::WindowMode => {
            win.mode = if win.mode == WindowMode::Windowed {
                WindowMode::BorderlessFullscreen(MonitorSelection::Current)
            } else {
                WindowMode::Windowed
            };
        }
        MenuAction::ToggleSound => {
            settings.mute = !settings.mute;
            settings.save_prefs();
        }
        MenuAction::Music
        | MenuAction::Wind
        | MenuAction::Swap
        | MenuAction::Volume(_)
        | MenuAction::MusicVolume(_)
        | MenuAction::EdgeScroll
        | MenuAction::Snap
        | MenuAction::AutoDemo
        | MenuAction::Tips => {
            let p = &mut settings.prefs;
            match action {
                MenuAction::Music => p.music = !p.music,
                MenuAction::Wind => p.wind = !p.wind,
                MenuAction::Swap => p.swap = !p.swap,
                MenuAction::Volume(v) => p.volume = v,
                MenuAction::MusicVolume(v) => p.music_volume = v,
                MenuAction::EdgeScroll => p.edge_scroll = !p.edge_scroll,
                MenuAction::Snap => p.snap = !p.snap,
                MenuAction::AutoDemo => p.auto_demo = !p.auto_demo,
                _ => p.tips = !p.tips,
            }
            settings.save_prefs();
        }
        MenuAction::Pause => toggle_pause(game, now),
        MenuAction::Faster => game.speed = (game.speed * 2.0).min(16.0),
        MenuAction::Slower => game.speed = (game.speed / 2.0).max(0.25),
        MenuAction::PlayerMenu(p) => {
            let at = gumps.info.as_ref().map(|i| i.1).unwrap_or(Vec2::new(cursor.x + 100.0, MENU_H + 2.0));
            gumps.open_info(Info::Player(p), at);
        }
        MenuAction::ViewPlayerInfo(p) => {
            gumps.info = None;
            tell::open(gumps, game, sprites, Page::PlayerInfo(p));
        }
        MenuAction::IgnoreChat(p) => game.ignored ^= bit(p),
        MenuAction::FindPriest(p) => {
            find_priest(game, p, cam);
            gumps.info = None;
        }
        MenuAction::Send(p) => {
            game.issue(CommandKind::Send { to: p, amount: GIFT });
            gumps.info = None;
        }
        MenuAction::Ally(p, on) => {
            game.issue(CommandKind::Ally { with: p, on });
            gumps.info = None;
        }
        MenuAction::GeneralHelp => tell::open(gumps, game, sprites, Page::Help("F1Help".into())),
        MenuAction::Version => tell::open(gumps, game, sprites, Page::Tell("About".into(), Vec::new())),
        MenuAction::TechHelp => tell::open(gumps, game, sprites, Page::TechHelp(crate::techhelp::START.into(), None)),
        MenuAction::Confirm(section) => tell::open(gumps, game, sprites, Page::Tell(section, Vec::new())),
        MenuAction::About(name) => {
            gumps.info = None;
            tell::open(gumps, game, sprites, Page::Help(format!("{name}Type")));
        }
        // A Temple or Workshop asks first (`SalvageVortex`, `SalvageInf`),
        // and a mission with `denySalvage` (the first three tutorials)
        // keeps them (`DENYSALVAGE`); anything else goes at once.
        MenuAction::Salvage(e) => {
            gumps.info = None;
            let r = game.world.entities.get(&e).and_then(|u| game.world.rules.get(&u.type_name));
            let warn = r.and_then(|r| {
                if r.temple {
                    Some("SalvageVortex")
                } else if r.workshop || r.outpost {
                    Some("SalvageInf")
                } else {
                    None
                }
            });
            match warn {
                None => game.issue(CommandKind::Sell { entity: e }),
                Some(section) => {
                    let deny = game.mission.as_ref().and_then(|m| sprites.data.mission(m, "english")).and_then(|m| m.int("denySalvage")).unwrap_or(0) != 0;
                    let page = if deny { Page::Tell("DENYSALVAGE".into(), Vec::new()) } else { Page::Tell(section.into(), vec![format!("global.salvageSid={e}")]) };
                    tell::open(gumps, game, sprites, page);
                }
            }
        }
        MenuAction::DropCrystal(e) => {
            game.issue(CommandKind::Drop { entity: e });
            gumps.info = None;
        }
        MenuAction::Release(e) => {
            game.issue(CommandKind::Release { entity: e });
            gumps.info = None;
        }
        MenuAction::Cast(e) => {
            game.issue(CommandKind::Cast { entity: e });
            gumps.info = None;
        }
        MenuAction::Pray(e) => {
            game.issue(CommandKind::Pray { entity: e });
            gumps.info = None;
        }
        MenuAction::Meltdown(e) => {
            game.issue(CommandKind::Meltdown { entity: e });
            gumps.info = None;
        }
        MenuAction::Slot(e, name) => {
            game.issue(CommandKind::Slot { workshop: e, type_name: name });
            gumps.info = None;
        }
        MenuAction::Upgrade(e) => {
            game.issue(CommandKind::Upgrade { workshop: e });
            gumps.info = None;
        }
        // Handled by `click`, which owns the tool.
        MenuAction::Raise(_) => {}
        MenuAction::Sub(_) => {}
    }
}

/// The mission's instructions (F8): a tutorial's current page, otherwise
/// the briefing.
fn briefing(gumps: &Gumps, m: String) -> Page {
    let page = gumps.tutorial.as_ref().map(|t| t.page()).unwrap_or_default();
    Page::Mission(m, page)
}

fn center_on_home(game: &Game, cam: &mut Query<&mut Transform, With<MainCamera>>) {
    let w = &game.world;
    let Some(isl) = w.player(game.me).and_then(|p| w.islands.get(p.home_island as usize)) else { return };
    if let Ok(mut t) = cam.single_mut() {
        t.translation.x = (isl.x as f32 + isl.w as f32 / 2.0) * CELL_W;
        t.translation.y = -(isl.y as f32 + isl.h as f32 / 2.0) * CELL_H;
    }
}

/// The bottom tab panel (`--tabs`), `BottomTabGump`, as thirteen
/// pre-release screenshots dated 7 May 1997 show it working. They are on
/// the June 1997 Czech cover disc Score 42 (archive.org `score42cd`,
/// `CD/JP/NETSTO00-12.PCX`), at 640x480, the units used here.
///
/// The shots show:
/// * a 7-pixel bevelled marble bar down beside the combat gump, and a
///   panel along the bottom of the board from there to the right edge,
///   under a 7-pixel bevelled marble strip (2 light rows, 3 plain, 2 dark);
/// * folded, 17 pixels: the first tab and the chat prompt;
/// * open, 78 pixels: a column of text tabs at the left ("Friends",
///   "Players", "Allies", "List 1", "List 2", "List 3"), 75x15 bevelled
///   grey buttons 15 pixels apart, starting at the top and running off the
///   bottom of the screen, with the selected one drawn down; the labels in
///   a bold serif, cream with a dark brown shadow;
/// * the chat to the right on dark grey: `Name> text` in tan Courier, one
///   line every 13 pixels from the top with a blank line between messages,
///   not wrapped; the prompt (`@players :`) in a white serif along the
///   bottom, 16 pixels; and a 10-pixel tan scroll bar with arrows.
///
/// The serif is what the retail font slots (`initFonts`)
/// produce with `fontFaceName` set to Times New Roman: slot 0 is the face
/// at 14 pixels in bold (the labels), slot 5 the face at 14 pixels (the
/// prompt), slot 1 Courier New (the chat); the shots' text is a little
/// larger or smaller than those heights, so the sizes here are measured
/// from the shots. The released builds default the
/// face to Arial, and `registerLocalFonts`, which would have installed a
/// font of the game's own, is empty in the demo, so the May 1997 face is
/// inferred from the glyph shapes.
///
/// The demo `NetStorm.exe` (Sept 1997, archive.org NS105) names the class
/// in its symbol table. Retail has the same code unnamed (`ubergump.cpp`), and its
/// code agrees with the shots:
/// * the constructor keeps a 6-pixel marble `PanelGump`
///   and a `RadioButtonGroup`, and fills the column with RGB(55,51,54);
/// * `addTab` takes at most six tabs, as many as the shots show;
/// * `pop` puts the column at the left, as wide as the widest
///   tab + 6, with the tabs one tab height apart and the top at
///   max(0, panel height - stack height), so six 15-pixel tabs overflow the
///   panel as in the shots;
/// * `handleEvent` selects a tab on a click, and on
///   `commandSelectMyTab`, which the chat gump's `popupChatText` sends when
///   a line arrives (the panel opens on new chat).
///
/// By the demo the tabs were to become the fortGump `H01`-`H32` image tabs
/// (Construction, Teleport, Chat, Help, Badges, Friends, Spy, Stat). Those
/// were never added to the panel in any build and never appear on screen,
/// so the port shows the tabs the screenshots show.
///
/// No released build constructs the panel. In the demo, in retail v10.37
/// (the same `NetStorm.exe` on the US and the 1998 Japanese disc) and in
/// the last official patch, v10.62 (Feb 1998, rebuilt from `nsp37_62.zip`
/// by re-implementing Titanic's `zpatch`), nothing calls the constructor
/// or `addTab`. The shipped game has the plain Chat Window, the manual
/// describes only the Battle and Production windows, and the release
/// screenshots have no panel. The panel is therefore off unless the game is
/// started with `--tabs`.
pub(crate) const CHAT_LISTS: [(&str, &str); 6] = [
    ("Friends", "friends"),
    ("Players", "players"),
    ("Allies", "allies"),
    ("List 1", "list1"),
    ("List 2", "list2"),
    ("List 3", "list3"),
];
/// Measured on the May 1997 screenshots (NETSTO03, 04 and 09).
const PANEL_H: f32 = 78.0;
const FOLDED_H: f32 = 17.0;
/// The bevelled marble bars: along the top of the panel and down beside the
/// combat gump, 7 pixels each (2 light, 3 plain, 2 dark).
const STRIP_H: f32 = 7.0;
const LIST_W: f32 = 75.0;
const LIST_H: f32 = 15.0;
const COL_W: f32 = 75.0;
const INPUT_H: f32 = 16.0;
const SCROLL_W: f32 = 10.0;
/// The chat: Courier New with a 6-pixel advance (a 10-pixel em), one line
/// every 13 pixels from the top of the panel, a blank line between
/// messages, not wrapped (long lines run off the right edge).
const PANEL_MONO: f32 = 10.0;
const PANEL_ROW: f32 = 13.0;
/// The tab labels, in bold with a dark brown shadow, and the prompt, sized
/// to the shots ("Friends" is 48 pixels wide, "@players :" 53).
const LABEL_SERIF: f32 = 15.0;
const PANEL_SERIF: f32 = 12.0;
const LABEL_SHADOW: Color = Color::srgb(57.0 / 255.0, 32.0 / 255.0, 24.0 / 255.0);
const PANEL_GREY: Color = Color::srgb(90.0 / 255.0, 90.0 / 255.0, 90.0 / 255.0);
const BUTTON_GREY: Color = Color::srgb(123.0 / 255.0, 123.0 / 255.0, 123.0 / 255.0);
const CREAM: Color = Color::srgb(197.0 / 255.0, 189.0 / 255.0, 172.0 / 255.0);
const SCROLL_TAN: Color = Color::srgb(180.0 / 255.0, 139.0 / 255.0, 115.0 / 255.0);

/// The chat prompt for the selected list: `@players :`.
pub(crate) fn chat_prompt(gumps: &Gumps) -> String {
    format!("@{} : ", CHAT_LISTS[gumps.chat_list.min(CHAT_LISTS.len() - 1)].1)
}

/// The recipients of a line typed with the panel's list selected (the
/// `name:` prefix of the plain Chat Window still works): Players is
/// everybody, Allies your allies, and Friends and the Lists hold the
/// players last named with a prefix on that tab. `None`: nobody to send to.
pub(crate) fn list_recipients(gumps: &mut Gumps, game: &Game, input: &str) -> Option<(u32, String)> {
    let (to, text) = tell::recipients(game, input);
    let named = text != input.trim();
    let w = &game.world;
    match gumps.chat_list {
        1 => Some((to, text)),
        2 if named => Some((to, text)),
        2 => {
            let allies = w.players.iter().filter(|p| p.id != game.me && w.counts_as_ally(game.me, p.id)).fold(0, |m, p| m | ns_sim::world::bit(p.id));
            (allies != 0).then_some((allies, text))
        }
        i => {
            let slot = if i == 0 { 0 } else { i - 2 };
            if named && to != 0 {
                gumps.lists[slot] = to;
            }
            (gumps.lists[slot] != 0).then_some((gumps.lists[slot], text))
        }
    }
}

/// F3 and "Hide/Show chat" (`ToggleBottomGump` 2): the Chat Window strip
/// slides away or comes back at its last height; hiding it ends typing. The `--tabs` panel toggles typing instead.
fn toggle_chat(gumps: &mut Gumps, tabs: bool) {
    if tabs {
        gumps.chat = !gumps.chat;
    } else {
        gumps.chat_shown = !gumps.chat_shown;
        gumps.chat &= gumps.chat_shown;
    }
}

/// Scrolls the Chat Window back (`up`) or on by one line.
fn scroll_chat(gumps: &mut Gumps, game: &Game, up: bool) {
    gumps.chat_scroll = if up { (gumps.chat_scroll + 1).min(game.chat.len().saturating_sub(1)) } else { gumps.chat_scroll.saturating_sub(1) };
}

fn bevel(l: &mut Layout, x: f32, y: f32, w: f32, h: f32, down: bool) {
    let (hi, lo) = if down { (Color::BLACK, Color::WHITE) } else { (Color::WHITE, Color::BLACK) };
    l.fill(x, y, w, h, BUTTON_GREY);
    l.fill(x, y, w, 1.0, hi);
    l.fill(x, y, 1.0, h, hi);
    l.fill(x, y + h - 1.0, w, 1.0, lo);
    l.fill(x + w - 1.0, y, 1.0, h, lo);
}

fn arrow(l: &mut Layout, x: f32, y: f32, up: bool, hit: Hit) {
    let s = SCROLL_W;
    l.fill(x, y, s, s, SCROLL_TAN);
    l.fill(x, y, s, 1.0, Color::WHITE);
    l.fill(x, y, 1.0, s, Color::WHITE);
    l.fill(x, y + s - 1.0, s, 1.0, Color::BLACK);
    l.fill(x + s - 1.0, y, 1.0, s, Color::BLACK);
    for r in 0..3 {
        let half = if up { r } else { 2 - r } as f32;
        l.fill(x + 4.5 - half, y + 3.5 + r as f32, half * 2.0 + 1.0, 1.0, Color::BLACK);
    }
    l.hit(x, y, s, s, hit);
}

/// The panel's chat: `Name> text` lines in tan Courier, oldest at the top,
/// a blank line between messages, scrolled to the newest (less `skip`
/// messages) when they overflow.
#[allow(clippy::too_many_arguments)]
fn panel_lines(l: &mut Layout, game: &Game, x: f32, top: f32, w: f32, h: f32, skip: usize) {
    let end = game.chat.len().saturating_sub(skip);
    let mut rows: Vec<Option<String>> = Vec::new();
    for c in &game.chat[..end] {
        if !rows.is_empty() {
            rows.push(None);
        }
        let name = |p| game.world.player(p).map(|p| p.name.clone()).unwrap_or_default();
        // Private lines as in the Chat Window: `<<from>>`, or `me <<to>>`.
        let to = game.world.players.iter().find(|p| c.to == ns_sim::world::bit(p.id)).map(|p| p.name.clone()).unwrap_or_default();
        rows.push(Some(match (c.private, c.from == game.me) {
            (false, _) => format!("{}> {}", name(c.from), c.text),
            (true, false) => format!("<<{}>> {}", name(c.from), c.text),
            (true, true) => format!("{} <<{to}>> {}", name(c.from), c.text),
        }));
    }
    let room = (h / PANEL_ROW).floor().max(1.0) as usize;
    let first = rows.len().saturating_sub(room);
    for (i, row) in rows[first..].iter().enumerate() {
        if let Some(t) = row {
            let chars = (w / (PANEL_MONO * 0.6)).floor() as usize;
            let t: String = t.chars().take(chars).collect();
            l.styled(vec![(t, SCROLL_TAN)], x, top + i as f32 * PANEL_ROW, w, PANEL_ROW, PANEL_MONO, false, Face::Mono, None, Align::Left);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tab_panel(l: &mut Layout, game: &Game, gumps: &Gumps, hover: Option<&Hit>, held: bool, now: f64, sw: f32, sh: f32) {
    let open = gumps.panel_open;
    let h = if open { PANEL_H } else { FOLDED_H };
    let top = sh - h;
    // The vertical bar beside the combat gump and the strip over the panel.
    tell::marble(l, BAR_W, 0.0, STRIP_H, sh, "A00", true, false);
    l.hit(BAR_W, 0.0, STRIP_H, sh, Hit::Absorb);
    let (x0, w) = (BAR_W + STRIP_H, sw - BAR_W - STRIP_H);
    tell::marble(l, x0, top - STRIP_H, w, STRIP_H, "A00", false, true);
    l.fill(x0, top, w, h, PANEL_GREY);
    l.hit(x0, top - STRIP_H, w, h + STRIP_H, Hit::Absorb);

    // The tab column (BottomTabGump::pop).
    l.fill(x0, top, COL_W, h, Color::srgb_u8(55, 51, 54));
    let ty = top + 2.0 + (h - 2.0 - CHAT_LISTS.len() as f32 * LIST_H).max(0.0);
    for (i, (name, _)) in CHAT_LISTS.iter().enumerate() {
        let y = ty + i as f32 * LIST_H;
        if y >= sh {
            break;
        }
        let hit = Hit::Tool(i);
        let down = gumps.chat_list == i || (hover == Some(&hit) && held);
        let bh = LIST_H.min(sh - y);
        bevel(l, x0, y, LIST_W, bh, down);
        if bh == LIST_H {
            l.styled(vec![(name.to_string(), CREAM)], x0, y - 1.0, LIST_W, LIST_H, LABEL_SERIF, true, Face::Serif, Some(LABEL_SHADOW), Align::Center);
        }
        l.hit(x0, y, LIST_W, bh, hit);
    }

    // The chat, the prompt along the bottom, the scroll bar at the right.
    let cx = x0 + COL_W;
    let cw = sw - cx - SCROLL_W;
    let input_y = sh - if open { INPUT_H } else { FOLDED_H };
    l.hit(cx, top, cw, h, Hit::Chat);
    l.fill(cx, input_y, sw - cx, sh - input_y, Color::srgb_u8(106, 106, 106));
    let prompt = chat_prompt(gumps);
    let typed = if gumps.chat {
        let caret = if (now * 2.0) as i64 % 2 == 0 { "|" } else { " " };
        format!("{prompt}{}{caret}", gumps.chat_input)
    } else {
        prompt
    };
    l.styled(vec![(typed, Color::WHITE)], cx, input_y, cw - 2.0, sh - input_y, PANEL_SERIF, false, Face::Serif, None, Align::Left);
    let sx = sw - SCROLL_W;
    if open {
        panel_lines(l, game, cx + 1.0, top, cw - 1.0, input_y - top, gumps.chat_scroll);
        l.fill(sx, top, SCROLL_W, input_y - top, SCROLL_TAN);
        arrow(l, sx, top, true, Hit::PanelUp);
        arrow(l, sx, input_y - SCROLL_W, false, Hit::PanelDown);
    } else {
        arrow(l, sx, top + (h - SCROLL_W) / 2.0, true, Hit::PanelUp);
    }
}

/// The left bar: Storm Power, bridge pieces, production and minimap.
fn combat_gump(l: &mut Layout, game: &Game, ui: &Ui, gumps: &mut Gumps, hover: Option<&Hit>, sh: f32, now: f64) {
    let w = &game.world;
    let Some(p) = w.player(game.me) else { return };
    l.fill(0.0, 0.0, BAR_W, sh, Color::BLACK);
    if let Some(bg) = l.gump("A02") {
        l.image(&bg, 0.0, 0.0, bg.w as f32, bg.h as f32, 1.0);
    }
    l.hit(0.0, 0.0, BAR_W, sh, Hit::Absorb);

    // Storm Power (ProductionGump::initialize and idle): the moneyGump's text "~3~E~%c%d~[I%d.3]", font slot 3
    // with a black drop shadow (~E), red at 1000 or less, yellow at 2000 or
    // less, white above. The gump is sized to its text and centred
    // horizontally (align flag 4) two pixels from the top. The amount shown
    // counts towards the real one, by 100 while more than 300 away, by 10
    // while more than 30 away, otherwise by 1.
    if let Some(bx) = l.gump("A04") {
        l.image(&bx, 0.0, 0.0, bx.w as f32, bx.h as f32, 1.0);
    }
    // ProductionGump's whammy bar under the box: 5
    // pixels of marble A00 with top and bottom edges at y = 21, attached
    // after the box and so drawn over its last two rows.
    crate::tell::marble(l, 0.0, 21.0, BAR_W, 5.0, "A00", false, true);
    let real = p.storm_power;
    let shown = match gumps.power_shown {
        Some((v, t)) if now - t < POWER_STEP => v,
        Some((v, _)) => {
            let d = real - v;
            let step = if d.abs() > 300 { 100 } else if d.abs() > 30 { 10 } else { 1 };
            let v = if d == 0 { v } else { v + step * d.signum() };
            gumps.power_shown = Some((v, now));
            v
        }
        None => {
            gumps.power_shown = Some((real, now));
            real
        }
    };
    // A flash counts down ten steps, 0.15 seconds apart; the amount is not
    // drawn while the count is odd.
    if let Some((n, t)) = gumps.power_flash {
        if now - t >= 0.15 {
            gumps.power_flash = (n > 1).then_some((n - 1, now));
        }
    }
    let hidden = gumps.power_flash.is_some_and(|(n, _)| n % 2 == 1);
    let color = if shown <= 1000 {
        RED
    } else if shown <= 2000 {
        YELLOW
    } else {
        WHITE
    };
    let crystal = l.gump("A03").map(|c| (c.handle.clone(), c.w as f32, c.h as f32));
    if !hidden {
        l.els.push(El::Text {
            spans: vec![(shown.to_string(), color)],
            // attach(0, 2.0, 2): the label's top is 2 pixels down. Retail
            // captures put its left edge at (78 - width) / 2, rounded down.
            x: 0.0,
            y: 2.0,
            w: BAR_W - 2.0,
            h: 21.0,
            size: FONT3,
            bold: true,
            align: Align::Center,
            icon: crystal,
            shadow: Some(Color::BLACK),
            face: Face::Sans,
        });
    }

    // Bridge pieces. `ProductionGump::initialize` (demo `StuffGump`) attaches a ContentsViewGump of two columns
    // and (slots / 2) rows, each row 36 pixels, at y = 26 with its pieces
    // scaled by 0.63 (0x3F2147AE). `ContentsViewGump::pop`
    // puts each piece in the cell of its slot, 40 by 36 across the bar's 80
    // pixels, and a `CanonGump` draws it there ([`draw_canon`]). A selected
    // piece sits on marble (`CanonGump::draw`).
    let me = game.me;
    for (slot, piece) in p.pieces.iter().enumerate().take(MAX_PIECES) {
        let cell = Rect::from_corners(
            Vec2::new((slot % 2) as f32 * PIECE_CELL.x, PIECE_Y + (slot / 2) as f32 * PIECE_CELL.y),
            Vec2::new((slot % 2 + 1) as f32 * PIECE_CELL.x, PIECE_Y + (slot / 2 + 1) as f32 * PIECE_CELL.y),
        );
        let hit = Hit::Piece(slot);
        let selected = ui.tool == Tool::Bridge(slot);
        if selected {
            marble_under(l, cell);
        }
        let Some(piece) = piece else { continue };
        // A fresh piece is cracked until it ripens (frames `<side>1<n>`).
        let state = if game.world.piece_solid(me, slot) { '0' } else { '1' };
        let tiles: Vec<_> = PIECES[*piece as usize % PIECES.len()]
            .tiles()
            .into_iter()
            .filter_map(|(x, y, side, var)| {
                let frames = &l.sprites.data.unit("bridge")?.def.frames;
                let find = |s: char| frames.iter().position(|f| f.label.eq_ignore_ascii_case(&format!("{}{s}{}", side as char, var as char)));
                let line = find(state).or_else(|| find('0'))?;
                Some((x, y, line))
            })
            .collect();
        draw_canon(l, "bridge", &tiles, cell, Some(PIECE_SCALE), Tint::Player(me));
        if !selected && hover == Some(&hit) {
            l.outline(cell.min.x + 3.0, cell.min.y + 3.0, cell.width() - 3.0, cell.height() - 3.0, Color::srgba(1.0, 1.0, 1.0, 0.5));
        }
        l.hit(cell.min.x, cell.min.y, cell.width(), cell.height(), hit);
    }

    // The Production Window's items (the Golem, the Workshops' Knowledge
    // in production): dimmed while one refreshes (`Unit Rate`), red while
    // it costs more Storm Power than there is ("Units will show red in this
    // window if you need more Storm Power"), in the units'
    // ContentsViewGump (one column, six rows, items of
    // flag 8). Its grid is the automatic one of `ContentsViewGump::pop`: for n slots, ceil(sqrt(n) * width / height) columns
    // and enough rows, with at least six rows while there is one column.
    // Each item is a `CanonGump` scaled down to fit its cell, never up. An
    // item still being made is drawn through the dark lookaside, which
    // `ArtGump::draw` uses for its first mode.
    let window = game.world.production_window(game.me);
    let items: Vec<(&str, bool, bool)> = window
        .iter()
        .map(|n| (n.as_str(), game.world.refresh_left(game.me, n) == 0, game.world.rules.get(n).is_some_and(|r| r.cost > p.storm_power)))
        .collect();
    let n = items.len();
    let cols = ((BAR_W / UNIT_H) as f64 * (n as f64).sqrt()).ceil().max(1.0) as usize;
    let mut rows = (n / cols).max(1);
    if cols * rows < n {
        rows += 1;
    }
    if cols == 1 {
        rows = rows.max(6);
    }
    let (cw, ch) = (BAR_W / cols as f32, UNIT_H / rows as f32);
    let mut selected_shown = false;
    for (i, (name, ready, poor)) in items.iter().enumerate() {
        let corner = Vec2::new((i % cols) as f32 * cw, UNIT_Y + (i / cols) as f32 * ch);
        let cell = Rect::from_corners(corner, corner + Vec2::new(cw, ch));
        let hit = if *ready { Some(Hit::Stock(name.to_string())) } else { None };
        let selected = *ready && !selected_shown && ui.tool == Tool::Drop(name.to_string());
        if selected {
            selected_shown = true;
            marble_under(l, cell);
        }
        if let Some(line) = gump_line(l.sprites, name) {
            draw_canon(l, name, &[(0, 0, line)], cell, None, if *ready { Tint::Player(me) } else { Tint::Dark });
        }
        if *poor {
            l.fill(cell.min.x + 2.0, cell.min.y + 2.0, cell.width() - 4.0, cell.height() - 4.0, Color::srgba(0.8, 0.05, 0.0, 0.28));
        }
        if let Some(hit) = hit {
            if !selected && hover == Some(&hit) {
                l.outline(cell.min.x + 3.0, cell.min.y + 3.0, cell.width() - 3.0, cell.height() - 3.0, Color::srgba(1.0, 1.0, 1.0, 0.5));
            }
            l.hit(cell.min.x, cell.min.y, cell.width(), cell.height(), hit);
        }
    }

    // Sky Overview (MinimapGump::draw): the overview image
    // scrolled to the view, the view box in white and, in the bottom-left
    // corner, "s" on the machine running the battle or "c" on a client.
    crate::tell::marble(l, 0.0, MINIMAP_BAR_Y, BAR_W, 5.0, "A01", false, true);
    if gumps.minimap {
        let top = sh - MINIMAP_H;
        let (gw, gh) = (BAR_W as i32, MINIMAP_H as i32);
        let dim = IVec2::new((w.width + 1) / 2, (w.height + 1) / 2);
        let v = gumps.view;
        let view = IRect::new(
            (v.min.x / 2.0).floor() as i32,
            (v.min.y / 2.0).floor() as i32,
            (v.max.x / 2.0).floor() as i32,
            (v.max.y / 2.0).floor() as i32,
        );
        // MinimapGump::center, called by updateMinimap whenever
        // the view moves: the view box is centred, the scroll kept inside the
        // overview. The generated boards are smaller than the original's
        // 256-cell ones, so a board narrower than the gump is centred in it.
        if gumps.minimap_view != Some(view) && !gumps.minimap_drag {
            gumps.minimap_view = Some(view);
            let axis = |lo: i32, size: i32, g: i32, d: i32| {
                if d <= g {
                    -(g - d) / 2
                } else {
                    (lo - (g - size) / 2).clamp(0, d - g)
                }
            };
            gumps.minimap_scroll =
                IVec2::new(axis(view.min.x, view.width(), gw, dim.x), axis(view.min.y, view.height(), gh, dim.y));
        }
        let pal = l.sprites.palette.clone();
        let h = minimap_image(l.images, &pal, gumps, game, UVec2::new(gw as u32, gh as u32), view);
        l.els.push(El::Img { img: h, x: 0.0, y: top, w: BAR_W, h: MINIMAP_H, alpha: 1.0, tile: false });
        l.hit(0.0, top, BAR_W, MINIMAP_H, Hit::Minimap);
        // drawText(server ? "s" : "c", 0, backBufferH - 12) in the gump's
        // default text style: font slot 0, white.
        let mark = if matches!(game.net, crate::session::Net::Client(_)) { "c" } else { "s" };
        l.styled(vec![(mark.into(), Color::WHITE)], 0.0, sh - 12.0, 20.0, 14.0, FONT0, true, Face::Sans, None, Align::Left);
    }
}

/// Moves the view so the board point under `cursor` on the Sky Overview is
/// in the middle of the board area (MinimapGump::setWorldScroll).
fn minimap_goto(gumps: &mut Gumps, cam: &mut Query<&mut Transform, With<MainCamera>>, cursor: Vec2, sh: f32) {
    let local = (cursor - Vec2::new(0.0, sh - MINIMAP_H)).clamp(Vec2::ZERO, Vec2::new(BAR_W - 1.0, MINIMAP_H - 1.0));
    let cell = (local.floor() + gumps.minimap_scroll.as_vec2()) * 2.0 + 1.0;
    let d = cell - gumps.view.center();
    if let Ok(mut t) = cam.single_mut() {
        t.translation.x += d.x * CELL_W;
        t.translation.y -= d.y * CELL_H;
    }
}

/// The nearest palette entry to an RGB colour by squared distance, the
/// first of equals (findColor); the overview's colorGreen,
/// colorYellow, colorBlack and colorWhite are findColor of (22, 255, 22),
/// (255, 255, 22), black and white.
fn find_color(pal: &ns_formats::palette::Palette, rgb: [i32; 3]) -> [u8; 4] {
    let mut best = (i32::MAX, [0u8; 3]);
    for c in pal.0.iter() {
        let d: i32 = (0..3).map(|i| (c[i] as i32 - rgb[i]).pow(2)).sum();
        if d < best.0 {
            best = (d, *c);
        }
    }
    [best.1[0], best.1[1], best.1[2], 255]
}

/// The Sky Overview as the gump shows it: one pixel per 2x2 board cells
/// (updateMinimapHash), island ground green, bridge pieces
/// yellow, sky black, and the view box in white (drawRect). Units and
/// buildings are not shown.
fn minimap_image(
    images: &mut Assets<Image>,
    pal: &ns_formats::palette::Palette,
    gumps: &mut Gumps,
    game: &Game,
    size: UVec2,
    view: IRect,
) -> Handle<Image> {
    let w = &game.world;
    let handle = match &gumps.minimap_img {
        Some(h) => h.clone(),
        None => {
            let mut img = crate::sprites::make_image(size.x, size.y, vec![0; (size.x * size.y * 4) as usize]);
            img.asset_usage = bevy::asset::RenderAssetUsages::all();
            let h = images.add(img);
            gumps.minimap_img = Some(h.clone());
            h
        }
    };
    let key = (w.tick / 10, gumps.minimap_scroll, view);
    if gumps.minimap_key == Some(key) {
        return handle;
    }
    gumps.minimap_key = Some(key);
    let (black, green, yellow, white) = (
        find_color(pal, [0, 0, 0]),
        find_color(pal, [22, 255, 22]),
        find_color(pal, [255, 255, 22]),
        find_color(pal, [255, 255, 255]),
    );
    let (iw, ih) = (size.x as i32, size.y as i32);
    let mut rgba = vec![0u8; (iw * ih * 4) as usize];
    let scroll = gumps.minimap_scroll;
    let mut put = |x: i32, y: i32, c: [u8; 4]| {
        if (0..iw).contains(&x) && (0..ih).contains(&y) {
            let i = ((y * iw + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&c);
        }
    };
    for y in 0..ih {
        for x in 0..iw {
            put(x, y, black);
        }
    }
    // Island ground first, then the bridge pieces over it.
    for pass in 0..2 {
        for cy in 0..w.height {
            for cx in 0..w.width {
                let g = w.cell(cx, cy).map(|c| c.ground);
                let c = match (pass, g) {
                    (0, Some(Ground::Island(_))) => green,
                    (1, Some(Ground::Bridge(_) | Ground::Platform(_))) => yellow,
                    _ => continue,
                };
                put(cx / 2 - scroll.x, cy / 2 - scroll.y, c);
            }
        }
    }
    let r = IRect::from_corners(view.min - scroll, view.max - scroll);
    for x in r.min.x..r.max.x {
        put(x, r.min.y, white);
        put(x, r.max.y - 1, white);
    }
    for y in r.min.y..r.max.y {
        put(r.min.x, y, white);
        put(r.max.x - 1, y, white);
    }
    if let Some(mut img) = images.get_mut(&handle) {
        img.data = Some(rgba);
    }
    handle
}

/// The Knowledge window: knowledge by element.
fn production_window(l: &mut Layout, game: &Game, hover: Option<&Hit>, sw: f32, sh: f32) {
    let units = palette(game);
    let power = game.world.player(game.me).map(|p| p.storm_power).unwrap_or(0);
    let (x0, y0) = (BAR_W - 48.0, 22.0);
    let rows: Vec<(&str, &str, Vec<&UnitRules>)> = ELEMENTS
        .iter()
        .map(|(t, name, gem)| (*name, *gem, units.iter().filter(|u| u.theme == Some(*t)).collect::<Vec<_>>()))
        .filter(|(_, _, v)| !v.is_empty())
        .collect();
    if rows.is_empty() {
        return;
    }
    let cols = rows.iter().map(|r| r.2.len()).max().unwrap_or(0) + 1;
    let (ww, wh) = ((cols as f32 * CELL.x).min(sw - x0), (rows.len() as f32 * CELL.y).min(sh - y0));
    l.fill(x0 - 1.0, y0 - 1.0, ww + 2.0, wh + 2.0, Color::srgba(0.0, 0.0, 0.0, 0.85));
    l.hit(x0, y0, ww, wh, Hit::Absorb);
    let marble = l.gump("A00");
    for (r, (label, gem, list)) in rows.iter().enumerate() {
        let y = y0 + r as f32 * CELL.y;
        if let Some(m) = &marble {
            l.tiled(m, x0 + 1.0, y + 1.0, CELL.x - 2.0, CELL.y - 2.0);
        }
        l.text(*label, x0, y + 10.0, CELL.x, 20.0, 16.0, true, GOLD, Align::Center);
        l.fill(x0 + 8.0, y + 36.0, CELL.x - 16.0, 1.0, Color::srgba(0.0, 0.0, 0.0, 0.5));
        if let Some(g) = l.sprites.by_label(l.images, "mana", gem) {
            l.image(&g, x0 + (CELL.x - g.w as f32) / 2.0, y + 58.0 - g.h as f32 / 2.0, g.w as f32, g.h as f32, 1.0);
        }
        for (c, u) in list.iter().enumerate() {
            let x = x0 + (c + 1) as f32 * CELL.x;
            if x + CELL.x > sw {
                break;
            }
            if let Some(m) = &marble {
                l.tiled(m, x + 1.0, y + 1.0, CELL.x - 2.0, CELL.y - 2.0);
            }
            let hit = Hit::Cell(u.name.clone());
            let poor = u.cost > power;
            if hover == Some(&hit) {
                l.fill(x + 1.0, y + 1.0, CELL.x - 2.0, CELL.y - 2.0, Color::srgba(1.0, 1.0, 0.8, 0.12));
            }
            if let Some(img) = unit_icon(l.sprites, l.images, &u.name) {
                l.fit(&img, x + 4.0, y + 6.0, CELL.x - 8.0, 62.0, 1.0);
            }
            // "Units will show red in this window if you need more Storm Power."
            if poor {
                l.fill(x + 1.0, y + 1.0, CELL.x - 2.0, CELL.y - 2.0, Color::srgba(0.8, 0.05, 0.0, 0.28));
            }
            l.text(u.description.clone(), x + 6.0, y + 72.0, CELL.x - 10.0, 34.0, 12.0, false, if poor { RED } else { WHITE }, Align::Left);
            l.hit(x, y, CELL.x, CELL.y, hit);
        }
    }
}

/// `FortGump::build`: the cost menu of a knowledge cell.
fn cost_menu(l: &mut Layout, game: &Game, name: &str, at: Vec2, hover: Option<&Hit>, sw: f32, sh: f32) {
    let w = &game.world;
    let Some(r) = w.rules.get(name) else { return };
    let check = w.can_produce(game.me, name);
    let (pw, ph) = (170.0, if check.is_ok() { 84.0 } else { 88.0 });
    let x = at.x.min(sw - pw - 4.0).max(BAR_W + 4.0);
    let y = at.y.min(sh - ph - 4.0).max(MENU_H + 2.0);
    l.panel(x, y, pw, ph);
    l.hit(x, y, pw, ph, Hit::Absorb);
    l.text(r.description.clone(), x + 12.0, y + 8.0, pw - 24.0, 18.0, 14.0, true, WHITE, Align::Left);
    let crystal = l.gump("A03").map(|c| (c.handle.clone(), c.w as f32, c.h as f32));
    l.els.push(El::Text {
        spans: vec![("Cost: ".into(), WHITE), (r.cost.to_string(), if check.is_ok() { YELLOW } else { RED })],
        x: x + 12.0,
        y: y + 28.0,
        w: pw - 24.0,
        h: 16.0,
        size: 14.0,
        bold: true,
        align: Align::Left,
        icon: crystal,
        shadow: SHADOW,
        face: Face::Sans,
    });
    let (iy, ih) = (y + 50.0, ph - 58.0);
    l.inset(x + 10.0, iy, pw - 20.0, ih);
    match check {
        Ok(_) => {
            let hit = Hit::Build(name.to_string());
            if hover == Some(&hit) {
                l.fill(x + 11.0, iy + 1.0, pw - 22.0, ih - 2.0, Color::srgba(1.0, 1.0, 1.0, 0.15));
            }
            l.text("Put into Production", x + 18.0, iy + 4.0, pw - 36.0, 18.0, 14.0, true, WHITE, Align::Left);
            l.hit(x + 10.0, iy, pw - 20.0, ih, hit);
        }
        Err(reason) => l.text(reason, x + 18.0, iy + 4.0, pw - 36.0, ih - 6.0, 13.0, true, RED, Align::Left),
    }
}

/// "Allied with ~i%s~." for a player, with "(One-Way)" where the other
/// side has not agreed.
pub(crate) fn allied_with(game: &Game, p: PlayerId) -> String {
    let w = &game.world;
    let names: Vec<String> = w
        .players
        .iter()
        .filter(|o| o.id != p && w.counts_as_ally(p, o.id))
        .map(|o| {
            let n = if o.id == game.me { "You".to_string() } else { o.name.clone() };
            if w.allied(p, o.id) {
                n
            } else {
                format!("{n} (One-Way)")
            }
        })
        .collect();
    if names.is_empty() {
        "nobody".into()
    } else {
        names.join(", ")
    }
}

/// The right-click information gumps; returns false when the subject is gone.
fn info_gump(l: &mut Layout, game: &Game, info: &Info, at: Vec2, hover: Option<&Hit>, sw: f32, sh: f32) -> bool {
    let w = &game.world;
    let name_of = |p: Option<PlayerId>| match p {
        Some(p) if p == game.me => "You".to_string(),
        Some(p) => w.player(p).map(|p| p.name.clone()).unwrap_or_default(),
        None => "Nobody".into(),
    };
    // Lines are (label, value); actions are (label, action, crystal, check).
    type Action = (String, MenuAction, bool, Option<bool>);
    let (title, lines, actions): (String, Vec<(String, String)>, Vec<Action>) = match info {
        Info::Unit(id) => {
            let Some(e) = w.entities.get(id) else { return false };
            let r = w.rules.get(&e.type_name);
            let title = r.map(|r| r.description.clone()).unwrap_or(e.type_name.clone());
            let mut lines = vec![("Owner: ".into(), name_of(e.owner))];
            if let Some(r) = r {
                lines.push(("Alignment: ".into(), theme_name(r.theme).into()));
                // "Class: ~i%s~.": the type's own `class`.
                let class = l.sprites.data.unit(&e.type_name).and_then(|u| u.def.string("class").map(String::from));
                lines.push(("Class: ".into(), class.unwrap_or_else(|| class_name(r.kind).into())));
                if r.max_hp_milli > 0 && e.hp < r.max_hp_milli {
                    lines.push(("Health: ".into(), format!("{}%", e.hp * 100 / r.max_hp_milli)));
                }
                if !e.complete() {
                    lines.push(("Built: ".into(), format!("{}%", e.built_permille / 10)));
                    if !r.mana.is_empty() && e.energy == 0 {
                        lines.push(("Status: ".into(), "Waiting for Energy".into()));
                    }
                }
                // A Workshop's Knowledge in production and its free slots
                // ("Production Slots Available: %s").
                if r.workshop && e.complete() {
                    for n in &e.work {
                        let d = w.rules.get(n).map_or(n.clone(), |t| t.description.clone());
                        lines.push(("Producing: ".into(), d));
                    }
                    let free = w.slots_of(e).saturating_sub(e.work.len());
                    lines.push(("Production Slots Available: ".into(), free.to_string()));
                }
            }
            if e.held_by.is_some() {
                let chained = w.chained_to(e).is_some();
                lines.push(("Status: ".into(), if chained { "Chained to an Altar".into() } else { "Captive".into() }));
            } else if e.stunned {
                lines.push(("Status: ".into(), "Immobilized".into()));
            }
            if e.cargo > 0 && r.is_some_and(|r| r.walker) {
                lines.push(("Carrying: ".into(), format!("Storm Crystal ({})", e.cargo)));
            }
            if let Some(p) = e.rider.and_then(|p| w.entities.get(&p)) {
                lines.push(("Carrying: ".into(), format!("Priest of {}", name_of(p.owner))));
            }
            if let Some(sp) = e.spell.as_deref().and_then(|s| w.rules.get(s)) {
                let what = if r.is_some_and(|r| r.kind == Kind::Obelisk) { "Holds: " } else { "Spell: " };
                lines.push((what.into(), format!("{} ({})", sp.description, sp.cost)));
            }
            if e.casting > 0 {
                let doing = if e.spell.is_some() { "Casting" } else { "Praying" };
                lines.push(("Status: ".into(), doing.into()));
            }
            if e.paralyzed_until > w.tick {
                lines.push(("Status: ".into(), "Paralyzed".into()));
            }
            if e.hidden_until > w.tick {
                lines.push(("Status: ".into(), "Invisible".into()));
            }
            if let Some(n) = (e.ritual > 0).then_some(e.runes) {
                lines.push(("Sacrifice: ".into(), format!("{n} of {} runes", ns_sim::world::RUNES)));
            }
            let mut actions: Vec<Action> = Vec::new();
            let mine = e.owner == Some(game.me);
            let free = e.held_by.is_none() && !e.stunned;
            if mine && free && e.cargo > 0 && r.is_some_and(|r| r.walker) {
                actions.push(("Drop Storm Crystal".into(), MenuAction::DropCrystal(*id), false, None));
            }
            if mine && e.rider.is_some() {
                actions.push(("Release Priest".into(), MenuAction::Release(*id), false, None));
            }
            // "Cast Devastation": the Spell read from an Obelisk.
            if let Some(sp) = e.spell.as_deref().and_then(|s| w.rules.get(s)).filter(|_| mine && free && e.casting <= 0) {
                actions.push((format!("Cast {} ({})", sp.description, sp.cost), MenuAction::Cast(*id), true, None));
            }
            // "Pray" (multiplayer only): the Priest asks for Devastation.
            if mine && free && e.casting <= 0 && e.spell.is_none() && w.multiplayer && r.is_some_and(|r| r.kind == Kind::Priest) {
                actions.push(("Pray".into(), MenuAction::Pray(*id), false, None));
            }
            // "Cause it to Meltdown ... (Multiplayer Only)": greyed out
            // at half health or less.
            if mine && e.complete() && w.multiplayer && r.is_some_and(|r| r.kind == Kind::Battery) {
                let act = if w.can_meltdown(*id) { MenuAction::Meltdown(*id) } else { MenuAction::Greyed };
                actions.push(("Meltdown!".into(), act, false, None));
            }
            // "Put Knowledge into Production": the Knowledge of the
            // Workshop's alignment it can take; then the Upgrade, for the
            // Workshop's own cost ("Upgrade costs %s%d").
            if mine && e.complete() && r.is_some_and(|r| r.workshop) {
                let mut can: Vec<&ns_sim::UnitRules> =
                    w.rules.units.values().filter(|t| w.can_slot(game.me, *id, &t.name).is_ok()).collect();
                can.sort_by_key(|t| (t.cost, t.name.clone()));
                for t in can {
                    actions.push((format!("Produce {} ({})", t.description, t.cost), MenuAction::Slot(*id, t.name.clone()), true, None));
                }
                if e.upgrades < ns_sim::world::MAX_UPGRADES {
                    let cost = r.map_or(0, |r| r.cost);
                    actions.push((format!("Upgrade costs {cost}"), MenuAction::Upgrade(*id), true, None));
                }
            }
            // The Priest raises Altars, Temples, and Workshops of an
            // alignment he has Knowledge of ("Build Altar"); as `World::raise`
            // checks, a Temple needs no Knowledge, only the mission's leave
            // (Tutorial 2 allows `windVortex` to a player knowing only
            // `sunArcher`).
            if mine && free && r.is_some_and(|r| r.kind == Kind::Priest) {
                let me = w.player(game.me);
                let known = |n: &str| me.is_some_and(|p| p.tech.is_empty() || p.tech.iter().any(|t| t.eq_ignore_ascii_case(n)));
                let mut raise: Vec<&ns_sim::UnitRules> = w
                    .rules
                    .units
                    .values()
                    .filter(|t| t.priest_built() && !w.is_excluded(&t.name) && w.is_allowed(game.me, &t.name))
                    .filter(|t| {
                        t.kind == Kind::Altar
                            || t.temple
                            || known(&t.name)
                            || t.workshop && w.knows_alignment(game.me, ns_sim::rules::theme_letter(t.theme))
                            || t.outpost && w.multiplayer
                    })
                    .filter(|t| !t.outpost || w.multiplayer)
                    .filter(|t| !t.name.eq_ignore_ascii_case("dais"))
                    .collect();
                raise.sort_by_key(|t| (!t.temple, t.workshop, t.cost, t.name.clone()));
                for t in raise {
                    actions.push((format!("Build {} ({})", t.description, t.cost), MenuAction::Raise(t.name.clone()), true, None));
                }
            }
            // The temples (`vortex` types, "Wind Temple" and the rest) and
            // the altar lead to the knowledge.
            let temple = l.sprites.data.unit(&e.type_name).is_some_and(|u| u.def.has_flag("vortex"));
            if mine && (temple || r.is_some_and(|r| r.kind == Kind::Altar)) {
                actions.push(("View Learned Knowledge".into(), MenuAction::Knowledge, false, None));
            }
            if mine && r.is_some_and(|r| r.salvageable()) {
                let gain = w.salvage_value(*id);
                actions.push((format!("Salvage gains {gain}"), MenuAction::Salvage(*id), true, None));
            }
            actions.push(("About".into(), MenuAction::About(e.type_name.clone()), false, None));
            if let Some(o) = e.owner {
                actions.push(("Player >".into(), MenuAction::PlayerMenu(o), false, None));
            }
            (title, lines, actions)
        }
        Info::Player(pid) => {
            let Some(p) = w.player(*pid) else { return false };
            let mut lines = Vec::new();
            if !matches!(game.net, Net::Local) {
                lines.push(("Status: ".into(), "Online".into()));
            }
            lines.push(("Priest: ".into(), if p.alive { "Alive".into() } else { "Dead".into() }));
            lines.push(("Allied with ".into(), allied_with(game, *pid)));
            let mut actions: Vec<Action> = vec![("View Player Info".into(), MenuAction::ViewPlayerInfo(*pid), false, None)];
            let me = game.me;
            if *pid != me {
                actions.push(("Ignore chat".into(), MenuAction::IgnoreChat(*pid), false, Some(game.ignored & bit(*pid) != 0)));
            }
            if p.alive {
                actions.push(("Find Priest!".into(), MenuAction::FindPriest(*pid), false, None));
            }
            let alive_me = w.player(me).is_some_and(|m| m.alive);
            if *pid != me && p.alive && alive_me {
                if w.allied(me, *pid) {
                    actions.push((format!("Send {GIFT}"), MenuAction::Send(*pid), true, None));
                }
                if w.counts_as_ally(me, *pid) {
                    if !w.alliance_locked(me, *pid) {
                        actions.push(("Break Alliance".into(), MenuAction::Ally(*pid, false), false, None));
                    }
                } else {
                    actions.push(("Request Alliance".into(), MenuAction::Ally(*pid, true), false, None));
                }
            }
            (format!("Player {}", p.name), lines, actions)
        }
    };
    // Wide enough for the title, every line and every action (and its
    // crystal) on one row: "Produce Sun Disc Thrower (300)" must not wrap
    // into the action below it.
    let icon_w = l.gump("A03").map_or(0.0, |c| c.w as f32 + 2.0);
    let lines_w = lines.iter().map(|(a, b)| drawn_width(&format!("{a}{b}"), 13.0) + 28.0);
    let actions_w = actions.iter().map(|(a, _, coin, _)| drawn_width(a, 13.0) + if *coin { icon_w } else { 0.0 } + 48.0);
    let pw = lines_w.chain(actions_w).fold(206.0f32.max(drawn_width(&title, 18.0) + 30.0), f32::max).ceil();
    let ph = 40.0 + lines.len() as f32 * 16.0 + 10.0 + actions.len() as f32 * 17.0 + 18.0;
    let x = at.x.min(sw - pw - 4.0).max(BAR_W + 4.0);
    let y = at.y.min(sh - ph - 4.0).max(MENU_H + 2.0);
    l.panel(x, y, pw, ph);
    l.hit(x, y, pw, ph, Hit::Absorb);
    l.text(title, x + 14.0, y + 10.0, pw - 28.0, 22.0, 18.0, true, WHITE, Align::Left);
    let mut ly = y + 36.0;
    for (label, value) in lines {
        l.spans(vec![(label, WHITE), (value, YELLOW)], x + 14.0, ly, pw - 28.0, 16.0, 13.0, true);
        ly += 16.0;
    }
    ly += 8.0;
    let ah = actions.len() as f32 * 17.0 + 6.0;
    l.inset(x + 12.0, ly, pw - 24.0, ah);
    let crystal = l.gump("A03").map(|c| (c.handle.clone(), c.w as f32, c.h as f32));
    for (i, (label, action, coin, check)) in actions.into_iter().enumerate() {
        let iy = ly + 3.0 + i as f32 * 17.0;
        let greyed = matches!(action, MenuAction::Greyed);
        let hit = Hit::Menu(action);
        if hover == Some(&hit) && !greyed {
            l.fill(x + 13.0, iy, pw - 26.0, 17.0, Color::srgba(1.0, 1.0, 1.0, 0.15));
        }
        if let Some(on) = check {
            check_mark(l, x + 16.0, iy + 2.0, on);
        }
        l.els.push(El::Text {
            spans: vec![(label, if greyed { Color::srgb(0.6, 0.6, 0.6) } else { WHITE })],
            x: x + 30.0,
            y: iy,
            w: pw - 48.0,
            h: 17.0,
            size: 13.0,
            bold: true,
            align: Align::Left,
            icon: if coin { crystal.clone() } else { None },
            shadow: SHADOW,
        face: Face::Sans,
        });
        if !greyed {
            l.hit(x + 12.0, iy, pw - 24.0, 17.0, hit);
        }
    }
    true
}

/// Palette entry 15, the outline of a `TextButtonGump`: (54,51,53) in
/// `gifcloud.col`, (55,51,54) in `titleMenu.gif`'s palette, as the retail
/// start screen shows it.
pub(crate) const BUTTON_OUTLINE: Color = Color::srgb(54.0 / 255.0, 51.0 / 255.0, 53.0 / 255.0);

/// A `TextButtonGump`, as on the start screen: a
/// one-pixel outline without its corners around a bevelled marble face
/// (`drawPanelRect`), the label in font slot 0 (`DefButtonTC`), white with a
/// black shadow one pixel down and right. A disabled button's label is
/// grey.
pub(crate) fn text_button<H>(l: &mut Layout<H>, label: &str, x: f32, y: f32, w: f32, h: f32, hot: bool, enabled: bool) {
    l.fill(x + 1.0, y, w - 2.0, 1.0, BUTTON_OUTLINE);
    l.fill(x + 1.0, y + h - 1.0, w - 2.0, 1.0, BUTTON_OUTLINE);
    l.fill(x, y + 1.0, 1.0, h - 2.0, BUTTON_OUTLINE);
    l.fill(x + w - 1.0, y + 1.0, 1.0, h - 2.0, BUTTON_OUTLINE);
    tell::marble(l, x + 1.0, y + 1.0, w - 2.0, h - 2.0, "A01", true, true);
    if hot && enabled {
        l.fill(x + 1.0, y + 1.0, w - 2.0, h - 2.0, Color::srgba(1.0, 1.0, 0.85, 0.18));
    }
    // A `~y` label (the Sacrifice menu's theme headings) is yellow.
    let (label, color) = match label.strip_prefix("~y") {
        Some(rest) => (rest, YELLOW),
        None => (label, if enabled { WHITE } else { Color::srgb(0.6, 0.6, 0.6) }),
    };
    l.styled(vec![(label.to_string(), color)], x, y, w, h, FONT0, true, Face::Sans, Some(Color::BLACK), Align::Button);
}

/// The menus' check mark (fortGump `C02`, grey `C00` when off).
pub(crate) fn check_mark<H>(l: &mut Layout<H>, x: f32, y: f32, on: bool) {
    if !on {
        return;
    }
    if let Some(c) = l.gump("C02") {
        l.image(&c, x, y, 13.0, 12.5, 1.0);
    }
}

/// A menu entry: text, an optional hot key shown after it, the command,
/// an optional check mark, a sub-menu and a player gem.
pub(crate) struct Item {
    label: String,
    key: Option<&'static str>,
    action: MenuAction,
    check: Option<bool>,
    sub: Vec<Item>,
    gem: Option<bool>,
    /// A player's Rank, pictured before the label.
    rank: Option<u8>,
}

fn item(label: impl Into<String>, action: MenuAction) -> Item {
    Item { label: label.into(), key: None, action, check: None, sub: Vec::new(), gem: None, rank: None }
}

impl Item {
    fn key(mut self, k: &'static str) -> Self {
        self.key = Some(k);
        self
    }
    fn check(mut self, on: bool) -> Self {
        self.check = Some(on);
        self
    }
}

/// Rows of the Options menu's two volume sub-menus.
pub(crate) const OPT_VOLUME: usize = 5;
pub(crate) const OPT_MUSIC_VOLUME: usize = 6;

/// The original menus (`ui.cpp`).
fn menu_items(i: usize, game: &Game, gumps: &Gumps, settings: &crate::Settings, fullscreen: bool) -> Vec<Item> {
    let w = &game.world;
    let local = matches!(game.net, Net::Local);
    let alive = w.player(game.me).is_some_and(|p| p.alive);
    match i {
        0 => {
            let mut v = Vec::new();
            let in_progress = alive && w.winner.is_none();
            // Leaving goes through the original confirmation pages.
            let leave = match &game.origin {
                crate::Start::Mission(_) => {
                    v.push(item("Review Mission Objectives - ", MenuAction::Objectives).key("F8"));
                    v.push(item("Restart Mission", MenuAction::Restart));
                    v.push(item("Leave Mission", MenuAction::Confirm("ABORT".into())));
                    MenuAction::Confirm("ABORT".into())
                }
                crate::Start::Demo(_) => {
                    v.push(item("Restart Demo", MenuAction::Restart));
                    v.push(item("Exit Demo", MenuAction::MainMenu));
                    MenuAction::MainMenu
                }
                _ if in_progress => {
                    let offered = w.player(game.me).is_some_and(|p| p.draw);
                    v.push(item("Declare a Draw", MenuAction::Draw).check(offered));
                    v.push(item("Leave Battle In Shame", MenuAction::Confirm("LeaveEarly".into())));
                    MenuAction::Confirm("LeaveEarly".into())
                }
                _ => {
                    v.push(item("Leave Battle Honorably", MenuAction::Confirm("LeaveNormal".into())));
                    MenuAction::MainMenu
                }
            };
            v.push(item("Main Menu", leave));
            let quit = if in_progress && !matches!(game.origin, crate::Start::Demo(_)) { MenuAction::Confirm("QUITABANDON".into()) } else { MenuAction::Quit };
            v.push(item("Quit Game", quit));
            v
        }
        1 => {
            let mut v = vec![
                item("Hide buildings - ", MenuAction::HideBuildings).key("F2").check(gumps.hide_buildings),
                item("Hide/Show chat - ", MenuAction::ToggleChat).key("F3"),
                item("View Home Temple - ", MenuAction::Home).key("F4"),
                item("View Your Priest - ", MenuAction::ViewPriest).key("F5"),
                item("View Knowledge - ", MenuAction::Knowledge).key("F6"),
                item("Hide Island Ownership - ", MenuAction::HideOwnership).key("F7").check(gumps.hide_ownership),
            ];
            if game.mission.is_some() {
                v.push(item("Review Mission Objectives - ", MenuAction::Objectives).key("F8"));
            }
            v.push(item("View Player List - ", MenuAction::PlayerList).key("F9"));
            v
        }
        2 => {
            // In the original's order (`ui.cpp` Options menu).
            let mut v = options_items(settings, fullscreen);
            if local {
                v.push(item("Pause - ", MenuAction::Pause).key("Shift-F9").check(game.paused));
                v.push(item(format!("Faster (now x{}) - ", game.speed), MenuAction::Faster).key("+"));
                v.push(item("Slower - ", MenuAction::Slower).key("-"));
            }
            v
        }
        3 => w
            .players
            .iter()
            .map(|p| {
                let host = matches!(game.net, Net::Host(_) | Net::Client(_)) && p.id == 1;
                let mut it = item(format!("{}{} >", p.name, if host { " - SERVER" } else { "" }), MenuAction::PlayerMenu(p.id));
                it.gem = Some(p.alive);
                // Multiplayer: the Rank before the name
                // (`makePlayerListMenu`).
                it.rank = w.multiplayer.then_some(p.rank);
                it
            })
            .collect(),
        _ => vec![item("General Help - ", MenuAction::GeneralHelp).key("F1"), item("Version", MenuAction::Version)],
    }
}

/// The start screen's two pop-up menus (`TitleMenuGump`): Help (button 3) has "General Help - F1", "Technical Help"
/// and "Version"; Options (button 7) is the battle's
/// Options menu without the battle's own rows.
pub(crate) fn front_menu(help: bool, settings: &crate::Settings, fullscreen: bool) -> Vec<Item> {
    if help {
        return vec![
            item("General Help - ", MenuAction::GeneralHelp).key("F1"),
            item("Technical Help", MenuAction::TechHelp),
            item("Version", MenuAction::Version),
        ];
    }
    options_items(settings, fullscreen)
}

fn options_items(settings: &crate::Settings, fullscreen: bool) -> Vec<Item> {
    let p = &settings.prefs;
    let mut volume = item("Sound Effect Volume", MenuAction::Sub(OPT_VOLUME));
    volume.sub = (1..=5).map(|n| item(format!("Volume {n}"), MenuAction::Volume(n)).check(p.volume == n)).collect();
    let mut music_volume = item("Music Volume", MenuAction::Sub(OPT_MUSIC_VOLUME));
    music_volume.sub = (1..=5).map(|n| item(format!("Volume {n}"), MenuAction::MusicVolume(n)).check(p.music_volume == n)).collect();
    vec![
        item(if fullscreen { "Window Mode" } else { "Full Screen" }, MenuAction::WindowMode),
        item("Sound On", MenuAction::ToggleSound).check(!settings.mute),
        item("Play Music", MenuAction::Music).check(p.music),
        item("Wind Noise", MenuAction::Wind).check(p.wind),
        item("Speaker Swap L/R", MenuAction::Swap).check(p.swap),
        volume,
        music_volume,
        item("Edge Scroll in Fullscreen", MenuAction::EdgeScroll).check(p.edge_scroll),
        item("Cursor Snap To Grid", MenuAction::Snap).check(p.snap),
        item("Auto-Demo", MenuAction::AutoDemo).check(p.auto_demo),
        item("Tell Tips at Startup", MenuAction::Tips).check(p.tips),
    ]
}

/// Applies one of the Options menu's settings; false for other actions.
pub(crate) fn apply_option(action: &MenuAction, settings: &mut crate::Settings, win: &mut Window) -> bool {
    match action {
        MenuAction::WindowMode => {
            win.mode = if win.mode == WindowMode::Windowed {
                WindowMode::BorderlessFullscreen(MonitorSelection::Current)
            } else {
                WindowMode::Windowed
            };
            return true;
        }
        MenuAction::ToggleSound => settings.mute = !settings.mute,
        _ => {
            let p = &mut settings.prefs;
            match *action {
                MenuAction::Music => p.music = !p.music,
                MenuAction::Wind => p.wind = !p.wind,
                MenuAction::Swap => p.swap = !p.swap,
                MenuAction::Volume(v) => p.volume = v,
                MenuAction::MusicVolume(v) => p.music_volume = v,
                MenuAction::EdgeScroll => p.edge_scroll = !p.edge_scroll,
                MenuAction::Snap => p.snap = !p.snap,
                MenuAction::AutoDemo => p.auto_demo = !p.auto_demo,
                MenuAction::Tips => p.tips = !p.tips,
                _ => return false,
            }
        }
    }
    settings.save_prefs();
    true
}

/// A pop-up menu at (x, y) with its open sub-menu beside it, for screens
/// with their own hit type.
#[allow(clippy::too_many_arguments)]
pub(crate) fn popup_menu<H: Clone + PartialEq>(l: &mut Layout<H>, items: &[Item], x: f32, y: f32, hover: Option<&H>, open_sub: Option<usize>, wrap: &dyn Fn(Hit) -> H) {
    let marble = l.gump("A00");
    if let Some((j, sy)) = drop_down(l, &marble, items, x, y, hover, open_sub, wrap) {
        if let Some(it) = items.get(j) {
            drop_down(l, &marble, &it.sub, x + menu_width(items), sy, hover, None, wrap);
        }
    }
}

/// The drop-down menu bar along the top of the board.
fn menu_bar(l: &mut Layout, game: &Game, gumps: &Gumps, hover: Option<&Hit>, sw: f32, settings: &crate::Settings, fullscreen: bool) {
    let marble = l.gump("A00");
    if let Some(m) = &marble {
        l.tiled(m, BAR_W, 0.0, sw - BAR_W, MENU_H);
    }
    l.fill(BAR_W, MENU_H - 1.0, sw - BAR_W, 1.0, Color::srgba(0.0, 0.0, 0.0, 0.6));
    l.hit(BAR_W, 0.0, sw - BAR_W, MENU_H, Hit::Absorb);
    for (i, title) in MENU_TITLES.iter().enumerate() {
        let x = menu_x(i);
        let tw = MENU_W[i] + 8.0;
        let hit = Hit::MenuTitle(i);
        if gumps.menu == Some(i) || hover == Some(&hit) {
            l.fill(x - 4.0, 0.0, tw + 6.0, MENU_H - 1.0, Color::srgba(0.0, 0.0, 0.0, 0.25));
        }
        l.text(*title, x, 0.0, tw, MENU_H, 13.0, true, WHITE, Align::Left);
        l.hit(x - 4.0, 0.0, tw + 6.0, MENU_H, hit);
    }
    let Some(i) = gumps.menu else { return };
    let items = menu_items(i, game, gumps, settings, fullscreen);
    let x = menu_x(i) - 6.0;
    let sub = drop_down(l, &marble, &items, x, MENU_H, hover, gumps.sub, &|h| h);
    if let Some((j, sy)) = sub {
        if let Some(it) = items.get(j) {
            let mw = menu_width(&items);
            drop_down(l, &marble, &it.sub, x + mw, sy, hover, None, &|h| h);
        }
    }
}

/// Rendered widths of the menu titles in 13-pixel bold Arial.
const MENU_W: [f32; 5] = [35.0, 29.0, 48.0, 45.0, 37.0];

/// Left edge of menu title `i`.
fn menu_x(i: usize) -> f32 {
    BAR_W + 8.0 + MENU_W[..i].iter().map(|w| w + 14.0).sum::<f32>()
}

fn menu_width(items: &[Item]) -> f32 {
    items
        .iter()
        .map(|it| text_width(&it.label, 13.0, true) + it.key.map(|k| text_width(k, 13.0, true)).unwrap_or(0.0) + 40.0 + if it.rank.is_some_and(|r| r as usize >= 10) { 26.0 } else if it.rank.is_some() { 13.0 } else { 0.0 })
        .fold(120.0, f32::max)
}

/// Draws one drop-down; returns the open sub-menu's item index and row y.
#[allow(clippy::too_many_arguments)]
fn drop_down<H: Clone + PartialEq>(
    l: &mut Layout<H>,
    marble: &Option<SpriteImage>,
    items: &[Item],
    x: f32,
    y: f32,
    hover: Option<&H>,
    open_sub: Option<usize>,
    wrap: &dyn Fn(Hit) -> H,
) -> Option<(usize, f32)> {
    let mw = menu_width(items);
    let mh = items.len() as f32 * ROW_H + 8.0;
    l.fill(x - 1.0, y - 1.0, mw + 2.0, mh + 2.0, Color::srgba(0.0, 0.0, 0.0, 0.8));
    if let Some(m) = marble {
        l.tiled(m, x, y, mw, mh);
    }
    l.hit(x, y, mw, mh, wrap(Hit::Absorb));
    let mut sub = None;
    for (j, it) in items.iter().enumerate() {
        let iy = y + 4.0 + j as f32 * ROW_H;
        let hit = wrap(Hit::Menu(it.action.clone()));
        let open = !it.sub.is_empty() && open_sub == Some(j);
        if hover == Some(&hit) || open {
            l.fill(x + 2.0, iy, mw - 4.0, ROW_H, Color::srgba(0.0, 0.0, 0.0, 0.3));
        }
        if let Some(on) = it.check {
            check_mark(l, x + 5.0, iy + 2.0, on);
        }
        if let Some(alive) = it.gem {
            if let Some(pi) = l.gump(if alive { "L07" } else { "L06" }) {
                l.image(&pi, x + 6.0, iy + 4.0, pi.w as f32, pi.h as f32, 1.0);
            }
        }
        let mut tx = x + 20.0;
        if let Some(r) = it.rank.and_then(|r| l.sprites.rank_icon(l.images, r)) {
            l.image(&r, tx, iy + 3.0, r.w as f32, r.h as f32, 1.0);
            tx += r.w as f32 + 3.0;
        }
        let mut spans = vec![(it.label.clone(), WHITE)];
        if let Some(k) = it.key {
            spans.push((k.to_string(), YELLOW));
        }
        if !it.sub.is_empty() {
            spans.push((" >".into(), WHITE));
        }
        l.spans(spans, tx, iy, mw - 4.0 - (tx - x), ROW_H, 13.0, true);
        l.hit(x, iy, mw, ROW_H, hit);
        if open {
            sub = Some((j, iy - 4.0));
        }
    }
    sub
}

/// Recent game messages, and chat lines while the Chat Window is hidden.
fn messages(l: &mut Layout, game: &Game, gumps: &Gumps, time: &Time, sw: f32) {
    let now = time.elapsed_secs_f64();
    let recent: Vec<&String> = game.messages.iter().filter(|(t, _)| now - t < 5.0).map(|(_, m)| m).collect();
    let top = if gumps.bar || gumps.menu.is_some() { 22.0 } else { 8.0 };
    for (i, m) in recent.iter().rev().take(4).rev().enumerate() {
        l.text((*m).clone(), BAR_W, top + i as f32 * 16.0, sw - BAR_W, 16.0, 14.0, true, WHITE, Align::Center);
    }
    if let Some(t) = game.desync {
        l.text(format!("Desynchronised at tick {t}"), BAR_W, 90.0, sw - BAR_W, 16.0, 14.0, true, RED, Align::Center);
    }
}

/// Seconds an unanswered draw offer stands.
const DRAW_WAIT: f64 = 30.0;

/// The victory or defeat picture once the match is decided.
fn outcome(l: &mut Layout, game: &Game, sw: f32, sh: f32) {
    let w = &game.world;
    if w.winner.is_none() || w.drawn {
        return;
    }
    let won = w.victorious(game.me);
    let pic = l.sprites.gif(l.images, if won { "d/victory.gif" } else { "d/Defeat.gif" }, None);
    if let Some(img) = pic {
        let s = ((sw - BAR_W - 40.0) / img.w as f32).min((sh - 60.0) / img.h as f32).min(1.0);
        let (iw, ih) = (img.w as f32 * s, img.h as f32 * s);
        let (x, y) = (BAR_W + (sw - BAR_W - iw) / 2.0, (sh - ih) / 2.0);
        l.image(&img, x, y, iw, ih, 1.0);
        l.hit(x, y, iw, ih, Hit::CloseOutcome);
    } else {
        l.text(if won { "Victory" } else { "Defeat" }, BAR_W, sh / 2.0 - 30.0, sw - BAR_W, 60.0, 48.0, false, WHITE, Align::Center);
    }
}

/// A one-line description of the bar item under the cursor.
fn tooltip(l: &mut Layout, game: &Game, hover: Option<&Hit>, cursor: Option<Vec2>, sw: f32) {
    let (Some(h), Some(c)) = (hover, cursor) else { return };
    let w = &game.world;
    let text = match h {
        Hit::Piece(slot) => w.piece(game.me, *slot).map(|p| format!("Bridge piece, {} cells", p.cells(0).len())),
        Hit::Stock(n) => w.rules.get(n).map(|r| format!("{} (ready to place)", r.description)),
        Hit::Cell(n) => w.rules.get(n).map(|r| format!("{}: {}", r.description, r.cost)),
        Hit::Tool(i) => CHAT_LISTS.get(*i).map(|t| format!("Chat to {}", t.1)),
        _ => None,
    };
    let Some(text) = text else { return };
    let tw = text_width(&text, 12.0, false) + 12.0;
    let x = (c.x + 14.0).min(sw - tw - 2.0);
    let y = if c.y + 36.0 > SCREEN_H { c.y - 22.0 } else { c.y + 18.0 };
    l.fill(x, y, tw, 16.0, Color::srgba(0.0, 0.0, 0.0, 0.75));
    l.text(text, x + 5.0, y, tw - 10.0, 16.0, 12.0, false, WHITE, Align::Left);
}

/// Spawns the UI tree for a layout.
pub(crate) fn spawn_tree(commands: &mut Commands, fonts: &UiFonts, images: &mut Assets<Image>, els: &[El]) -> Entity {
    let root = commands
        .spawn((
            Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() },
            Pickable::IGNORE,
            GlobalZIndex(10),
        ))
        .id();
    let abs = |x: f32, y: f32, w: f32, h: f32| Node {
        position_type: PositionType::Absolute,
        left: px(x),
        top: px(y),
        width: px(w),
        height: px(h),
        ..default()
    };
    commands.entity(root).with_children(|p| {
        for el in els {
            match el {
                El::Fill { x, y, w, h, color } => {
                    p.spawn((abs(*x, *y, *w, *h), BackgroundColor(*color)));
                }
                El::Outline { x, y, w, h, color } => {
                    p.spawn((
                        Node { border: UiRect::all(px(1)), ..abs(*x, *y, *w, *h) },
                        BorderColor::all(*color),
                    ));
                }
                El::Img { img, x, y, w, h, alpha, tile } => {
                    let mode = if *tile {
                        NodeImageMode::Tiled { tile_x: true, tile_y: true, stretch_value: 1.0 }
                    } else {
                        NodeImageMode::Stretch
                    };
                    p.spawn((
                        abs(*x, *y, *w, *h),
                        ImageNode { image: img.clone(), color: Color::srgba(1.0, 1.0, 1.0, *alpha), image_mode: mode, ..default() },
                    ));
                }
                El::Inline { head, icon, tail, x, y, w, h, size, bold } => {
                    let font = if *bold { fonts.bold.clone() } else { fonts.regular.clone() };
                    let tf = TextFont { font: font.into(), font_size: FontSize::Px(*size), font_smoothing: FontSmoothing::None, ..default() };
                    let shadow = TextShadow { offset: Vec2::splat(1.0), color: Color::srgba(0.0, 0.0, 0.0, 0.85) };
                    p.spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, ..abs(*x, *y, *w, *h) }).with_children(|row| {
                        for (i, part) in [head, tail].into_iter().enumerate() {
                            if i == 1 {
                                let (img, iw, ih) = icon;
                                row.spawn((
                                    Node { width: px(*iw), height: px(*ih), margin: UiRect::horizontal(px(2)), flex_shrink: 0.0, ..default() },
                                    ImageNode::new(img.clone()),
                                ));
                            }
                            let Some((first, rest)) = part.split_first() else { continue };
                            row.spawn((Text::new(first.0.clone()), tf.clone(), TextColor(first.1), shadow))
                                .with_children(|t| {
                                    for (s, c) in rest {
                                        t.spawn((TextSpan::new(s.clone()), tf.clone(), TextColor(*c)));
                                    }
                                });
                        }
                    });
                }
                El::Text { spans, x, y, w, h, size, bold, align, icon, shadow, face } => {
                    let room = *w - icon.as_ref().map_or(0.0, |i| i.1);
                    if let Some(t) = text_image(fonts, images, spans, *face, *size, *bold, Some(room), *align, *shadow) {
                        // Placed by its measured width, as the original placed
                        // a sized label (align flag 4 centres with integer
                        // division). An icon follows the text directly, at
                        // the end of its advance, like an inline `~[I...]`
                        // image (`GraphicMarkup::draw`).
                        // The crystal's hotspot is its bottom-right pixel
                        // (bounds -10,-13 to 0,0), so its bottom row is the
                        // baseline row and its ascent is its height less one.
                        // The line's ascent is the larger of the font's and
                        // the image's. Alone, the text is centred vertically.
                        let (iw, ih) = icon.as_ref().map_or((0.0, 0.0), |i| (i.1, i.2));
                        let image_ascent = (ih - 1.0).max(0.0);
                        let content = t.advance + iw;
                        let left = match align {
                            Align::Left => 0.0,
                            Align::Center => ((*w - content) / 2.0).floor(),
                            Align::Right => *w - content,
                            Align::Button => ((*w - 2.0 - (content - 1.0)) / 2.0).trunc() + 2.0,
                        };
                        let align_items = if icon.is_some() { AlignItems::FlexStart } else { AlignItems::Center };
                        p.spawn(Node { flex_direction: FlexDirection::Row, align_items, ..abs(*x, *y, *w, *h) }).with_children(|row| {
                            let top = (image_ascent - t.ascent).max(0.0);
                            row.spawn((
                                Node {
                                    width: px(t.w),
                                    height: px(t.h),
                                    margin: UiRect { left: px(left), top: px(top), ..default() },
                                    flex_shrink: 0.0,
                                    ..default()
                                },
                                ImageNode::new(t.image),
                            ));
                            if let Some((img, iw, _)) = icon {
                                row.spawn((
                                    Node {
                                        width: px(*iw),
                                        height: px(ih),
                                        margin: UiRect { left: px(t.advance - t.w), top: px((t.ascent - image_ascent).max(0.0)), ..default() },
                                        flex_shrink: 0.0,
                                        ..default()
                                    },
                                    ImageNode::new(img.clone()),
                                ));
                            }
                        });
                        continue;
                    }
                    let font = match (face, *bold) {
                        (Face::Sans, false) => fonts.regular.clone(),
                        (Face::Sans, true) => fonts.bold.clone(),
                        (Face::Serif, false) => fonts.serif.clone(),
                        (Face::Serif, true) => fonts.serif_bold.clone(),
                        (Face::Mono, _) => fonts.mono.clone(),
                    };
                    let tf = TextFont { font: font.into(), font_size: FontSize::Px(*size), font_smoothing: FontSmoothing::None, ..default() };
                    let justify = match align {
                        Align::Left => JustifyContent::FlexStart,
                        Align::Center | Align::Button => JustifyContent::Center,
                        Align::Right => JustifyContent::FlexEnd,
                    };
                    let text_justify = match align {
                        Align::Left => Justify::Left,
                        Align::Center | Align::Button => Justify::Center,
                        Align::Right => Justify::Right,
                    };
                    p.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: justify,
                        align_items: AlignItems::Center,
                        ..abs(*x, *y, *w, *h)
                    })
                    .with_children(|row| {
                        let (first, rest) = spans.split_first().map(|(f, r)| (f.clone(), r.to_vec())).unwrap_or_default();
                        row.spawn((
                            Text::new(first.0),
                            tf.clone(),
                            TextColor(first.1),
                            TextLayout::justify(text_justify),
                            TextShadow { offset: Vec2::splat(1.0), color: shadow.unwrap_or(Color::NONE) },
                            Node { max_width: px(*w), ..default() },
                        ))
                        .with_children(|t| {
                            for (s, c) in rest {
                                t.spawn((TextSpan::new(s), tf.clone(), TextColor(c)));
                            }
                        });
                        if let Some((img, iw, ih)) = icon {
                            row.spawn((
                                Node { width: px(*iw), height: px(*ih), margin: UiRect::left(px(2)), ..default() },
                                ImageNode::new(img.clone()),
                            ));
                        }
                    });
                }
            }
        }
    });
    root
}
