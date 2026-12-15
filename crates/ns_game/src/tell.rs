//! The Tell viewer and the Chat Window.
//!
//! *Tell* is the original's name for its message dialogs: the pages of
//! `d/tell.english` ("Alliance Requested", "Leave Battle In Shame", "Quit
//! Program", ...), the help pages of `d/help.english` (F1 and "About" on a
//! unit), the mission briefings (`d/<mission>.english`, F8) and the player
//! list (F9). They share the page markup ([`crate::markup`]) and the
//! `$Button=Label,Action,Target` commands.
//!
//! The **Chat Window** is a strip under the board, hidden until
//! Enter or an incoming line brings it up; F3 shows or hides it (see
//! [`chat_window`]). It lists messages with the sender's name in their
//! colour; `<<name>>` marks a private message. Enter starts typing and sends.
//! A `name:` prefix sends to that player only, `allies:` to your allies and
//! `battle:` to everybody; Tab completes a player's name.

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::ButtonState;
use bevy::prelude::*;
use ns_sim::world::{bit, MAX_CHAT};
use ns_sim::{CommandKind, PlayerId};

use crate::gump::{allied_with, text_button, text_width, theme_name, Align, El, Gumps, Hit, Layout, BAR_W, GOLD, WHITE, YELLOW};
use crate::markup::{self, Button, Doc, Line, LineKind};
use crate::session::{Game, Net};
use crate::sprites::{SpriteImage, Sprites};
use crate::view::player_color;

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    /// A section of the help file by anchor.
    Help(String),
    /// A briefing page of a mission ("" is the first).
    Mission(String, String),
    /// A section of `d/tell.english` with its `{param.N}` values.
    Tell(String, Vec<String>),
    /// A section of a campaign guide (`d/guide2.english`, `[Overview]`).
    Guide(String, String),
    /// The player list (F9).
    Players,
    /// One player's details.
    PlayerInfo(PlayerId),
    /// Battle statistics (the "Stat" toolbar button).
    Stats,
    /// Technical Help: a Windows Help file's Contents, or one of its topics
    /// by context hash (see [`crate::techhelp`]).
    TechHelp(String, Option<i32>),
}

#[derive(Clone)]
pub struct Tell {
    pub page: Page,
    pub doc: Doc,
    pub history: Vec<Page>,
    /// First line shown, and the largest useful value.
    pub scroll: usize,
    pub max_scroll: usize,
    /// The text area (for the mouse wheel).
    pub area: Rect,
    /// When the page was shown (for `$Timeout`), once someone noted it.
    pub opened: Option<f64>,
}

/// The saved values pages read (`{DoneTutorial1}`, `{autoDemo}`).
pub type Globals<'a> = &'a dyn Fn(&str) -> Option<String>;

fn no_globals(_: &str) -> Option<String> {
    None
}

impl Tell {
    pub fn new(page: Page, doc: Doc, history: Vec<Page>) -> Self {
        Tell { page, doc, history, scroll: 0, max_scroll: 0, area: Rect::default(), opened: None }
    }
}

/// Opens a page, replacing whatever was shown.
pub fn open(gumps: &mut Gumps, game: &Game, sprites: &Sprites, page: Page) {
    let doc = build(&page, game, sprites);
    gumps.tell = Some(Tell::new(page, doc, Vec::new()));
    gumps.menu = None;
    gumps.sub = None;
    gumps.popup = None;
}

/// Follows a link or a `Tell` button: a page of the open mission, a section
/// of `tell.english`, a player, or a help anchor.
pub fn follow(gumps: &mut Gumps, game: &Game, sprites: &Sprites, target: &str) {
    gumps.tell = follow_from(gumps.tell.take(), Some(game), sprites, target, &no_globals);
}

/// The page a link or `Tell` button leads to from `current`; `None` closes
/// the viewer (`Blank`).
pub fn follow_from(current: Option<Tell>, game: Option<&Game>, sprites: &Sprites, target: &str, globals: Globals) -> Option<Tell> {
    let target = target.trim().trim_start_matches('#');
    if target.eq_ignore_ascii_case("blank") || target.is_empty() {
        return None;
    }
    if target.eq_ignore_ascii_case("{global.priorTell}") {
        return back_from(current, game, sprites, globals);
    }
    let page = current.as_ref().map(|t| t.page.clone());
    let guide = target.split_once('.').filter(|(f, _)| f.to_ascii_lowercase().starts_with("guide"));
    let next = if let Some((file, hash)) = crate::techhelp::parse_target(target) {
        Page::TechHelp(file, hash)
    } else if let Some(p) = target.strip_prefix("player:").and_then(|p| p.parse().ok()) {
        Page::PlayerInfo(p)
    } else if let Some((file, section)) = guide {
        Page::Guide(file.to_ascii_lowercase(), section.to_string())
    } else if let Some(Page::Mission(m, _)) = &page {
        let has = sprites.data.mission(m, "english").is_some_and(|s| s.pages.iter().any(|(n, _)| names(n).any(|x| x.eq_ignore_ascii_case(target))));
        if has {
            Page::Mission(m.clone(), target.to_string())
        } else {
            other_page(sprites, target)
        }
    } else {
        other_page(sprites, target)
    };
    let doc = build_with(&next, game, sprites, globals);
    let mut history = current.map(|t| t.history).unwrap_or_default();
    if let Some(c) = page {
        history.push(c);
    }
    Some(Tell::new(next, doc, history))
}

fn other_page(sprites: &Sprites, target: &str) -> Page {
    let tell = sprites.data.vfs.read_text("d/tell.english").unwrap_or_default();
    if find_section(&tell, target).is_some() {
        Page::Tell(target.to_string(), Vec::new())
    } else {
        Page::Help(target.to_string())
    }
}

pub fn back(gumps: &mut Gumps, game: &Game, sprites: &Sprites) {
    let t = gumps.tell.take();
    let keep = t.clone();
    gumps.tell = back_from(t, Some(game), sprites, &no_globals).or(keep);
}

/// The previous page; `None` when there is none.
pub fn back_from(current: Option<Tell>, game: Option<&Game>, sprites: &Sprites, globals: Globals) -> Option<Tell> {
    let mut t = current?;
    let page = t.history.pop()?;
    t.doc = build_with(&page, game, sprites, globals);
    t.page = page;
    t.scroll = 0;
    t.opened = None;
    Some(t)
}

/// Regenerates pages that show the live match (the player list).
pub fn refresh(t: &mut Tell, game: &Game) {
    if matches!(t.page, Page::Players | Page::PlayerInfo(_) | Page::Stats) {
        t.doc = generated(&t.page, game);
    }
}

/// The names a page goes by: stacked headers (`[Succeeded][BadTeamDead]`)
/// name the same page.
pub fn names(section: &str) -> impl Iterator<Item = &str> {
    section.split("][")
}

/// The body of `[name]` in an INI-style text (`tell.english`); stacked
/// headers (`[A][B]`) all name the same body.
fn find_section<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("[{}]", name.to_ascii_lowercase());
    let lower = src.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&key) {
        let at = from + i;
        let line_start = lower[..at].rfind('\n').map(|n| n + 1).unwrap_or(0);
        if lower[line_start..at].chars().all(|c| c == ']' || c == '[' || c.is_alphanumeric() || c == '.') {
            let body = lower[at..].find('\n').map(|n| at + n + 1).unwrap_or(src.len());
            let end = body + lower[body..].find("\n[").map(|n| n + 1).unwrap_or(src.len() - body);
            return Some(&src[body..end]);
        }
        from = at + key.len();
    }
    None
}

/// The campaign guides, `guideSpec` (`{DataDir}\guide*.{currentLanguage}`
/// in `setup.cfg`): file stems in order (`guide1`, `guide1sep`, ...).
pub fn guides(sprites: &Sprites) -> Vec<String> {
    let mut v: Vec<String> = sprites
        .data
        .vfs
        .list()
        .into_iter()
        .filter_map(|p| p.strip_prefix("d/").and_then(|p| p.strip_suffix(".english")).filter(|p| p.starts_with("guide")).map(String::from))
        .collect();
    v.sort();
    v
}

/// A guide's `title = "..."`.
fn guide_title(sprites: &Sprites, stem: &str) -> String {
    sprites.data.vfs.read_text(&format!("d/{stem}.english")).and_then(|s| tell_value(&s, "title")).unwrap_or_else(|| stem.to_string())
}

/// `$Menu=@{guideSpec},Action,Target`: one entry per guide, titled by the
/// guide, with `{cur.file}` in the target standing for its file.
fn expand_guides(body: &str, sprites: &Sprites) -> String {
    let mut out = String::new();
    for line in body.lines() {
        match line.trim().strip_prefix("$Menu=@{guideSpec},") {
            Some(rest) => {
                for g in guides(sprites) {
                    out.push_str(&format!("$Menu={},{}\n", guide_title(sprites, &g), rest.replace("{cur.file}", &g)));
                }
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// `$Menu=*TECHLIST*,...` (`SacrificeMenu`): under
/// a heading for each theme, the units the Sacrifice may teach as "%s
/// (Level %d)"; then "Upgrade Altar to Level %d" (only for an Altar on
/// the home island), "Altar at Max Level", or, once everything is known,
/// "ADVANCE TO RANK %s!!"; last "Get 5,000" Storm Power.
fn expand_techlist(body: &str, game: &Game) -> String {
    let mut out = String::new();
    for line in body.lines() {
        if line.trim().starts_with("$Menu=*TECHLIST*") {
            out.push_str(&techlist(game));
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn techlist(game: &Game) -> String {
    let w = &game.world;
    let mut out = String::new();
    // Every theme's heading, in yellow and not to be picked, its units,
    // and a separator (`menuSeparator`), whether it has units or not.
    let list = w.sacrifice_list(game.me);
    for (t, name) in [(ns_formats::Theme::Wind, "Wind"), (ns_formats::Theme::Rain, "Rain"), (ns_formats::Theme::Thunder, "Thunder"), (ns_formats::Theme::Sun, "Sun")] {
        out.push_str(&format!("$Checked=~y{name},DoNothing,,0,0\n"));
        for (n, new) in &list {
            let Some(r) = w.rules.get(n).filter(|r| r.theme == Some(t)) else { continue };
            out.push_str(&format!("$Checked={} (Level {}),Reward,{n},0,{}\n", menu_label(&r.description), r.level, *new as u8));
        }
        out.push_str("$Menu=---,DoNothing,\n");
    }
    let Some(p) = w.player(game.me) else { return out };
    if w.all_known(game.me) && p.rank < ns_sim::world::MAX_RANK {
        // The new Rank's picture (`menuAddSacrificeList`:
        // "ADVANCE TO RANK %s!!" with `getRankIcon`).
        out.push_str(&format!("$Menu=ADVANCE TO RANK <!\"{RANK_PICTURE}.{}\">!!,Reward,{}\n", p.rank + 1, ns_sim::world::REWARD_RANK));
    } else if p.altar_level < ns_sim::world::MAX_ALTAR {
        let on = if w.can_upgrade_altar(game.me) { 1 } else { 0 };
        out.push_str(&format!("$Checked=Upgrade Altar to Level {},Reward,{},0,{on}\n", p.altar_level + 1, ns_sim::world::REWARD_ALTAR));
    } else {
        out.push_str("$Checked=Altar at Max Level,DoNothing,,0,0\n");
    }
    // "Get 5,000 ~[IfortGump.3]": the Storm Power crystal after it.
    out.push_str(&format!("$Menu={},RequestStormpower,\n", menu_label("Get 5,000 <!\"fortGump.3\">")));
    out
}

/// A label for a built `$Menu` line: its commas escaped (`&#44;`), as
/// the original adds these entries to the menu directly, not as text.
fn menu_label(s: &str) -> String {
    s.replace(',', "&#44;")
}

/// Builds the document for a page.
pub fn build(page: &Page, game: &Game, sprites: &Sprites) -> Doc {
    build_with(page, Some(game), sprites, &no_globals)
}

/// Builds a page, in a match or (`game` = `None`) at the start screen.
pub fn build_with(page: &Page, game: Option<&Game>, sprites: &Sprites, globals: Globals) -> Doc {
    let in_mission = game.is_some_and(|g| g.mission.is_some());
    let flag_of = |f: &str| f.eq_ignore_ascii_case("inMission") && in_mission || globals(f).is_some_and(|v| markup::is_set(&v));
    match page {
        Page::TechHelp(file, hash) => crate::techhelp::doc(sprites, file, *hash),
        Page::Help(anchor) => {
            let src = sprites.data.vfs.read_text("d/help.english").unwrap_or_default();
            let Some(body) = markup::section(&src, anchor) else {
                return Doc { title: "Help".into(), lines: vec![text_line(format!("There is no help on \"{anchor}\"."), WHITE)], ..Doc::default() };
            };
            let unit = anchor.strip_suffix("Type").or_else(|| anchor.strip_suffix("type")).and_then(|n| game.and_then(|g| g.world.rules.get(n)));
            let info = || match unit {
                Some(r) => {
                    let mut v = vec![format!("Cost in Storm Power: {}", r.cost)];
                    if r.has_hp && r.max_hp_milli > 0 {
                        v.push(format!("Hit Points: {}", r.max_hp_milli / 1000));
                    }
                    v.push(format!("Alignment: {}", theme_name(r.theme)));
                    v
                }
                None => Vec::new(),
            };
            let body = markup::substitute(body, &|k| globals(k));
            let mut doc = markup::parse(&body, &flag_of, &info);
            if let Some(r) = unit {
                if doc.title.is_empty() {
                    doc.title = r.description.clone();
                }
                // The encyclopedia picture (the type's `help` frame).
                doc.lines.insert(0, Line { kind: LineKind::Body, spans: Vec::new(), icon: Some((r.name.clone(), "help".into())), link: None, inline: Vec::new() });
            }
            doc
        }
        Page::Mission(name, page) => {
            let Some(m) = sprites.data.mission(name, "english") else { return Doc::default() };
            let title = m.title().map(String::from).unwrap_or_default();
            let body = if page.is_empty() {
                m.pages.iter().find(|(n, _)| n.eq_ignore_ascii_case("A.")).or(m.pages.first())
            } else {
                m.pages.iter().find(|(n, _)| names(n).any(|x| x.eq_ignore_ascii_case(page)))
            };
            let Some((_, body)) = body else { return Doc::default() };
            let body = markup::substitute(body, &|k| match k {
                "mission.title" => Some(title.clone()),
                "mission.fileName" => Some(name.clone()),
                _ => globals(k),
            });
            let mut doc = markup::parse(&body, &|f| f.eq_ignore_ascii_case("inMission") || flag_of(f), &Vec::new);
            if doc.title.is_empty() {
                doc.title = title;
            }
            doc
        }
        Page::Guide(stem, section) => {
            let src = sprites.data.vfs.read_text(&format!("d/{stem}.english")).unwrap_or_default();
            let Some(body) = find_section(&src, section) else { return Doc::default() };
            let value = |k: &str| -> Option<String> {
                if let Some(g) = k.strip_suffix(".title") {
                    return Some(guide_title(sprites, &g.to_ascii_lowercase()));
                }
                if k == "cur.file" {
                    return Some(stem.clone());
                }
                globals(k)
            };
            let body = markup::substitute(body, &value);
            markup::parse(&body, &flag_of, &Vec::new)
        }
        Page::Tell(section, params) => {
            let src = sprites.data.vfs.read_text("d/tell.english").unwrap_or_default();
            let Some(body) = find_section(&src, section) else { return Doc::default() };
            let body = expand_guides(body, sprites);
            let body = match game {
                Some(g) => expand_techlist(&body, g),
                None => body,
            };
            let mission_title = game
                .and_then(|g| g.mission.as_ref())
                .and_then(|m| sprites.data.mission(m, "english"))
                .and_then(|m| m.title().map(String::from))
                .unwrap_or_default();
            // `name=value` parameters stand for the original's variables
            // (`tipNumber`).
            let var = |k: &str| params.iter().find_map(|p| p.strip_prefix(k).and_then(|r| r.strip_prefix('=')).map(String::from));
            let value = |k: &str| -> Option<String> {
                if let Some(n) = k.strip_prefix("param.").and_then(|n| n.parse::<usize>().ok()) {
                    return Some(params.get(n.wrapping_sub(1)).cloned().unwrap_or_default());
                }
                // `{@tell.KEY|fallback}`: a `KEY="..."` line of this file.
                if let Some(r) = k.strip_prefix("@tell.") {
                    let (key, fallback) = r.split_once('|').unwrap_or((r, ""));
                    return Some(tell_value(&src, key).unwrap_or_else(|| fallback.to_string()));
                }
                if let Some(v) = var(k) {
                    return Some(v);
                }
                match k {
                    "version" => Some(format!("1.0 (ns_game {})", env!("CARGO_PKG_VERSION"))),
                    "mission.title" => Some(mission_title.clone()),
                    _ => globals(k),
                }
            };
            let body = markup::substitute(&body, &value);
            let set = |v: &str| !v.is_empty() && v != "0";
            let flag = |f: &str| match f.strip_prefix("param.").and_then(|n| n.parse::<usize>().ok()) {
                Some(n) => params.get(n.wrapping_sub(1)).is_some_and(|v| set(v)),
                None => var(f).is_some_and(|v| set(&v)) || flag_of(f),
            };
            markup::parse(&body, &flag, &Vec::new)
        }
        Page::Players | Page::PlayerInfo(_) | Page::Stats => game.map(|g| generated(page, g)).unwrap_or_default(),
    }
}

/// The value of a `key="..."` line of `d/tell.english` (`[TipList]`).
fn tell_value(src: &str, key: &str) -> Option<String> {
    src.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        k.trim().eq_ignore_ascii_case(key).then(|| v.trim().trim_matches('"').to_string())
    })
}

/// The startup tip page ("Did You Know?", `[Tips]`) showing tip `n`.
pub fn tips_page(n: u32) -> Page {
    Page::Tell("Tips".into(), vec![format!("tipNumber={n}")])
}

/// The tip page's `TellTip` buttons: 1 (Prior Tip)
/// goes back a tip, 2 (Next Tip) and 3 (OK) on one, so the next start
/// shows the following tip. Every button but OK shows the page again.
pub fn tell_tip(next_tip: &mut u32, arg: &str) -> Option<Page> {
    match arg.trim() {
        "1" => *next_tip = next_tip.saturating_sub(1),
        _ => *next_tip += 1,
    }
    (arg.trim() != "3").then(|| tips_page(*next_tip))
}

fn text_line(s: String, c: Color) -> Line {
    Line { kind: LineKind::Body, spans: vec![(s, c, false)], icon: None, link: None, inline: Vec::new() }
}

fn gap() -> Line {
    Line { kind: LineKind::Gap, spans: Vec::new(), icon: None, link: None, inline: Vec::new() }
}

/// The player list and player pages, from the live match.
fn generated(page: &Page, game: &Game) -> Doc {
    let w = &game.world;
    let online = !matches!(game.net, Net::Local);
    match page {
        Page::Stats => {
            let mut lines = Vec::new();
            let secs = w.tick / ns_sim::TICK_HZ as u64;
            lines.push(text_line(format!("Battle time: {}:{:02}", secs / 60, secs % 60), WHITE));
            lines.push(gap());
            for p in &w.players {
                let islands = w.islands.iter().filter(|i| i.owner == Some(p.id)).count();
                let units = w.entities.values().filter(|e| e.owner == Some(p.id)).count();
                let bridges = w.cells.iter().filter(|c| c.ground == ns_sim::Ground::Bridge(p.id)).count();
                let mut spans = vec![(p.name.clone(), player_color(&p.color), true)];
                spans.push((format!("   {islands} islands, {units} units, {bridges} bridge squares"), WHITE, false));
                if p.id == game.me || w.allied(game.me, p.id) {
                    spans.push((format!(", {} Storm Power", p.storm_power), YELLOW, false));
                }
                if !p.alive {
                    spans.push((" - Priest dead".into(), markup::RED, false));
                }
                lines.push(Line { kind: LineKind::Body, spans, icon: None, link: Some(format!("player:{}", p.id)), inline: Vec::new() });
            }
            Doc { title: "Battle Statistics".into(), lines, ..Doc::default() }
        }
        Page::PlayerInfo(pid) => {
            let Some(p) = w.player(*pid) else { return Doc::default() };
            let mut lines = vec![Line {
                kind: LineKind::Body,
                spans: vec![("Colour: ".into(), WHITE, true), (p.color.clone(), player_color(&p.color), true)],
                icon: None,
                link: None,
                inline: Vec::new(),
            }];
            let row = |k: &str, v: String| Line { kind: LineKind::Body, spans: vec![(k.to_string(), WHITE, true), (v, YELLOW, true)], icon: None, link: None, inline: Vec::new() };
            if online {
                lines.push(row("Status: ", "Online".into()));
            }
            lines.push(row("Priest: ", if p.alive { "Alive".into() } else { "Dead".into() }));
            // Multiplayer play: the Rank the player brought (`rankHelp`).
            if w.multiplayer && !p.basics.is_empty() {
                let mut l = row("Rank: ", String::new());
                l.inline = vec![(RANK_PICTURE.into(), p.rank.to_string(), "Rank: ".len())];
                lines.push(l);
            }
            lines.push(row("Allied with ", allied_with(game, *pid)));
            if *pid == game.me || w.allied(game.me, *pid) {
                lines.push(row("Storm Power: ", p.storm_power.to_string()));
            }
            let islands = w.islands.iter().filter(|i| i.owner == Some(*pid)).count();
            lines.push(row("Islands: ", islands.to_string()));
            let units = w.entities.values().filter(|e| e.owner == Some(*pid)).count();
            lines.push(row("Units: ", units.to_string()));
            Doc { title: format!("Player \"{}\"", p.name), lines, ..Doc::default() }
        }
        _ => {
            let mut lines = Vec::new();
            for p in &w.players {
                let host = online && p.id == 1;
                let mut spans = vec![(p.name.clone(), player_color(&p.color), true)];
                if host {
                    spans.push((" - SERVER".into(), WHITE, true));
                }
                if p.id == game.me {
                    spans.push((" (You)".into(), WHITE, false));
                }
                let state = if !p.alive {
                    "Priest dead"
                } else if p.id == game.me {
                    ""
                } else if w.allied(game.me, p.id) {
                    "Ally"
                } else if w.counts_as_ally(game.me, p.id) {
                    "Ally (One-Way)"
                } else {
                    "Enemy"
                };
                if !state.is_empty() {
                    spans.push((format!("   {state}"), YELLOW, false));
                }
                lines.push(Line { kind: LineKind::Body, spans, icon: Some((RANK_PICTURE.into(), p.rank.to_string())), link: Some(format!("player:{}", p.id)), inline: Vec::new() });
            }
            lines.push(gap());
            lines.push(text_line("Click a player for details; right-click a building for its owner's menu.".into(), WHITE));
            Doc { title: "Player List".into(), lines, ..Doc::default() }
        }
    }
}

/// A picture named by the markup: a frame number, a frame label (`B4` is
/// label `B04`) or `help` (the encyclopedia picture).
fn icon_image(sprites: &mut Sprites, images: &mut Assets<Image>, ty: &str, frame: &str) -> Option<SpriteImage> {
    if let Some(file) = ty.strip_prefix("@hlp:") {
        return sprites.help_picture(images, file, frame.parse().ok()?);
    }
    if let Ok(n) = frame.parse::<usize>() {
        return sprites.get(images, ty, n, false);
    }
    if frame.eq_ignore_ascii_case("help") {
        let line = sprites.data.unit(ty)?.def.frames.iter().position(|f| f.has_flag("help"))?;
        return sprites.get(images, ty, line, false);
    }
    if ty == RANK_PICTURE {
        return sprites.rank_icon(images, frame.parse().ok()?);
    }
    // A cluster and a frame in it, counted from 0 (`B4`: the fifth `B`).
    let (letters, digits): (String, String) = frame.chars().partition(|c| c.is_alphabetic());
    if let Some(line) = digits.parse().ok().and_then(|n| sprites.cluster_line(ty, &letters, n)) {
        return sprites.get(images, ty, line, false);
    }
    sprites.by_label(images, ty, frame)
}

/// A label with a `<!"type.frame">` picture in it: the text before, the
/// picture's type and frame, and the text after.
fn picture_in(label: &str) -> Option<(String, String, String, String)> {
    let (head, rest) = label.split_once("<!\"")?;
    let (spec, tail) = rest.split_once("\">")?;
    let (ty, fr) = spec.split_once('.')?;
    Some((head.to_string(), ty.to_string(), fr.to_string(), tail.to_string()))
}

/// The picture type that markup and lines use for a Rank's picture
/// (`<!"@rank.3">`; see [`Sprites::rank_icon`]).
pub const RANK_PICTURE: &str = "@rank";

const BODY: f32 = 13.0;

/// The scale of a line's picture: encyclopedia pictures fit 140x122, a
/// Technical Help picture the text's width (and at most 200 high).
fn icon_scale(line: &Line, i: &SpriteImage, text_w: f32) -> f32 {
    if line.icon.as_ref().is_some_and(|(ty, _)| ty.starts_with("@hlp:")) {
        return (text_w / i.w as f32).min(200.0 / i.h as f32).min(1.0);
    }
    (140.0 / i.w as f32).min(122.0 / i.h as f32).min(1.0)
}

/// A line's text as the viewer draws it, measured with the original's
/// fonts where GDI is at hand ([`crate::gdifont::measure`]): its widest row
/// and its height, wrapped at `wrap` (a quote's text is 28 narrower).
fn gdi_size(l: &Line, wrap: Option<f32>) -> Option<(f32, f32)> {
    let size = match l.kind {
        LineKind::Gap => return None,
        LineKind::Heading => 15.0,
        _ => BODY,
    };
    if l.spans.iter().all(|s| s.0.trim().is_empty()) {
        return None;
    }
    let bold = l.kind == LineKind::Heading || l.spans.iter().all(|s| s.2);
    let quote = if l.kind == LineKind::Quote { 28.0 } else { 0.0 };
    let spans: Vec<(String, [u8; 4])> = l.spans.iter().map(|s| (s.0.clone(), [255; 4])).collect();
    let style = crate::gdifont::Style::from_em(crate::gump::Face::Sans, size, bold);
    let (w, h) = crate::gdifont::measure(&spans, &style, wrap.map(|w| (w - quote).max(1.0).floor() as u32))?;
    Some((w as f32 + quote, h as f32))
}

/// Width of `s` in the viewer's sans face: measured with GDI, else
/// estimated.
fn span_width(s: &str, size: f32, bold: bool) -> f32 {
    let style = crate::gdifont::Style::from_em(crate::gump::Face::Sans, size, bold);
    crate::gdifont::measure(&[(s.to_string(), [255; 4])], &style, None).map_or_else(|| text_width(s, size, bold), |(w, _)| w as f32)
}

/// A piece of a line with pictures in it, placed on its row.
enum FlowPiece {
    Text(Vec<(String, Color)>),
    /// The line's `inline` picture of this index.
    Pic(usize),
}

/// A line with pictures inside it as the viewer draws it: its words
/// wrapped at `width`, each picture flowing with them as the next word
/// (as `GraphicMarkup` places an inline `~[I...]` image).
struct Flow {
    /// (x, row, piece).
    pieces: Vec<(f32, usize, FlowPiece)>,
    /// Top and height of each row.
    rows: Vec<(f32, f32)>,
    height: f32,
}

/// The size an inline picture is drawn at: no taller than the text plus 4.
fn inline_size(img: &SpriteImage, size: f32) -> (f32, f32) {
    let s = ((size + 4.0) / img.h as f32).min(1.0);
    (img.w as f32 * s, img.h as f32 * s)
}

fn flow(spans: &[(String, Color)], pics: &[(Option<(f32, f32)>, usize)], width: f32, size: f32, bold: bool) -> Flow {
    // Words, each with the spaces after it, and the pictures between them.
    enum Tok {
        Word(Vec<(String, Color)>),
        Pic(usize),
    }
    let mut toks: Vec<Tok> = Vec::new();
    let mut word: Vec<(String, Color)> = Vec::new();
    let push_char = |word: &mut Vec<(String, Color)>, ch: char, c: Color| match word.last_mut() {
        Some(last) if last.1 == c => last.0.push(ch),
        _ => word.push((ch.to_string(), c)),
    };
    let mut at = 0;
    let mut next_pic = 0;
    let mut chars: Vec<(char, Color)> = spans.iter().flat_map(|(s, c)| s.chars().map(move |ch| (ch, *c))).collect();
    chars.push(('\0', Color::NONE));
    for (ch, c) in chars {
        while next_pic < pics.len() && pics[next_pic].1 == at {
            if !word.is_empty() {
                toks.push(Tok::Word(std::mem::take(&mut word)));
            }
            toks.push(Tok::Pic(next_pic));
            next_pic += 1;
        }
        if ch == '\0' {
            break;
        }
        let ends_word = word.last().is_some_and(|w| w.0.ends_with(' ')) && ch != ' ';
        if ends_word {
            toks.push(Tok::Word(std::mem::take(&mut word)));
        }
        push_char(&mut word, ch, c);
        at += 1;
    }
    if !word.is_empty() {
        toks.push(Tok::Word(word));
    }
    let space = (span_width("x x", size, bold) - span_width("xx", size, bold)).max(1.0);
    let font_h = crate::gdifont::measure(&[("Ag".to_string(), [255; 4])], &crate::gdifont::Style::from_em(crate::gump::Face::Sans, size, bold), None)
        .map_or(size + 3.0, |(_, h)| h as f32);
    let mut pieces: Vec<(f32, usize, FlowPiece)> = Vec::new();
    let mut row_h: Vec<f32> = vec![font_h];
    let (mut x, mut row) = (0.0f32, 0usize);
    for t in toks {
        let (shown, full, h) = match &t {
            Tok::Word(w) => {
                let text: String = w.iter().map(|s| s.0.as_str()).collect();
                let trimmed = text.trim_end();
                let shown = span_width(trimmed, size, bold);
                (shown, shown + (text.len() - trimmed.len()) as f32 * space, font_h)
            }
            Tok::Pic(i) => {
                let (w, h) = pics[*i].0.unwrap_or((0.0, 0.0));
                (w + 2.0, w + 2.0, h + 2.0)
            }
        };
        if x > 0.0 && x + shown > width {
            row += 1;
            row_h.push(font_h);
            x = 0.0;
        }
        row_h[row] = row_h[row].max(h);
        match t {
            Tok::Word(mut w) => {
                if x == 0.0 {
                    if let Some(first) = w.first_mut() {
                        first.0 = first.0.trim_start().to_string();
                    }
                }
                match pieces.last_mut() {
                    Some((_, r, FlowPiece::Text(prev))) if *r == row => prev.extend(w),
                    _ => pieces.push((x, row, FlowPiece::Text(w))),
                }
            }
            Tok::Pic(i) => pieces.push((x + 1.0, row, FlowPiece::Pic(i))),
        }
        x += full;
    }
    let mut top = 0.0;
    let rows = row_h
        .iter()
        .map(|h| {
            let r = (top, *h);
            top += h;
            r
        })
        .collect();
    Flow { pieces, rows, height: top }
}

/// A `$Menu` button's label width in the buttons' bold face: measured
/// with GDI, else estimated (a `~y` colour prefix takes no room).
fn menu_label_width(label: &str) -> f32 {
    let label = label.strip_prefix("~y").unwrap_or(label);
    let style = crate::gdifont::Style::from_em(crate::gump::Face::Sans, crate::gump::FONT0, true);
    crate::gdifont::measure(&[(label.to_string(), [255; 4])], &style, None).map_or_else(|| text_width(label, 13.0, true), |(w, _)| w as f32)
}

/// Height of a wrapped line in the viewer: measured with GDI, else
/// estimated.
fn line_height(l: &Line, width: f32, icon_h: f32) -> f32 {
    let size = match l.kind {
        LineKind::Gap => return 8.0,
        LineKind::Heading => 15.0,
        _ => BODY,
    };
    if let Some((_, h)) = gdi_size(l, Some(width)) {
        return h.max(icon_h);
    }
    let chars: f32 = l.spans.iter().map(|s| text_width(&s.0, size, s.2)).sum();
    let rows = if chars <= 0.0 { 0.0 } else { (chars / width).ceil().max(1.0) };
    (rows * (size + 3.0)).max(icon_h)
}

/// Draws the open page centred over the board.
pub fn draw(l: &mut Layout, t: &mut Tell, game: &Game, hover: Option<&Hit>, sw: f32, sh: f32) {
    let _ = game;
    draw_at(l, t, hover, BAR_W, sw - BAR_W, sw, sh, &|h| h);
}

/// Height of a row of the page's pop-up menu (the menus' rows).
const MENU_ROW: f32 = 16.0;

/// Draws the open page centred in the area from `left`, `width` wide, on
/// a screen `screen` wide (which bounds the page);
/// `wrap` turns the viewer's hits into the caller's.
#[allow(clippy::too_many_arguments)]
pub fn draw_at<H: Clone + PartialEq>(l: &mut Layout<H>, t: &mut Tell, hover: Option<&H>, left: f32, width: f32, screen: f32, sh: f32, wrap: &dyn Fn(Hit) -> H) {
    let is_hot = |h: &Hit| hover == Some(&wrap(h.clone()));
    // `$Button`s: `TextButtonGump`s like the start screen's (made with the same constructor and font), each as wide as the
    // widest label plus 12 (`fitToText`), 15 pixels apart and
    // centred under the text.
    let mut buttons: Vec<(String, Hit)> = t.doc.buttons.iter().enumerate().map(|(i, b)| (b.label.clone(), Hit::TellButton(i))).collect();
    let has_back = t.doc.buttons.iter().any(|b: &Button| b.label.eq_ignore_ascii_case("back"));
    if !t.history.is_empty() && !has_back {
        buttons.insert(0, ("Back".into(), Hit::TellBack));
    }
    if t.doc.buttons.is_empty() {
        buttons.push(("OK".into(), Hit::TellClose));
    }
    let bw = buttons.iter().map(|(label, _)| text_width(label, crate::gump::FONT0, true).ceil() + 12.0).fold(0.0, f32::max);
    let n = buttons.len() as f32;
    let row_w = n * bw + 15.0 * (n - 1.0);
    // The page's fit (`TellGump` layout, `tell` asking
    // for no width or height): the text starts as wide as the
    // button row, and text no wider keeps that. Wider text
    // grows 20 pixels at a time until it is no taller than half its width;
    // should its height not change for over 50 pixels, the text goes back
    // to where it last did, the page keeping the width reached. The screen
    // less 80 bounds it, and a page beyond 640 by 480 is at
    // most 600 wide, its text half as tall and scrolled. The
    // page is the text's width plus 40.
    let pics: Vec<Option<SpriteImage>> = t.doc.lines.iter().map(|line| line.icon.as_ref().and_then(|(ty, fr)| icon_image(l.sprites, l.images, ty, fr))).collect();
    // Pictures inside lines, and the lines laid out around them.
    let inline_pics: Vec<Vec<Option<SpriteImage>>> =
        t.doc.lines.iter().map(|line| line.inline.iter().map(|(ty, fr, _)| icon_image(l.sprites, l.images, ty, fr)).collect()).collect();
    let line_flow = |line: &Line, imgs: &[Option<SpriteImage>], w: f32| -> Option<Flow> {
        if line.inline.is_empty() || line.kind == LineKind::Gap {
            return None;
        }
        let size = if line.kind == LineKind::Heading { 15.0 } else { BODY };
        let bold = line.kind == LineKind::Heading || line.spans.iter().all(|s| s.2);
        let spans: Vec<(String, Color)> = line.spans.iter().map(|(s, c, _)| (s.clone(), *c)).collect();
        let pics: Vec<(Option<(f32, f32)>, usize)> = line.inline.iter().zip(imgs).map(|((_, _, at), i)| (i.as_ref().map(|i| inline_size(i, size)), *at)).collect();
        Some(flow(&spans, &pics, w, size, bold))
    };
    let measure = |text_w: f32| -> Vec<(f32, Option<SpriteImage>, f32)> {
        t.doc
            .lines
            .iter()
            .zip(&pics)
            .enumerate()
            .map(|(k, (line, img))| {
                let (iw, ih) = match img {
                    Some(i) => {
                        let s = icon_scale(line, i, text_w);
                        (i.w as f32 * s, i.h as f32 * s)
                    }
                    None => (0.0, 0.0),
                };
                let has_text = line.spans.iter().any(|s| !s.0.trim().is_empty());
                let indent = if has_text && iw > 0.0 { iw + 6.0 } else { 0.0 };
                let h = match line_flow(line, &inline_pics[k], text_w - indent) {
                    Some(f) => f.height.max(ih + 2.0),
                    None => line_height(line, text_w - indent, ih + 2.0),
                };
                (h, img.clone(), indent)
            })
            .collect()
    };
    let total_at = |text_w: f32| measure(text_w).iter().map(|m| m.0).sum::<f32>();
    // Laid out unbounded, the text's widest line.
    let natural = t
        .doc
        .lines
        .iter()
        .zip(measure(10_000.0))
        .map(|(line, (_, img, indent))| {
            let size = if line.kind == LineKind::Heading { 15.0 } else { BODY };
            let quote = if line.kind == LineKind::Quote { 28.0 } else { 0.0 };
            let chars: f32 = gdi_size(line, None).map_or_else(|| line.spans.iter().map(|s| text_width(&s.0, size, s.2)).sum(), |(w, _)| w - quote)
                + line.inline.iter().filter_map(|(ty, fr, _)| icon_image(l.sprites, l.images, ty, fr)).map(|i| inline_size(&i, size).0 + 2.0).sum::<f32>();
            let pic = img.map_or(0.0, |i| i.w as f32 * icon_scale(line, &i, 10_000.0));
            if chars > 0.0 { indent + chars + quote } else { pic }
        })
        .fold(0.0, f32::max);
    // The pop-up menu of `$Menu` entries: its widest label plus 40, at
    // least 120 (the menus' width), and a row each plus 8.
    let menu_w = t.doc.menu.iter().map(|m| menu_label_width(&picture_in(&m.label).map_or(m.label.clone(), |(h, _, _, t)| format!("{h}    {t}"))) + 40.0).fold(120.0, f32::max).ceil();
    let menu_mh = t.doc.menu.len() as f32 * MENU_ROW + 8.0;
    let mut w = row_w;
    let mut text_w = natural;
    let mut fit = None;
    if natural > w {
        let (mut last_h, mut last_w) = (0.0, 0.0);
        loop {
            text_w = w;
            let h = total_at(w);
            if screen - 40.0 < w + 40.0 {
                text_w = screen - 80.0;
                break;
            }
            if h != last_h {
                (last_h, last_w) = (h, w.trunc());
            }
            if w - last_w > 50.0 {
                text_w = last_w;
                break;
            }
            w += 20.0;
            if h * 4.0 <= text_w * 2.0 {
                break;
            }
        }
        if w + 40.0 > 640.0 || total_at(text_w) + 65.0 > 480.0 {
            w = w.min(600.0);
            text_w = w;
            fit = Some(w * 0.5);
        }
    }
    // The page widens to the menu plus 40.
    let pw = if t.doc.menu.is_empty() { w + 40.0 } else { (w + 40.0).max((menu_w + 40.0).min(screen - 40.0)) };
    let x = left + (width - pw) / 2.0;
    let measured = measure(text_w);
    let total: f32 = measured.iter().map(|m| m.0).sum();
    let title_h = if t.doc.title.is_empty() { 8.0 } else { 34.0 };
    // The button row sits 10 pixels under the text, 19 tall, with 16
    // pixels of the page below it (`TellGump` layout: the page
    // is the text's height plus 65, the text at 20, the buttons at its
    // height plus 30).
    let buttons_h = 29.0;
    // The page grows by the menu and 10.
    let menu_h = if t.doc.menu.is_empty() { 0.0 } else { menu_mh + 10.0 };
    let max_text = sh - 60.0 - title_h - buttons_h - menu_h - 16.0;
    let text_h = fit.unwrap_or(total).min(max_text).max(20.0);
    let ph = title_h + text_h + menu_h + buttons_h + 16.0;
    // Centred on the screen, or for the battle's pages in the board's
    // view (on the back buffer when the page has a parent
    // gump, else in the view's rectangle).
    let y = ((sh - ph) / 2.0).max(20.0);

    // Scrolling: the first line such that the rest fits.
    let mut rest = total;
    let mut max_scroll = 0;
    for (i, m) in measured.iter().enumerate() {
        if rest <= text_h + 0.5 {
            max_scroll = i;
            break;
        }
        rest -= m.0;
        max_scroll = i + 1;
    }
    t.max_scroll = max_scroll.min(measured.len().saturating_sub(1));
    t.scroll = t.scroll.min(t.max_scroll);

    l.panel(x, y, pw, ph);
    l.hit(x, y, pw, ph, wrap(Hit::Absorb));
    if !t.doc.title.is_empty() {
        l.text(t.doc.title.clone(), x + 20.0, y + 10.0, pw - 40.0, 22.0, 18.0, true, WHITE, Align::Center);
    }
    let ty0 = y + title_h;
    t.area = Rect::new(x, ty0, x + pw, ty0 + text_h);
    let mut ly = ty0;
    for (line, (h, img, indent)) in t.doc.lines.iter().zip(measured.iter()).skip(t.scroll) {
        if ly + h > ty0 + text_h + 0.5 {
            break;
        }
        // The text centred across the page.
        let lx = x + ((pw - text_w) / 2.0).floor();
        if let Some(i) = img {
            let s = icon_scale(line, i, text_w);
            let (iw, ih) = (i.w as f32 * s, i.h as f32 * s);
            let ix = if *indent > 0.0 { lx } else { x + (pw - iw) / 2.0 };
            l.image(i, ix, ly + 1.0, iw, ih, 1.0);
        }
        if line.kind != LineKind::Gap && !line.spans.is_empty() {
            let size = if line.kind == LineKind::Heading { 15.0 } else { BODY };
            let quote = line.kind == LineKind::Quote;
            let tx = lx + indent + if quote { 14.0 } else { 0.0 };
            let tw = text_w - indent - if quote { 28.0 } else { 0.0 };
            let link = line.link.clone().map(Hit::TellLink);
            let hot = link.as_ref().is_some_and(is_hot);
            if hot {
                l.fill(x + 12.0, ly, pw - 24.0, *h, Color::srgba(1.0, 1.0, 1.0, 0.12));
            }
            let spans: Vec<(String, Color)> =
                line.spans.iter().map(|(s, c, _)| (s.clone(), if quote && *c == markup::TEXT { GOLD } else { *c })).collect();
            let bold = line.kind == LineKind::Heading || line.spans.iter().all(|s| s.2);
            let imgs: Vec<Option<SpriteImage>> = line.inline.iter().map(|(ty, fr, _)| icon_image(l.sprites, l.images, ty, fr)).collect();
            match line_flow(line, &imgs, tw) {
                Some(f) => {
                    for (px, row, piece) in f.pieces {
                        let (top, rh) = f.rows[row];
                        match piece {
                            FlowPiece::Text(spans) => {
                                let text: String = spans.iter().map(|s| s.0.as_str()).collect();
                                let pw = span_width(text.trim_end(), size, bold) + 4.0;
                                l.els.push(El::Text { spans, x: tx + px, y: ly + top, w: pw, h: rh, size, bold, align: Align::Left, icon: None, shadow: crate::gump::SHADOW, face: crate::gump::Face::Sans });
                            }
                            FlowPiece::Pic(i) => {
                                if let Some(img) = &imgs[i] {
                                    let (iw, ih) = inline_size(img, size);
                                    l.image(img, tx + px, ly + top + ((rh - ih) / 2.0).floor(), iw, ih, 1.0);
                                }
                            }
                        }
                    }
                }
                None => l.els.push(El::Text { spans, x: tx, y: ly, w: tw, h: *h, size, bold, align: Align::Left, icon: None, shadow: crate::gump::SHADOW, face: crate::gump::Face::Sans }),
            }
            if let Some(link) = link {
                l.hit(x + 12.0, ly, pw - 24.0, *h, wrap(link));
            }
        }
        ly += h;
    }
    if t.max_scroll > 0 {
        let more = if t.scroll < t.max_scroll { "more below - scroll with the wheel" } else { "top: scroll up" };
        l.text(more, x + 20.0, ty0 + text_h, pw - 40.0, 12.0, 10.0, false, Color::srgba(1.0, 1.0, 1.0, 0.6), Align::Right);
    }

    // `$Menu` and `$Checked` entries: one pop-up menu (`menuPop`), centred under the text and 10 pixels below it, at
    // least 20 from the page's left edge; checked entries with a check
    // mark, a `~y` label (the Sacrifice menu's theme headings) yellow.
    if !t.doc.menu.is_empty() {
        let mx = (x + ((pw * 0.5).trunc() - (menu_w * 0.5).trunc()).max(20.0)).floor();
        let my = (ty0 + text_h + 10.0).floor();
        l.fill(mx - 1.0, my - 1.0, menu_w + 2.0, menu_mh + 2.0, Color::srgba(0.0, 0.0, 0.0, 0.8));
        if let Some(m) = l.gump("A00") {
            l.tiled(&m, mx, my, menu_w, menu_mh);
        }
        for (i, m) in t.doc.menu.iter().enumerate() {
            let iy = my + 4.0 + i as f32 * MENU_ROW;
            // A guide titled "---" (`guide1sep`, `addSeparator`) is a rule.
            if !m.label.is_empty() && m.label.chars().all(|c| c == '-') {
                l.fill(mx + 8.0, iy + MENU_ROW / 2.0, menu_w - 16.0, 1.0, crate::gump::BUTTON_OUTLINE);
                continue;
            }
            let hit = Hit::TellMenu(i);
            if m.enabled && is_hot(&hit) {
                l.fill(mx + 2.0, iy, menu_w - 4.0, MENU_ROW, Color::srgba(0.0, 0.0, 0.0, 0.3));
            }
            if let Some(on) = m.checked {
                crate::gump::check_mark(l, mx + 5.0, iy + 2.0, on);
            }
            let (label, color) = match m.label.strip_prefix("~y") {
                Some(rest) => (rest.to_string(), crate::gump::YELLOW),
                None => (m.label.clone(), if m.enabled { WHITE } else { Color::srgb(0.6, 0.6, 0.6) }),
            };
            let tx = mx + 20.0;
            match picture_in(&label) {
                // A picture in the label, as `~[I...]` draws one inline.
                Some((head, ty, fr, tail)) => {
                    if let Some(img) = icon_image(l.sprites, l.images, &ty, &fr) {
                        let s = (12.0 / img.h as f32).min(1.0);
                        let (iw, ih) = (img.w as f32 * s, img.h as f32 * s);
                        let size = crate::gump::FONT0;
                        let total = text_width(&head, size, true) + iw + 4.0 + text_width(&tail, size, true);
                        l.els.push(El::Inline { head: vec![(head, color)], icon: (img.handle.clone(), iw, ih), tail: vec![(tail, color)], x: tx, y: iy, w: total + 2.0, h: MENU_ROW, size, bold: true });
                    }
                }
                None => l.spans(vec![(label, color)], tx, iy, menu_w - 24.0, MENU_ROW, 13.0, true),
            }
            if m.enabled {
                l.hit(mx, iy, menu_w, MENU_ROW, wrap(hit));
            }
        }
    }

    let by = (y + ph - 16.0 - 19.0).floor();
    let mut bx = (x + (pw - row_w) / 2.0).floor();
    for (label, hit) in buttons {
        text_button(l, &label, bx, by, bw, 19.0, is_hot(&hit), true);
        l.hit(bx, by, bw, 19.0, wrap(hit));
        bx += bw + 15.0;
    }
}

/// The chat strip under the battle board.
///
/// Retail `UberGump` lays out its gumps with
/// `WhammyBarGump`s, draggable marble bars that size the gumps beside them
/// (named in the demo's symbols). One vertical bar
/// sits at x = 80, 5 pixels wide, between the left column and the board. A
/// horizontal bar starts 5 pixels later, runs to the right edge of the
/// screen and sits 96 pixels above the bottom. The Chat Window
/// fills the space under it: 91 pixels tall, from x = 85 to the right edge.
/// The bar can be dragged up or down, between 25 pixels from the top and
/// 25 from the bottom.
///
/// The window starts hidden: starting a battle sends `ToggleBottomGump` 0,
/// which parks the bar at the bottom of the screen. Enter and
/// every incoming line send `ToggleBottomGump` 1, which brings
/// the window back at its last height. F3 and "Hide/Show chat" send 2,
/// which toggles it. Hiding it also ends typing.
///
/// Inside (ChatGump `pop`), a panel in `colorChatOut`
/// fills the window. On it, a `StyledTextGump` shows the scroll-back in
/// `colorChatOutText`, with a 9-pixel `ScrollGump` at its right edge: a tan
/// track, square arrow buttons and a marble thumb. While typing, the
/// `CommandLineGump` input line takes the bottom row, in `colorChatIn` with
/// `colorChatInText`. The colours come from `paletteFindNearestColor` calls.
pub(crate) const CHAT_STRIP: f32 = 91.0;
pub(crate) const WHAMMY: f32 = 5.0;
pub(crate) const CHAT_SCROLL_W: f32 = 9.0;
/// One line of font slot 5: its 14-pixel cell.
pub(crate) const CHAT_ROW: f32 = 14.0;
/// Font slot 5 (`initFonts`): Arial with a 14-pixel
/// cell height, which is a 12.5-pixel em (Arial's cell is 2288/2048 em).
const CHAT_FONT: f32 = 12.5;
const CHAT_INPUT_H: f32 = CHAT_ROW;
const CHAT_OUT: Color = Color::srgb(84.0 / 255.0, 80.0 / 255.0, 81.0 / 255.0);
const CHAT_OUT_TEXT: Color = Color::srgb(206.0 / 255.0, 193.0 / 255.0, 178.0 / 255.0);
const CHAT_IN: Color = Color::srgb(114.0 / 255.0, 106.0 / 255.0, 103.0 / 255.0);
const CHAT_IN_TEXT: Color = Color::srgb(250.0 / 255.0, 248.0 / 255.0, 238.0 / 255.0);
const TAN: Color = Color::srgb(181.0 / 255.0, 140.0 / 255.0, 111.0 / 255.0);

fn display_name(game: &Game, p: PlayerId) -> (String, Color) {
    match game.world.player(p) {
        Some(pl) => (pl.name.clone(), player_color(&pl.color)),
        None => ("?".into(), WHITE),
    }
}

/// The spans of a chat line: `Name: text`, or `<<Name>> text` in private.
fn chat_spans(game: &Game, c: &crate::session::ChatLine, text: Color) -> Vec<(String, Color)> {
    let (name, color) = display_name(game, c.from);
    let mut v = Vec::new();
    if c.private && c.from == game.me {
        let to = game.world.players.iter().find(|p| c.to == bit(p.id)).map(|p| p.name.clone()).unwrap_or_default();
        v.push((format!("{name} <<{to}>> "), color));
    } else if c.private {
        v.push((format!("<<{name}>> "), color));
    } else {
        v.push((format!("{name}: "), color));
    }
    v.push((c.text.clone(), text));
    v
}

/// A marble `PanelGump` with bevelled edges (`drawPanelRect`): the texture, with a 2-pixel edge through the light lookaside
/// on the left (or top) and one through the dark lookaside on the right (or
/// bottom). The vertical bar's flags are 0x3400000 (texture, left and right
/// edges), the horizontal one's 0x2A00000 (texture, top and bottom).
/// `sides` bevels the left and right edges, `ends` the top and bottom.
#[allow(clippy::too_many_arguments)]
pub(crate) fn marble<H>(l: &mut Layout<H>, x: f32, y: f32, w: f32, h: f32, frame: &str, sides: bool, ends: bool) {
    match l.gump(frame) {
        Some(m) => l.tiled(&m, x, y, w, h),
        None => l.fill(x, y, w, h, Color::srgb(0.55, 0.5, 0.43)),
    }
    let (ew, eh) = (2.0_f32.min(w), 2.0_f32.min(h));
    let mut edges = Vec::new();
    if sides {
        edges.extend([(true, x, y, ew, h), (false, x + w - ew, y, ew, h)]);
    }
    if ends {
        edges.extend([(true, x, y, w, eh), (false, x, y + h - eh, w, eh)]);
    }
    for (light, ex, ey, ew, eh) in edges {
        match l.gump_shaded(frame, light) {
            Some(m) => l.tiled(&m, ex, ey, ew, eh),
            None => l.fill(ex, ey, ew, eh, if light { Color::srgba(1.0, 1.0, 1.0, 0.4) } else { Color::srgba(0.0, 0.0, 0.0, 0.4) }),
        }
    }
}

/// A `WhammyBarGump`: bevelled across its length.
pub(crate) fn whammy_bar(l: &mut Layout, x: f32, y: f32, w: f32, h: f32, frame: &str, vertical: bool) {
    marble(l, x, y, w, h, frame, vertical, !vertical);
}

/// A square `ArrowGump`: a tan button with a black arrow.
fn scroll_arrow(l: &mut Layout, x: f32, y: f32, up: bool, hit: Hit) {
    let s = CHAT_SCROLL_W;
    l.fill(x, y, s, s, TAN);
    l.fill(x, y, s, 1.0, Color::srgba(1.0, 1.0, 1.0, 0.4));
    l.fill(x, y + s - 1.0, s, 1.0, Color::srgba(0.0, 0.0, 0.0, 0.5));
    for r in 0..3 {
        let half = if up { r } else { 2 - r } as f32;
        l.fill(x + 4.0 - half, y + 3.0 + r as f32, half * 2.0 + 1.0, 1.0, Color::BLACK);
    }
    l.hit(x, y, s, s, hit);
}

/// How many rows the chat scroll-back holds at width `w`.
fn chat_rows(game: &Game, w: f32) -> usize {
    let per_row = (w - 24.0) / (CHAT_FONT * 0.52);
    game.chat.iter().map(|c| (chat_spans(game, c, WHITE).iter().map(|s| s.0.chars().count()).sum::<usize>() as f32 / per_row).ceil().max(1.0) as usize).sum()
}

/// The Chat Window strip and the bar above it (`gumps.chat_shown`), and
/// the vertical bar beside the left column.
pub fn chat_window(l: &mut Layout, game: &Game, gumps: &Gumps, now: f64, sw: f32, sh: f32) {
    whammy_bar(l, BAR_W, 0.0, WHAMMY, sh, "A01", true);
    l.hit(BAR_W, 0.0, WHAMMY, sh, Hit::Absorb);
    if !gumps.chat_shown {
        return;
    }
    let x = BAR_W + WHAMMY;
    let w = sw - x;
    let h = gumps.chat_h;
    let top = sh - h;
    whammy_bar(l, x, top - WHAMMY, w, WHAMMY, "A00", false);
    l.hit(x, top - WHAMMY, w, WHAMMY, Hit::ChatBar);
    l.fill(x, top, w, h, CHAT_OUT);
    l.hit(x, top, w, h, Hit::Chat);
    let text_h = if gumps.chat { h - CHAT_INPUT_H } else { h };
    if gumps.chat {
        l.fill(x, sh - CHAT_INPUT_H, w, CHAT_INPUT_H, CHAT_IN);
        chat_input(l, gumps, now, x + 5.0, sh - CHAT_INPUT_H, w - 10.0, CHAT_IN_TEXT);
    }
    let tw = w - CHAT_SCROLL_W;
    chat_lines(l, game, x + 1.0, top + text_h - 1.0, tw - 2.0, text_h - 2.0, true, gumps.chat_scroll, CHAT_OUT_TEXT);

    // The scroll bar: arrows at both ends, the thumb between them.
    let sx = sw - CHAT_SCROLL_W;
    l.fill(sx, top, CHAT_SCROLL_W, text_h, TAN);
    if text_h >= CHAT_SCROLL_W * 3.0 {
        scroll_arrow(l, sx, top, true, Hit::ChatUp);
        scroll_arrow(l, sx, top + text_h - CHAT_SCROLL_W, false, Hit::ChatDown);
        let track = text_h - 2.0 * CHAT_SCROLL_W;
        let rows = chat_rows(game, tw).max(1) as f32;
        let shown = ((text_h - 2.0) / CHAT_ROW).floor().max(1.0);
        let len = (track * (shown / rows).min(1.0)).max(CHAT_SCROLL_W).min(track);
        let back = (gumps.chat_scroll as f32 / game.chat.len().max(1) as f32).min(1.0);
        let ty = top + CHAT_SCROLL_W + (track - len) * (1.0 - back);
        // ThumbGump: a marble panel (flags 0x3EC0000) bevelled on all sides.
        marble(l, sx, ty, CHAT_SCROLL_W, len, "A01", true, true);
    }
}

/// The line being typed, with a blinking caret.
pub fn chat_input(l: &mut Layout, gumps: &Gumps, now: f64, x: f32, y: f32, w: f32, color: Color) {
    let caret = if (now * 2.0) as i64 % 2 == 0 { "_" } else { " " };
    let max_chars = (w / (CHAT_FONT * 0.5)) as usize;
    let shown: String = {
        let s: Vec<char> = gumps.chat_input.chars().collect();
        s[s.len().saturating_sub(max_chars.saturating_sub(1))..].iter().collect()
    };
    l.plain_spans(vec![(format!("{shown}{caret}"), color)], x, y, w, CHAT_ROW, CHAT_FONT, false);
}

/// Chat messages, newest at the bottom (ending at `bottom`), wrapped to
/// `w` and as many as fit in `h`, leaving out the newest `skip`.
#[allow(clippy::too_many_arguments)]
pub fn chat_lines(l: &mut Layout, game: &Game, x: f32, bottom: f32, w: f32, h: f32, rank_icons: bool, skip: usize, text: Color) {
    let room = (h / CHAT_ROW) as usize;
    let per_row = (w - 24.0) / (CHAT_FONT * 0.52);
    let mut rows: Vec<(usize, f32)> = Vec::new();
    let mut used = 0usize;
    for (i, c) in game.chat.iter().enumerate().rev().skip(skip) {
        let len = chat_spans(game, c, text).iter().map(|s| s.0.chars().count()).sum::<usize>() as f32;
        let n = (len / per_row).ceil().max(1.0) as usize;
        if used + n > room {
            break;
        }
        used += n;
        rows.push((i, n as f32));
    }
    // Each line starts with its sender's Rank (`MakeRankChat`, puts it in the chat's text format).
    let mut ry = bottom - used as f32 * CHAT_ROW;
    for (i, n) in rows.into_iter().rev() {
        let c = &game.chat[i];
        let rank = game.world.player(c.from).map(|p| p.rank).filter(|_| rank_icons).and_then(|r| l.sprites.rank_icon(l.images, r));
        let mut tx = x + 4.0;
        if let Some(r) = &rank {
            let s = (10.0 / r.h as f32).min(1.0);
            l.image(r, x + 4.0, ry + 1.5, r.w as f32 * s, r.h as f32 * s, 1.0);
            tx += r.w as f32 * s + 3.0;
        }
        l.plain_spans(chat_spans(game, c, text), tx, ry, w - (tx - x) - 3.0, n * CHAT_ROW, CHAT_FONT, false);
        ry += n * CHAT_ROW;
    }
}

/// Typing into the Chat Window.
pub fn chat_keys<'a>(gumps: &mut Gumps, game: &mut Game, events: impl Iterator<Item = &'a KeyboardInput>, now: f64) {
    for ev in events {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match &ev.logical_key {
            Key::Enter => send(gumps, game, now),
            Key::Escape => gumps.chat = false,
            Key::Backspace => {
                gumps.chat_input.pop();
            }
            Key::Tab => complete(gumps, game),
            Key::F1 | Key::F2 | Key::F3 | Key::F4 | Key::F5 | Key::F6 | Key::F7 | Key::F8 | Key::F9 => {}
            _ => {
                if let Some(t) = &ev.text {
                    for ch in t.chars().filter(|c| !c.is_control()) {
                        if gumps.chat_input.chars().count() < MAX_CHAT {
                            gumps.chat_input.push(ch);
                        }
                    }
                }
            }
        }
    }
}

/// Recipients of a message from its `name:` prefix (0 is everybody).
pub fn recipients(game: &Game, input: &str) -> (u32, String) {
    let w = &game.world;
    if let Some((head, rest)) = input.split_once(':') {
        let head = head.trim();
        let mut mask = 0u32;
        let mut matched = !head.is_empty();
        for name in head.split(',').map(str::trim) {
            if name.eq_ignore_ascii_case("battle") || name.eq_ignore_ascii_case("all") {
                return (0, rest.trim().to_string());
            } else if name.eq_ignore_ascii_case("allies") {
                for p in &w.players {
                    if p.id != game.me && w.counts_as_ally(game.me, p.id) {
                        mask |= bit(p.id);
                    }
                }
            } else if let Some(p) = w.players.iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
                mask |= bit(p.id);
            } else {
                matched = false;
            }
        }
        if matched && mask != 0 {
            return (mask, rest.trim().to_string());
        }
    }
    (0, input.trim().to_string())
}

fn send(gumps: &mut Gumps, game: &mut Game, now: f64) {
    let input = std::mem::take(&mut gumps.chat_input);
    let (to, text) = if gumps.tabs {
        // The bottom tab panel's selected list chooses the recipients.
        match crate::gump::list_recipients(gumps, game, &input) {
            Some(r) => r,
            None => {
                let list = crate::gump::chat_prompt(gumps);
                game.say(now, format!("Nobody on {}- type names and a colon first", list.trim_end_matches(": ")));
                return;
            }
        }
    } else {
        recipients(game, &input)
    };
    if !text.is_empty() {
        game.issue(CommandKind::Chat { to, text });
    }
}

/// Tab: completes the player name being typed.
fn complete(gumps: &mut Gumps, game: &Game) {
    let input = &gumps.chat_input;
    let start = input.rfind([' ', ',']).map(|i| i + 1).unwrap_or(0);
    let word = &input[start..];
    if word.is_empty() {
        return;
    }
    let lw = word.to_lowercase();
    if let Some(p) = game.world.players.iter().find(|p| p.name.to_lowercase().starts_with(&lw)) {
        let name = p.name.clone();
        gumps.chat_input.truncate(start);
        gumps.chat_input.push_str(&name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// The Sacrifice menu of a player who knows the basics, on a level 1
    /// Altar at home: the level 1 units under their themes, the Upgrade,
    /// and the Storm Power.
    #[test]
    fn the_sacrifice_menu() {
        let mut setup = ns_sim::MatchSetup::skirmish(5, 1, 1);
        setup.players[0].know(&crate::profile::Profile::new("Ken").knowledge);
        let mut game = Game::new(&setup, Arc::new(ns_sim::Rules::builtin()), 1, crate::session::Net::Local);
        let w = &mut game.world;
        let home = w.player(1).unwrap().home_island;
        let (x, y, iw, ih) = { let i = &w.islands[home as usize]; (i.x, i.y, i.w, i.h) };
        let (fx, fy) = { let r = w.rules.get("altar").unwrap(); (r.foot_x, r.foot_y) };
        let on_home = |w: &ns_sim::World, ax: i32, ay: i32| (ay..ay + fy).all(|cy| (ax..ax + fx).all(|cx| w.cell(cx, cy).is_some_and(|c| c.ground == ns_sim::Ground::Island(home))));
        let spots: Vec<(i32, i32)> = (0..ih).flat_map(|dy| (0..iw).map(move |dx| (x + dx, y + dy))).filter(|&(ax, ay)| on_home(w, ax, ay)).collect();
        let altar = spots.into_iter().find_map(|(ax, ay)| w.spawn("altar", Some(1), ax, ay)).unwrap();
        w.players[0].rewards = 1;
        w.players[0].gift_altar = Some(altar);
        let menu = techlist(&game);
        assert!(menu.starts_with("$Checked=~yWind,DoNothing,,0,0\n"), "{menu}");
        assert!(menu.contains("$Checked=~yRain,DoNothing,,0,0\n$Checked="), "{menu}");
        assert!(menu.contains("(Level 1),Reward,rainBattery,0,1\n"), "{menu}");
        assert!(menu.contains("$Checked=~ySun,DoNothing,,0,0\n"), "{menu}");
        assert_eq!(menu.matches("$Menu=---,DoNothing,\n").count(), 4, "{menu}");
        assert!(!menu.contains("(Level 2)") && !menu.contains("(Level 3)"), "only the Altar's own level: {menu}");
        assert!(menu.contains("$Checked=Upgrade Altar to Level 2,Reward,+altar,0,1\n"), "{menu}");
        assert!(menu.ends_with("$Menu=Get 5&#44;000 <!\"fortGump.3\">,RequestStormpower,\n"), "{menu}");
        let doc = crate::markup::parse(&menu, &|_| false, &Vec::new);
        assert_eq!(doc.menu.last().map(|m| m.label.as_str()), Some("Get 5,000 <!\"fortGump.3\">"));
    }
}
