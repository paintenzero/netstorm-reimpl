//! The startup sequence and the intro movie, as the original plays them.
//!
//! Every start begins in `S_GAME_STARTUP` (state 0x2A), which shows the
//! publishers' logos (`Splash.cpp`): `title0.gif`
//! ("Activision Presents") in the palette `title00.col`, then
//! `title6.gif` (Titanic Entertainment) in `title06.col`, each for three
//! seconds over the whole 640x480 screen. A key or a click ends them both.
//! Then comes the start screen.
//!
//! On the first start (the `intro` setting is not set
//! yet) the game goes to `S_GAME_INTRO` (state 0x27). If the `introMovie`
//! setting names a file, it sets `intro` to `1` and plays that file in a
//! `SmackerMovieGump`, then goes on to the start screen; afterwards the
//! start screen's Intro button (shown only when the file exists)
//! plays it again. The installer points `introMovie` at the CD's
//! `movie/englishintro2x.smk`: 640x320 at 15 frames a second with 22 kHz
//! stereo sound, centred on the 640x480 screen with black above and below
//! (as the 1997 captures of frames 543 and 1062 show).
//!
//! A click or a key ends it early.
//!
//! Back at the start screen, the game tells `[Welcome]`
//! until `welcomeGiven` is set (`[Welcome2]` sets it), and otherwise, on
//! the session's first visit and with "Tell Tips at Startup" on,
//! `[Tips]` ("Did You Know?") with the next tip.

use bevy::audio::{AudioSinkPlayback, PlaybackMode, Volume};
use bevy::input::keyboard::KeyboardInput;
use bevy::prelude::*;
use ns_formats::smacker::{self, FrameDecoder, Smacker};

use crate::front::{Front, Screen};
use crate::sprites::{make_image, Sprites};
use crate::tell::{self, Page, Tell};
use crate::{Settings, Start};

/// Where the installer's `introMovie` points, under the game directory.
pub const MOVIE: &str = "movie/englishintro2x.smk";

/// The frame `--front-test` shows: the one in the 1997 capture `ns_2`.
const TEST_FRAME: usize = 543;

/// The top of the picture on the 640x480 screen.
pub const TOP: f32 = 80.0;

/// The logos `Splash.cpp` shows, in order, with their palettes.
pub const SPLASH: [(&str, &str); 2] = [("d/title0.gif", "d/title00.col"), ("d/title6.gif", "d/title06.col")];

/// How long each logo stays up (the original's 3.0 seconds, then the
/// script's 3000 ms).
const SPLASH_SECS: f64 = 3.0;

/// Where the startup sequence is.
#[derive(Resource, Default, Clone, Copy, PartialEq, Debug)]
pub enum Boot {
    /// A logo is up, since this many seconds (`None` until its first
    /// frame).
    Splash(Option<f64>),
    /// The logos are done: on to the movie or the start screen.
    Title,
    /// The movie of the first start plays.
    Movie,
    #[default]
    Done,
}

/// Begins the startup sequence before the first frame, so the start screen
/// does not show before the logos. Only a start at the start screen shows
/// them; the test modes and `--mission`, `--skirmish`, ... go straight on.
pub fn start(mut commands: Commands, mut front: ResMut<Front>, settings: Res<Settings>, sprites: Res<Sprites>) {
    let testing = settings.autotest.is_some() || settings.front_test.is_some() || settings.sphere_test.is_some() || settings.sound_probe;
    let boot = if testing || settings.start != Start::Menu {
        Boot::Done
    } else if sprites.data.vfs.has_file(SPLASH[0].0) {
        front.screen = Screen::Splash(0);
        Boot::Splash(None)
    } else {
        Boot::Title
    };
    commands.insert_resource(boot);
}

/// The start screen's first page: `[Welcome]` until it has been given,
/// otherwise a tip if "Tell Tips at Startup" is on.
fn greet(front: &mut Front, sprites: &Sprites, settings: &Settings) {
    if front.screen != Screen::Main || front.tell.is_some() || front.auto.is_some() {
        return;
    }
    let page = if !settings.prefs.welcome_given {
        Page::Tell("Welcome".into(), Vec::new())
    } else if settings.prefs.tips {
        tell::tips_page(settings.prefs.next_tip)
    } else {
        return;
    };
    info!("startup: {page:?}");
    let doc = tell::build_with(&page, None, sprites, &|k| settings.prefs.global(k));
    front.tell = Some(Tell::new(page, doc, Vec::new()));
}

#[derive(Resource)]
pub struct Intro {
    smk: Smacker,
    dec: FrameDecoder,
    pub image: Handle<Image>,
    /// Seconds of the movie played; `None` holds the picture (the test
    /// frame).
    clock: Option<f64>,
    sound: Option<Entity>,
    /// The sound has started playing.
    sounding: bool,
}

/// Runs the startup sequence (logos, the first run's movie, then the
/// Welcome or tip page) and plays the intro while the start screen is on
/// `Screen::Intro`, ending it after the last frame or on any input.
///
/// It runs after `front::front`, so a key that ends a logo or the movie
/// (Escape included) is not also taken by the start screen.
#[allow(clippy::too_many_arguments)]
pub fn intro(
    mut commands: Commands,
    mut front: ResMut<Front>,
    mut settings: ResMut<Settings>,
    sprites: Res<Sprites>,
    mut images: ResMut<Assets<Image>>,
    mut audio: ResMut<Assets<AudioSource>>,
    mut intro: Option<ResMut<Intro>>,
    time: Res<Time<Real>>,
    sinks: Query<&AudioSink>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut keys: MessageReader<KeyboardInput>,
    mut boot: ResMut<Boot>,
) {
    let available = sprites.data.vfs.has_file(MOVIE);
    front.intro_available = available;
    let pressed = buttons.get_just_pressed().next().is_some() || keys.read().any(|k| k.state.is_pressed());
    let now = time.elapsed_secs_f64();
    match *boot {
        Boot::Splash(since) => {
            let Screen::Splash(i) = front.screen else {
                // Escape at the start screen already ended them.
                *boot = Boot::Title;
                return;
            };
            let since = since.unwrap_or_else(|| {
                info!("startup: logo {}", SPLASH[i].0);
                now
            });
            *boot = Boot::Splash(Some(since));
            if pressed {
                front.screen = Screen::Main;
                *boot = Boot::Title;
            } else if now - since >= SPLASH_SECS {
                if SPLASH.get(i + 1).is_some_and(|(gif, _)| sprites.data.vfs.has_file(gif)) {
                    front.screen = Screen::Splash(i + 1);
                    *boot = Boot::Splash(None);
                } else {
                    front.screen = Screen::Main;
                    *boot = Boot::Title;
                }
            }
            return;
        }
        // The first run plays the movie once (`intro` = 1 in the options).
        Boot::Title => {
            front.screen = Screen::Main;
            if available && !settings.prefs.intro {
                settings.prefs.intro = true;
                // Keep the saved Sound setting: `--mute` is for this run only.
                let (_, sound) = crate::prefs::Prefs::load();
                settings.prefs.save(sound.unwrap_or(true));
                front.screen = Screen::Intro;
                *boot = Boot::Movie;
            } else {
                greet(&mut front, &sprites, &settings);
                *boot = Boot::Done;
            }
            return;
        }
        Boot::Movie if front.screen != Screen::Intro => {
            greet(&mut front, &sprites, &settings);
            *boot = Boot::Done;
        }
        Boot::Movie | Boot::Done => {}
    }
    if front.screen != Screen::Intro {
        if let Some(i) = intro {
            if let Some(e) = i.sound {
                commands.entity(e).despawn();
            }
            commands.remove_resource::<Intro>();
            front.movie = None;
        }
        return;
    }
    let Some(intro) = intro.as_deref_mut() else {
        // Open it; without it, back to the start screen.
        let movie = available.then(|| sprites.data.vfs.read(MOVIE)).flatten().and_then(|b| Smacker::parse(b).map_err(|e| warn!("intro: {e}")).ok());
        let Some(smk) = movie else {
            front.screen = Screen::Main;
            return;
        };
        let mut dec = smk.frames();
        let test = settings.front_test.is_some();
        if test {
            while dec.position() <= TEST_FRAME && dec.advance(&smk) {}
        } else {
            dec.advance(&smk);
        }
        let image = images.add(make_image(smk.width, smk.height, dec.rgba()));
        front.movie = Some(image.clone());
        let sound = (!settings.mute && !test).then(|| smk.audio(0)).flatten().map(|(fmt, samples)| {
            let h = audio.add(AudioSource { bytes: smacker::wav(fmt, &samples).into() });
            let volume = Volume::Linear(settings.prefs.music_volume.clamp(1, 5) as f32 / 5.0 * 0.8);
            commands.spawn((AudioPlayer::new(h), PlaybackSettings { mode: PlaybackMode::Despawn, volume, ..default() })).id()
        });
        info!("intro: {} frames, {:.1} s", smk.frames, smk.frames as f64 * smk.frame_time);
        commands.insert_resource(Intro { smk, dec, image, clock: (!test).then_some(0.0), sound, sounding: false });
        return;
    };
    let Some(clock) = intro.clock else { return };
    if pressed {
        front.screen = Screen::Main;
        return;
    }
    // The movie's clock: the sound's position while it plays, so the
    // pictures keep to it; otherwise real time, a slow frame counting for
    // at most a tenth of a second.
    let sink = intro.sound.and_then(|e| sinks.get(e).ok());
    let clock = match sink {
        Some(s) => {
            intro.sounding = true;
            s.position().as_secs_f64()
        }
        // The sound is still being set up.
        None if intro.sound.is_some() && !intro.sounding => clock,
        None => clock + time.delta_secs_f64().min(0.1),
    };
    intro.clock = Some(clock);
    let due = (clock / intro.smk.frame_time) as usize;
    let mut changed = false;
    while intro.dec.position() <= due {
        let Intro { smk, dec, .. } = &mut *intro;
        if !dec.advance(smk) {
            info!("intro: finished");
            front.screen = Screen::Main;
            return;
        }
        changed = true;
    }
    if changed {
        if let Some(mut img) = images.get_mut(&intro.image) {
            img.data = Some(intro.dec.rgba());
        }
    }
}
