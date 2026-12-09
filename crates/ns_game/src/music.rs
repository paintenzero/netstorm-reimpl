//! The soundtrack. The CD's `music/*.mus` files are plain RIFF WAVE
//! (22050 Hz, 16-bit stereo); `NetStorm.exe` names the tracks it plays:
//! `fanfare.mus` at the title and on victory, `defeat.mus`, `ser22.mus` in
//! the battle lobby, and one storm per element during a battle
//! (`wind22`, `rain22`, `thu22`, `sun22`). `sacrifice.mus` sounds when a
//! High Priest falls. Options: "Play Music" and "Music Volume".

use std::collections::HashMap;

use bevy::audio::{AudioSinkPlayback, PlaybackMode, Volume};
use bevy::prelude::*;
use ns_formats::Theme;

use crate::session::Game;
use crate::sprites::Sprites;
use crate::AppState;

#[derive(Component)]
pub struct Track {
    name: &'static str,
    /// The situation it was chosen for; a change of situation replaces it.
    key: String,
}

#[derive(Resource, Default)]
pub struct Music {
    handles: HashMap<&'static str, Option<Handle<AudioSource>>>,
    /// The situation whose opening track was started (a one-shot like the
    /// title fanfare plays once per visit).
    started: String,
    /// A one-shot requested by the battle (`sacrifice.mus`).
    pub cue: Option<&'static str>,
}

/// The element the player builds most (their storm), for the battle track.
fn element(game: &Game) -> Theme {
    let w = &game.world;
    let mut count = [0usize; 4];
    for e in w.entities.values().filter(|e| e.owner == Some(game.me)) {
        if let Some(t) = w.rules.get(&e.type_name).and_then(|r| r.theme) {
            count[Theme::ALL.iter().position(|x| *x == t).unwrap_or(0)] += 1;
        }
    }
    let best = (0..4).max_by_key(|&i| (count[i], i == 3)).unwrap_or(3);
    Theme::ALL[best]
}

fn battle_track(t: Theme) -> &'static str {
    match t {
        Theme::Wind => "wind22.mus",
        Theme::Rain => "rain22.mus",
        Theme::Thunder => "thu22.mus",
        Theme::Sun => "sun22.mus",
    }
}

/// What should be heard now: the situation, its opening track and the
/// track that follows when that one ends (`None`: silence).
fn situation(state: AppState, game: Option<&Game>) -> (String, &'static str, Option<&'static str>) {
    match (state, game) {
        (AppState::Playing, Some(g)) => {
            let w = &g.world;
            if w.drawn {
                ("draw".into(), "ser22.mus", None)
            } else if w.winner.is_some() {
                if w.victorious(g.me) {
                    ("victory".into(), "fanfare.mus", None)
                } else {
                    ("defeat".into(), "defeat.mus", None)
                }
            } else if !w.player(g.me).is_some_and(|p| p.alive) {
                ("defeat".into(), "defeat.mus", None)
            } else {
                let t = battle_track(element(g));
                ("battle".into(), t, Some(t))
            }
        }
        (AppState::Lobby | AppState::Sphere, _) => ("lobby".into(), "ser22.mus", Some("ser22.mus")),
        _ => ("title".into(), "fanfare.mus", None),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn music(
    mut commands: Commands,
    settings: Res<crate::Settings>,
    state: Res<State<AppState>>,
    game: Option<Res<Game>>,
    sprites: Res<Sprites>,
    mut audio: ResMut<Assets<AudioSource>>,
    mut music: ResMut<Music>,
    mut playing: Query<(Entity, &Track, Option<&mut AudioSink>)>,
    front: Res<crate::front::Front>,
) {
    let on = settings.prefs.music && !settings.mute;
    let volume = Volume::Linear(settings.prefs.music_volume.clamp(1, 5) as f32 / 5.0 * 0.8);
    // The logos are silent and the intro movie brings its own sound; the
    // title fanfare follows them.
    let quiet = matches!(front.screen, crate::front::Screen::Intro | crate::front::Screen::Splash(_));
    let (key, opening, next) = if *state.get() == AppState::Title && quiet {
        ("intro".to_string(), "", None)
    } else {
        situation(*state.get(), game.as_deref())
    };
    let cue = music.cue.take();
    let mut current = None;
    for (e, track, sink) in &mut playing {
        if !on || (track.key != key && track.key != "cue") || cue.is_some() {
            commands.entity(e).despawn();
            continue;
        }
        if let Some(mut s) = sink {
            if s.volume() != volume {
                s.set_volume(volume);
            }
        }
        current = Some(track.name);
    }
    if !on {
        music.started.clear();
        return;
    }
    let play = if let Some(c) = cue {
        Some((c, "cue".to_string()))
    } else if current.is_some() {
        None
    } else if music.started != key {
        music.started = key.clone();
        (!opening.is_empty()).then_some((opening, key))
    } else {
        next.map(|n| (n, key))
    };
    let Some((name, key)) = play else { return };
    let handle = music
        .handles
        .entry(name)
        .or_insert_with(|| sprites.data.vfs.read(&format!("music/{name}")).map(|b| audio.add(AudioSource { bytes: b.into() })))
        .clone();
    if let Some(h) = handle {
        info!("music: {name} ({key})");
        let settings = PlaybackSettings { mode: PlaybackMode::Despawn, volume, ..default() };
        commands.spawn((AudioPlayer::new(h), settings, Track { name, key }));
    }
}
