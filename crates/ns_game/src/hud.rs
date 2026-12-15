//! Player input and the heads-up display.

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowMode};
use ns_sim::{CommandKind, Kind, UnitRules, UNIT};

use crate::session::Game;
use crate::sprites::{Sprites, CELL_H, CELL_W};

#[derive(Debug, Clone, PartialEq)]
pub enum Tool {
    /// The plain pointer.
    None,
    /// Laying the bridge piece in this bar slot.
    Bridge(usize),
    /// Dropping a produced item from the bar.
    Drop(String),
    Sell,
    /// A walker (the priest, a transport) picked up: the next click sends
    /// it there ("Left-click on your Priest and then left-click on the
    /// Geyser").
    Move(ns_sim::world::EntityId),
    /// Choosing where the Priest raises a Temple or an Altar.
    Raise(String),
}

/// A balloon (Aerial Transport) whose picture is under the board pixel
/// `at` (Bevy world coordinates), of `owner` if given. A balloon stands on
/// no cell, and its picture hangs well up and left of the corner of its
/// footprint, so it is found by what is drawn; the frontmost wins.
fn balloon_at(game: &Game, sprites: &Sprites, at: Option<Vec2>, owner: Option<ns_sim::PlayerId>) -> Option<ns_sim::world::EntityId> {
    let w = &game.world;
    let p = at.map(|a| Vec2::new(a.x, -a.y))?;
    w.entities
        .values()
        .filter(|e| e.held_by.is_none() && owner.is_none_or(|o| e.owner == Some(o)) && w.rules.get(&e.type_name).is_some_and(|r| r.flies && r.walker))
        .filter(|e| {
            let Some((x0, y0, fw, fh)) = sprites.type_frames(&e.type_name).and_then(|t| sprites.frame_rect(&e.type_name, t.default)) else { return false };
            let a = crate::view::unit_anchor(sprites, e);
            let (l, t) = (a.x + x0 as f32, a.y + y0 as f32);
            (l..l + fw as f32).contains(&p.x) && (t..t + fh as f32).contains(&p.y)
        })
        .max_by_key(|e| (e.y + e.foot_y, e.id))
        .map(|e| e.id)
}

/// The local player's mover under the cursor: a balloon by its picture,
/// else a walker on or just below a cell (its figure stands up out of its
/// cell).
pub fn walker_at(game: &Game, sprites: &Sprites, at: Option<Vec2>, x: i32, y: i32) -> Option<ns_sim::world::EntityId> {
    if let Some(id) = balloon_at(game, sprites, at, Some(game.me)) {
        return Some(id);
    }
    let w = &game.world;
    [(x, y), (x, y + 1)].iter().find_map(|&(cx, cy)| {
        w.entities
            .values()
            .find(|e| e.x == cx && e.y == cy && e.owner == Some(game.me) && e.held_by.is_none() && w.rules.get(&e.type_name).is_some_and(|r| r.walker))
            .map(|e| e.id)
    })
}

/// A unit type's sound (`pickupSound`, `moveSound`).
fn unit_sound(game: &Game, sprites: &Sprites, id: ns_sim::world::EntityId, key: &str) -> Option<String> {
    let e = game.world.entities.get(&id)?;
    sprites.data.unit(&e.type_name)?.def.string(key).map(String::from)
}

#[derive(Resource)]
pub struct Ui {
    pub tool: Tool,
    pub rotation: u8,
    pub hover: Option<(i32, i32)>,
    /// The board point under the cursor.
    pub hover_at: Option<Vec2>,
    /// A board point standing in for the cursor (`--autotest`).
    pub pin: Option<Vec2>,
    /// The building last left-clicked: its range is shown (a weapon's
    /// reach, a Temple's or Generator's Energy).
    pub selected: Option<ns_sim::world::EntityId>,
}

impl Default for Ui {
    fn default() -> Self {
        Self { tool: Tool::None, rotation: 0, hover: None, hover_at: None, pin: None, selected: None }
    }
}

#[derive(Component)]
pub struct HudText;
#[derive(Component)]
pub struct Ghost;
#[derive(Component)]
pub struct MainCamera;

/// Buildable types for the local player, cheapest first.
pub fn palette(game: &Game) -> Vec<UnitRules> {
    let w = &game.world;
    let p = w.player(game.me);
    let mut v: Vec<UnitRules> = w
        .rules
        .buildable()
        .filter(|r| p.is_none_or(|p| p.tech.is_empty() || p.tech.iter().any(|t| t.eq_ignore_ascii_case(&r.name))))
        .cloned()
        .collect();
    v.sort_by_key(|r| (r.kind != ns_sim::Kind::Battery, r.cost, r.name.clone()));
    v
}

/// The developer overlay (F1); the player-facing interface is [`crate::gump`].
pub fn setup_hud(mut commands: Commands) {
    commands.spawn((
        Text::new(""),
        TextFont { font_size: FontSize::Px(13.0), ..default() },
        TextColor(Color::WHITE),
        Node { position_type: PositionType::Absolute, top: px(40), right: px(8), ..default() },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.1, 0.6)),
        Visibility::Hidden,
        GlobalZIndex(20),
        HudText,
    ));
}

pub fn focus_camera(game: Res<Game>, mut cam: Query<&mut Transform, With<MainCamera>>) {
    let w = &game.world;
    let Some(p) = w.player(game.me) else { return };
    let Some(isl) = w.islands.get(p.home_island as usize) else { return };
    if let Ok(mut t) = cam.single_mut() {
        // Centre the home island in the board area right of the combat gump.
        t.scale = Vec3::splat(0.5);
        t.translation.x = (isl.x as f32 + isl.w as f32 / 2.0) * CELL_W - crate::gump::BAR_W / 2.0 * 2.0 * t.scale.x;
        t.translation.y = -(isl.y as f32 + isl.h as f32 / 2.0) * CELL_H;
    }
}

/// Board input: camera, tools and clicks that the gumps did not take.
#[allow(clippy::too_many_arguments)]
pub fn input(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut cam: Query<(&Camera, &GlobalTransform, &mut Transform), With<MainCamera>>,
    mut game: ResMut<Game>,
    mut ui: ResMut<Ui>,
    mut gumps: ResMut<crate::gump::Gumps>,
    time: Res<Time>,
    mut commands: Commands,
    settings: Res<crate::Settings>,
    sprites: Res<Sprites>,
) {
    let Ok((camera, gt, mut ct)) = cam.single_mut() else { return };
    let dt = time.delta_secs();
    let pan = 400.0 * ct.scale.x * dt;
    // While the Chat Window is shown the keyboard types into it.
    let typing = gumps.chat;
    if !typing {
        if keys.pressed(KeyCode::ArrowLeft) {
            ct.translation.x -= pan;
        }
        if keys.pressed(KeyCode::ArrowRight) {
            ct.translation.x += pan;
        }
        if keys.pressed(KeyCode::ArrowUp) {
            ct.translation.y += pan;
        }
        if keys.pressed(KeyCode::ArrowDown) {
            ct.translation.y -= pan;
        }
    }
    // "Hold down the ALT key or the middle mouse button to scroll in the
    // direction of the cursor"; in full screen the screen edges scroll too.
    if let Ok(win) = window.single() {
        if let Some(c) = win.cursor_position() {
            let size = Vec2::new(win.width(), win.height());
            let alt = !typing && keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
            let mut dir = Vec2::ZERO;
            if alt || buttons.pressed(MouseButton::Middle) {
                dir = (c - size / 2.0) / (size / 2.0);
            } else if settings.prefs.edge_scroll && win.mode != WindowMode::Windowed {
                let e = 3.0;
                dir.x = if c.x < e { -1.0 } else if c.x > size.x - e { 1.0 } else { 0.0 };
                dir.y = if c.y < e { -1.0 } else if c.y > size.y - e { 1.0 } else { 0.0 };
            }
            ct.translation.x += dir.x * 2.0 * pan;
            ct.translation.y -= dir.y * 2.0 * pan;
        }
    }
    for ev in wheel.read() {
        if gumps.over {
            continue;
        }
        let s = (ct.scale.x * if ev.y > 0.0 { 0.85 } else { 1.18 }).clamp(0.2, 2.0);
        ct.scale = Vec3::splat(s);
    }
    let held: Vec<bool> = game.world.pieces(game.me).iter().map(Option::is_some).collect();
    let held_at = |s: usize| held.get(s).copied().unwrap_or(false);
    if !typing {
        if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
            game.speed = (game.speed * 2.0).min(16.0);
        }
        if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
            game.speed = (game.speed / 2.0).max(0.25);
        }
        if keys.just_pressed(KeyCode::F12) {
            let path = format!("netstorm-{}.png", game.world.tick);
            commands
                .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(path));
        }
        // B / Space cycle through the bridge pieces in the bar.
        if keys.just_pressed(KeyCode::KeyB) || keys.just_pressed(KeyCode::Space) {
            let from = match ui.tool {
                Tool::Bridge(s) => s + 1,
                _ => 0,
            };
            let n = held.len();
            ui.tool = (0..n).map(|i| (from + i) % n.max(1)).find(|&s| held_at(s)).map_or(Tool::None, Tool::Bridge);
        }
        // Q W / A S / Z X grab the pieces as they sit in the bar.
        for (i, k) in [KeyCode::KeyQ, KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyZ, KeyCode::KeyX].iter().enumerate() {
            if keys.just_pressed(*k) && held_at(i) {
                ui.tool = Tool::Bridge(i);
                game.ui_sounds.push("getPiece.wav".into());
            }
        }
        if keys.just_pressed(KeyCode::Delete) {
            ui.tool = Tool::Sell;
        }
        if keys.just_pressed(KeyCode::KeyR) {
            ui.rotation = (ui.rotation + 1) % 4;
            game.ui_sounds.push("rotatepiece.wav".into());
        }
    }
    // A piece or item that left the bar can no longer be used.
    match &ui.tool {
        Tool::Bridge(s) if !held_at(*s) => ui.tool = Tool::None,
        Tool::Drop(n) if !game.world.production_window(game.me).contains(n) || game.world.refresh_left(game.me, n) > 0 => ui.tool = Tool::None,
        Tool::Move(id) if !game.world.entities.contains_key(id) => ui.tool = Tool::None,
        _ => {}
    }
    let cursor = window.single().ok().and_then(|w| w.cursor_position());
    ui.hover_at = match ui.pin {
        Some(p) => Some(p),
        None if gumps.over => None,
        None => cursor.and_then(|c| camera.viewport_to_world_2d(gt, c).ok()),
    };
    ui.hover = ui.hover_at.map(|p| ((p.x / CELL_W).floor() as i32, (-p.y / CELL_H).floor() as i32));
    let Some((x, y)) = ui.hover else { return };
    if buttons.just_pressed(MouseButton::Right) {
        match ui.tool {
            Tool::Bridge(_) => {
                ui.rotation = (ui.rotation + 1) % 4;
                game.ui_sounds.push("rotatepiece.wav".into());
            }
            // "As you're preparing to build it, right-click to aim it in one
            // of four directions."
            Tool::Drop(ref n) if game.world.rules.get(n).is_some_and(|r| r.aimed) => {
                ui.rotation = (ui.rotation + 1) % 4;
                game.ui_sounds.push("rotatepiece.wav".into());
            }
            Tool::Drop(_) | Tool::Sell | Tool::Move(_) | Tool::Raise(_) => ui.tool = Tool::None,
            Tool::None => {
                // A balloon stands on no cell and floats over all: its
                // picture first; then anything there, or just below (a
                // figure stands up out of its cell).
                let w = &game.world;
                let standing = || {
                    [(x, y), (x, y + 1)].iter().find_map(|&(cx, cy)| w.entities.values().find(|e| (e.x, e.y) == (cx, cy) && e.held_by.is_none() && w.rules.get(&e.type_name).is_some_and(|r| r.walker)).map(|e| e.id))
                };
                let balloon = balloon_at(&game, &sprites, ui.hover_at, None);
                if let Some(id) = balloon.or_else(|| w.cell(x, y).and_then(|c| c.walker.or(c.occupant))).or_else(standing) {
                    let at = gumps.cursor.unwrap_or_default() + Vec2::new(12.0, 0.0);
                    gumps.open_info(crate::gump::Info::Unit(id), at);
                    game.ui_sounds.push("opengump.wav".into());
                }
            }
        }
    }
    if buttons.just_pressed(MouseButton::Left) {
        match ui.tool.clone() {
            Tool::Bridge(slot) => {
                if let Some(piece) = game.world.piece(game.me, slot) {
                    // Centre the piece on the cursor.
                    let cells = piece.cells(ui.rotation);
                    let (mx, my) = (cells.iter().map(|c| c.0).max().unwrap_or(0) / 2, cells.iter().map(|c| c.1).max().unwrap_or(0) / 2);
                    game.issue(CommandKind::Bridge { slot: slot as u8, x: x - mx, y: y - my, rotation: ui.rotation });
                    game.ui_sounds.push("droppiece.wav".into());
                    ui.tool = Tool::None;
                }
            }
            Tool::Drop(name) => {
                let r = game.world.rules.get(&name).cloned();
                if let Some(r) = r {
                    game.issue(CommandKind::Build { type_name: name, x: x - r.foot_x / 2, y: y - r.foot_y / 2, facing: ui.rotation * 2 });
                    game.ui_sounds.push("droppiece.wav".into());
                    ui.tool = Tool::None;
                }
            }
            Tool::Sell => {
                if let Some(entity) = game.world.cell(x, y).and_then(|c| c.occupant) {
                    game.issue(CommandKind::Sell { entity });
                }
            }
            Tool::Raise(name) => {
                let r = game.world.rules.get(&name).cloned();
                if let Some(r) = r {
                    game.issue(CommandKind::Raise { type_name: name, x: x - r.foot_x / 2, y: y - r.foot_y / 2 });
                    game.ui_sounds.push("droppiece.wav".into());
                    ui.tool = Tool::None;
                }
            }
            Tool::Move(id) => {
                // The Priest sent to his Altar goes, whoever stands on it.
                let w = &game.world;
                // So does a walker bringing a captive to it.
                let priest = w.entities.get(&id).is_some_and(|e| e.rider.is_some() || w.rules.get(&e.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Priest));
                let altar = w.entity_at(x, y).and_then(|a| w.entities.get(&a)).is_some_and(|a| a.owner == Some(game.me) && w.rules.get(&a.type_name).is_some_and(|r| r.kind == ns_sim::Kind::Altar));
                let other = if priest && altar { None } else { walker_at(&game, &sprites, ui.hover_at, x, y) };
                match other {
                    // Another of one's walkers: pick that one up instead.
                    Some(other) if other != id => {
                        ui.tool = Tool::Move(other);
                        let sound = unit_sound(&game, &sprites, other, "pickupSound");
                        game.ui_sounds.extend(sound);
                    }
                    Some(_) => ui.tool = Tool::None,
                    None => {
                        game.issue(CommandKind::Order { entity: id, x, y });
                        let sound = unit_sound(&game, &sprites, id, "moveSound");
                        game.ui_sounds.extend(sound);
                        ui.tool = Tool::None;
                    }
                }
            }
            Tool::None => {
                if let Some(id) = walker_at(&game, &sprites, ui.hover_at, x, y) {
                    ui.tool = Tool::Move(id);
                    let sound = unit_sound(&game, &sprites, id, "pickupSound");
                    game.ui_sounds.extend(sound);
                } else {
                    // A building: show its range (`tutorial2.english`: "You
                    // can display this range at any time by left-clicking
                    // on a weapon"; Temples and Generators show their Energy).
                    let w = &game.world;
                    ui.selected = w.entity_at(x, y).filter(|&id| ui.selected != Some(id));
                    if let Some(e) = ui.selected.and_then(|id| w.entities.get(&id)) {
                        if w.is_temple_of(game.me, e) {
                            game.cue = Some(crate::tutorial::Cue::SelectTemple);
                        } else if e.type_name.eq_ignore_ascii_case("sunAviary") {
                            game.cue = Some(crate::tutorial::Cue::SelectAviary);
                        }
                    }
                }
            }
        }
    }
}

/// Translucent preview of the bridge piece or building under the cursor.
/// With "Cursor Snap To Grid" off it glides with the mouse instead of
/// jumping from cell to cell; it is still placed on the cell under the
/// cursor.
pub fn ghost(
    mut commands: Commands,
    game: Res<Game>,
    ui: Res<Ui>,
    old: Query<Entity, With<Ghost>>,
    settings: Res<crate::Settings>,
    mut sprites: ResMut<Sprites>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time>,
) {
    let t = time.elapsed_secs();
    for e in &old {
        commands.entity(e).despawn();
    }
    let w = &game.world;
    // The selected building's range: a weapon's reach, or the Energy a
    // Temple or Generator casts.
    if let Some(e) = ui.selected.and_then(|id| w.entities.get(&id)) {
        if let Some(r) = w.rules.get(&e.type_name) {
            let (cx, cy) = e.center();
            if r.energy_letter().is_some() {
                ring(&mut commands, cx, cy, w.energy_range(), Color::srgba(1.0, 1.0, 0.6, 0.7));
            } else {
                reach(&mut commands, &mut sprites, &mut images, (cx, cy), r, e.facing, t);
            }
        }
    }
    // A transport chosen to move shows the reach of its Spell.
    if let Tool::Move(id) = &ui.tool {
        if let Some((e, sp)) = w.entities.get(id).and_then(|e| e.spell.as_deref().and_then(|s| w.rules.get(s)).map(|sp| (e, sp))) {
            let (cx, cy) = e.center();
            ring(&mut commands, cx, cy, sp.range.max(UNIT / 2), Color::srgba(0.8, 0.6, 1.0, 0.7));
        }
    }
    let Some((x, y)) = ui.hover else { return };
    let (cells, ok): (Vec<(i32, i32)>, bool) = match &ui.tool {
        Tool::None => return,
        Tool::Bridge(slot) => {
            let Some(piece) = w.piece(game.me, *slot) else { return };
            let rel = piece.cells(ui.rotation);
            let (mx, my) = (rel.iter().map(|c| c.0).max().unwrap_or(0) / 2, rel.iter().map(|c| c.1).max().unwrap_or(0) / 2);
            let (ax, ay) = (x - mx, y - my);
            (rel.iter().map(|&(dx, dy)| (ax + dx, ay + dy)).collect(), w.can_bridge(game.me, *slot, ax, ay, ui.rotation).is_ok())
        }
        Tool::Drop(name) => {
            let Some(r) = w.rules.get(name) else { return };
            let (ax, ay) = (x - r.foot_x / 2, y - r.foot_y / 2);
            let cells = (0..r.foot_y).flat_map(|dy| (0..r.foot_x).map(move |dx| (ax + dx, ay + dy))).collect();
            (cells, w.can_build(game.me, name, ax, ay).is_ok())
        }
        Tool::Sell => (vec![(x, y)], w.cell(x, y).and_then(|c| c.occupant).is_some()),
        Tool::Raise(name) => {
            let Some(r) = w.rules.get(name) else { return };
            let (ax, ay) = (x - r.foot_x / 2, y - r.foot_y / 2);
            let cells = (0..r.foot_y).flat_map(|dy| (0..r.foot_x).map(move |dx| (ax + dx, ay + dy))).collect();
            let afford = w.player(game.me).is_some_and(|p| p.storm_power >= r.cost);
            (cells, afford && w.can_place(game.me, r, ax, ay).is_ok())
        }
        Tool::Move(id) => {
            // Somewhere to walk; a geyser or crystal to fetch from; the
            // Temple to bring a crystal to; an immobilized enemy Priest
            // to carry off; an Obelisk to read; an Altar for the Priest
            // to attend.
            let target = w.entities.get(id).and_then(|e| w.entity_at(x, y).and_then(|o| w.entities.get(&o)).map(|t| (e, t)));
            let fetch = target.is_some_and(|(e, t)| {
                let (Some(re), Some(rt)) = (w.rules.get(&e.type_name), w.rules.get(&t.type_name)) else { return false };
                let mine = t.owner == Some(game.me);
                let priest = re.kind == Kind::Priest;
                matches!(rt.kind, Kind::Geyser | Kind::Nugget)
                    || e.cargo > 0 && w.takes_crystals(game.me, t)
                    || !priest && rt.kind == Kind::Priest && !mine && t.stunned && t.held_by.is_none()
                    || !priest && rt.kind == Kind::Obelisk
                    || e.rider.is_some() && w.is_altar_of(game.me, t)
                    || priest && mine && (rt.kind == Kind::Altar || rt.priest_built() && !t.complete())
            });
            (vec![(x, y)], fetch || w.walkable(x, y, *id))
        }
    };
    let color = if ok { Color::srgba(0.3, 1.0, 0.4, 0.45) } else { Color::srgba(1.0, 0.25, 0.2, 0.45) };
    let glide = match ui.hover_at {
        Some(p) if !settings.prefs.snap => p - Vec2::new(x as f32 * CELL_W + CELL_W / 2.0, -(y as f32 * CELL_H + CELL_H / 2.0)),
        _ => Vec2::ZERO,
    };
    // The Energy it takes, left of the cursor (`tutorial2.english`, "First
    // Weapon, Part 2"): lit while Temples or Generators in range give it,
    // grey while not. `mana.type` lists wind, rain, thunder, sun grey, then
    // the same lit.
    let need = match &ui.tool {
        Tool::Drop(name) | Tool::Raise(name) => w.rules.get(name).map(|r| (r.mana.clone(), r.foot_x, r.foot_y)),
        _ => None,
    };
    if let Some((mana, fx, fy)) = need.filter(|n| !n.0.is_empty()) {
        let (ax, ay) = (x - fx / 2, y - fy / 2);
        let (cx, cy) = (ax as i64 * UNIT + fx as i64 * UNIT / 2, ay as i64 * UNIT + fy as i64 * UNIT / 2);
        let lit = w.energy_at(game.me, &mana, cx, cy, fx).is_some();
        let left = ax as f32 * CELL_W + glide.x - 4.0;
        for (i, c) in mana.chars().enumerate() {
            let line = "wrts".find(c).unwrap_or(3) + if lit { 4 } else { 0 };
            let Some(img) = sprites.by_label(&mut images, "mana", &format!("A{:02}", line + 1)) else { continue };
            let top = -(ay as f32 * CELL_H) + glide.y - i as f32 * (img.h as f32 + 2.0);
            commands.spawn((
                Sprite::from_image(img.handle.clone()),
                Transform::from_xyz(left - img.w as f32 / 2.0, top - img.h as f32 / 2.0, 91.0),
                Ghost,
            ));
        }
    }
    // A weapon being placed shows the ring of its reach.
    if let Tool::Drop(name) = &ui.tool {
        if let Some(r) = w.rules.get(name).filter(|r| r.range > 0).cloned() {
            let (ax, ay) = (x - r.foot_x / 2, y - r.foot_y / 2);
            let c = (ax as i64 * UNIT + r.foot_x as i64 * UNIT / 2, ay as i64 * UNIT + r.foot_y as i64 * UNIT / 2);
            let c = (c.0 + (glide.x / CELL_W * UNIT as f32) as i64, c.1 - (glide.y / CELL_H * UNIT as f32) as i64);
            reach(&mut commands, &mut sprites, &mut images, c, &r, ui.rotation * 2, t);
        }
    }
    for (cx, cy) in cells {
        commands.spawn((
            Sprite { color, custom_size: Some(Vec2::new(CELL_W - 1.0, CELL_H - 1.0)), ..default() },
            Transform::from_xyz(cx as f32 * CELL_W + CELL_W / 2.0 + glide.x, -(cy as f32 * CELL_H + CELL_H / 2.0) + glide.y, 90.0),
            Ghost,
        ));
    }
}

/// A weapon's range as the original shows it, in `range.type`'s sparkles
/// (`zoMANAICON`; the range display). A cannon or
/// fence shows each lane it can fire down: one sparkle every five cells
/// (range x 0.2) flowing out from it, its frame stepping with the
/// distance. Any other weapon shows its circle of reach (the Crossbow
/// only its arc).
fn reach(commands: &mut Commands, sprites: &mut Sprites, images: &mut Assets<Image>, (cx, cy): (i64, i64), r: &UnitRules, facing: u8, t: f32) {
    if r.range <= 0 {
        return;
    }
    let frames = sprites.type_frames("range").and_then(|tf| tf.by_side.get(&b'A').cloned()).unwrap_or_default();
    let cells = r.range as f32 / UNIT as f32;
    let mut put = |commands: &mut Commands, px: f32, py: f32, dist: f32| {
        let Some(&line) = (!frames.is_empty()).then(|| &frames[((dist * 2.0) as usize) % frames.len()]) else { return };
        let Some(img) = sprites.get(images, "range", line, false) else { return };
        let at = Vec2::new(px * CELL_W, py * CELL_H);
        let c = img.center(at);
        commands.spawn((Sprite::from_image(img.handle.clone()), Transform::from_xyz(c.x, c.y, 92.0), Ghost));
    };
    let (ox, oy) = (cx as f32 / UNIT as f32, cy as f32 / UNIT as f32);
    if r.lanes() || r.kind == ns_sim::Kind::Fence {
        let dirs: Vec<u8> = if r.fixed_lane() { vec![facing & 6] } else { vec![0, 2, 4, 6] };
        let n = ((cells * 0.2) as usize).max(1);
        let spacing = cells / n as f32;
        let phase = (t * 5.0) % spacing;
        for d in dirs {
            let (dx, dy) = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)][(d / 2) as usize];
            for i in 0..n {
                let dist = phase + i as f32 * spacing;
                put(commands, ox + dx * dist, oy + dy * dist, dist);
            }
        }
        return;
    }
    let n = ((cells * std::f32::consts::TAU / 3.0) as usize).clamp(8, 64);
    let spin = t * 0.4;
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU + spin;
        let (dx, dy) = (a.sin(), -a.cos());
        if r.arc() && !ns_sim::world::in_arc(facing, (dx * 1000.0) as i64, (dy * 1000.0) as i64) {
            continue;
        }
        put(commands, ox + dx * cells, oy + dy * cells, i as f32);
    }
}

/// A dotted ring of `reach` (position units) around (cx, cy).
fn ring(commands: &mut Commands, cx: i64, cy: i64, reach: i64, color: Color) {
    if reach <= 0 {
        return;
    }
    let (x, y) = (cx as f32 / UNIT as f32 * CELL_W, -(cy as f32 / UNIT as f32 * CELL_H));
    let (rx, ry) = (reach as f32 / UNIT as f32 * CELL_W, reach as f32 / UNIT as f32 * CELL_H);
    let n = ((rx + ry) / 6.0).clamp(24.0, 160.0) as usize;
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        commands.spawn((
            Sprite { color, custom_size: Some(Vec2::splat(2.0)), ..default() },
            Transform::from_xyz(x + rx * a.cos(), y + ry * a.sin(), 92.0),
            Ghost,
        ));
    }
}

pub fn update_hud(
    game: Res<Game>,
    ui: Res<Ui>,
    time: Res<Time>,
    sprites: Res<Sprites>,
    gumps: Res<crate::gump::Gumps>,
    mut q: Query<(&mut Text, &mut TextColor, &mut Visibility), With<HudText>>,
) {
    let Ok((mut text, mut color, mut vis)) = q.single_mut() else { return };
    *vis = if gumps.debug { Visibility::Visible } else { Visibility::Hidden };
    if !gumps.debug {
        return;
    }
    let w = &game.world;
    let Some(p) = w.player(game.me) else { return };
    color.0 = Color::srgb(1.0, 0.97, 0.85);
    let tool = match &ui.tool {
        Tool::None => "Pointer".to_string(),
        Tool::Bridge(slot) => format!("Bridge piece, {} cells", w.piece(game.me, *slot).map_or(0, |p| p.cells(0).len())),
        Tool::Drop(n) => format!("Drop {n}"),
        Tool::Sell => "Salvage (a quarter back)".into(),
        Tool::Move(id) => format!("Send {}", w.entities.get(id).map_or("", |e| e.type_name.as_str())),
        Tool::Raise(n) => format!("Raise {n}"),
    };
    let mut s = format!(
        "{}  Storm power {}  Energy sources {} waiting {}  Geysers {}  Tick {}  x{}{}\n{}",
        p.name,
        p.storm_power,
        p.energy_supply,
        p.energy_demand,
        w.attached_geysers(game.me),
        w.tick,
        game.speed,
        if game.paused { "  PAUSED" } else { "" },
        tool
    );
    for other in &w.players {
        if other.id != game.me {
            s.push_str(&format!(
                "\n  {} [{}] {}",
                other.name,
                other.color,
                if other.alive { format!("{} power", other.storm_power) } else { "defeated".into() }
            ));
        }
    }
    let now = time.elapsed_secs_f64();
    for (t, m) in &game.messages {
        if now - t < 5.0 {
            s.push_str(&format!("\n> {m}"));
        }
    }
    if let Some(t) = game.desync {
        s.push_str(&format!("\nDESYNC detected at tick {t}"));
    }
    if let Some(team) = w.winner {
        s.push_str(if team == p.team { "\n\n*** VICTORY ***" } else { "\n\n*** DEFEAT ***" });
    }
    let _ = (&sprites, Kind::Other);
    *text = Text::new(s);
}
