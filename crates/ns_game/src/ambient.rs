//! The original's ambient sounds and thunder flash.
//!
//! `runAmbientSound`, called on every pass of the main
//! loop, plays one ambient sound every 120 seconds of real time (the first
//! on the first pass): `fastRandomInt(0, 3000) / 1000` picks
//! - 0: `thunderQuietDistant.wav`, centred, then `flashPalette(0)`;
//! - 1: `eagleScream.wav`, at a random pan in -10000..10000;
//! - 2: `whale.wav`, likewise.
//!
//! `flashPalette` (from `kenCloud.cpp`) starts a
//! `PaletteFlasherProcess` over the cloud entries `cloudStart`..`cloudEnd`,
//! 228 to 245, exactly the entries `Gifcloud.gif` is drawn with: it adds
//! 64 (the default for an amount of 0) to every channel, capped at 255
//! (`notifyPostStart`), then every 0.5 / 64 seconds moves each
//! channel one step back towards the palette it started from, 64 steps in
//! all, and finally restores the whole palette (`process`). It
//! runs only in a game (`getLocalPlayerSid`), and only a full-screen game
//! writes the palette, so a windowed game never shows the flash.

use bevy::audio::Volume;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowMode};
use ns_formats::IndexedImage;

use crate::sprites::{make_image, Sprites};
use crate::view::{sound_bytes, sound_scale, spawn_sound, ViewState};

/// `cloudStart` and `cloudEnd`.
pub const CLOUD: std::ops::RangeInclusive<usize> = 228..=245;
/// What `flashPalette(0)` adds to each channel.
const FLASH: u8 = 0x40;
/// Steps of the fade back.
const FLASH_STEPS: u32 = 0x40;
/// Seconds between ambient sounds (`$T1514`).
pub const AMBIENT_PERIOD: f64 = 120.0;

/// The battle sky as palette indices, so its cloud entries can flash.
#[derive(Resource)]
pub struct SkyPalette {
    pub image: Handle<Image>,
    indices: Vec<u8>,
    base: [[u8; 3]; 256],
    cur: [[u8; 3]; 256],
    fade: Option<Fade>,
}

struct Fade {
    /// Fade steps still to take (`+0x838`).
    left: u32,
    /// When the last step was due (`+0x818`).
    since: f64,
}

impl SkyPalette {
    pub fn new(img: &IndexedImage, images: &mut Assets<Image>) -> Self {
        let base = img.palette.0;
        let mut s = Self {
            image: Handle::default(),
            indices: img.pixels.clone(),
            base,
            cur: base,
            fade: None,
        };
        s.image = images.add(make_image(img.width, img.height, s.rgba()));
        s
    }

    fn rgba(&self) -> Vec<u8> {
        self.indices.iter().flat_map(|&i| {
            let [r, g, b] = self.cur[i as usize];
            [r, g, b, 255]
        }).collect()
    }

    /// `notifyPostStart`: brighten the cloud entries.
    pub fn flash(&mut self, now: f64) {
        self.cur = self.base;
        for i in CLOUD {
            self.cur[i] = self.base[i].map(|c| c.saturating_add(FLASH));
        }
        self.fade = Some(Fade { left: FLASH_STEPS, since: now });
    }

    /// `process`: the fade steps due by `now`. Returns whether the colours
    /// changed.
    pub fn step(&mut self, now: f64) -> bool {
        let Some(f) = &mut self.fade else { return false };
        let interval = 0.5 / 64.0;
        let before = self.cur;
        while now - f.since > interval && f.left > 0 {
            for i in CLOUD {
                for c in 0..3 {
                    let (v, b) = (self.cur[i][c], self.base[i][c]);
                    self.cur[i][c] = if v < b { v + 1 } else if v > b { v - 1 } else { v };
                }
            }
            f.since += interval;
            f.left -= 1;
        }
        if f.left == 0 {
            self.cur = self.base;
            self.fade = None;
        }
        // The first pass after the flash shows it.
        before != self.cur || self.fade.as_ref().is_some_and(|f| f.left == FLASH_STEPS)
    }

    /// The current colour of palette entry `i`.
    #[cfg(test)]
    fn colour(&self, i: usize) -> [u8; 3] {
        self.cur[i]
    }
}

/// The ambient sound timer (`ambientTimer`) and a generator for
/// `fastRandomInt`. Nothing here touches the simulation.
#[derive(Default)]
pub struct AmbientClock {
    next: f64,
    seed: u64,
    sky_born: Option<f64>,
    test_stage: u8,
}

impl AmbientClock {
    fn random(&mut self, lo: i32, hi: i32) -> i32 {
        if self.seed == 0 {
            self.seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(1)
                | 1;
        }
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        lo + (self.seed % (hi - lo) as u64) as i32
    }
}

/// A pan in DirectSound units as a point on the board: `getXPan` pans a sound d pixels from the screen's centre by
/// 10000 (d / half width)^2, so pan p sits half a width times sqrt(|p| /
/// 10000) to that side.
pub fn pan_offset(pan: i32, half_width: f32) -> f32 {
    half_width * (pan.unsigned_abs().min(10000) as f32 / 10000.0).sqrt() * pan.signum() as f32
}

#[allow(clippy::too_many_arguments)]
pub fn ambient(
    mut commands: Commands,
    time: Res<Time<Real>>,
    settings: Res<crate::Settings>,
    sprites: Res<Sprites>,
    mut audio: ResMut<Assets<AudioSource>>,
    mut state: ResMut<ViewState>,
    mut clock: Local<AmbientClock>,
    mut sky: Option<ResMut<SkyPalette>>,
    mut images: ResMut<Assets<Image>>,
    window: Query<&Window, With<PrimaryWindow>>,
    cam: Query<&Transform, With<crate::hud::MainCamera>>,
) {
    let now = time.elapsed_secs_f64();
    let win = window.single().ok();
    if now >= clock.next {
        clock.next = now + AMBIENT_PERIOD;
        let pick = clock.random(0, 3000) / 1000;
        let sound = match pick {
            0 => Some(("thunderQuietDistant.wav", 0)),
            1 => Some(("eagleScream.wav", clock.random(-10000, 10000))),
            2 => Some(("whale.wav", clock.random(-10000, 10000))),
            _ => None,
        };
        if let Some((name, pan)) = sound {
            if !settings.mute {
                let handle = state
                    .sounds
                    .entry(name.to_ascii_lowercase())
                    .or_insert_with(|| sound_bytes(&sprites.data, name).map(|b| audio.add(AudioSource { bytes: b.into() })))
                    .clone();
                if let Some(h) = handle {
                    let volume = Volume::Linear(settings.prefs.volume.clamp(1, 5) as f32 / 5.0);
                    let win_w = win.map(|w| w.width()).unwrap_or(1280.0);
                    let at = cam.single().ok().filter(|_| pan != 0).map(|t| {
                        t.translation.truncate() + Vec2::new(pan_offset(pan, win_w / 2.0) * t.scale.x, 0.0)
                    });
                    let scale = sound_scale(win_w, cam.single().map(|t| t.scale.x).unwrap_or(1.0));
                    spawn_sound(&mut commands, h, at, volume, scale);
                }
            }
            let full_screen = win.is_some_and(|w| w.mode != WindowMode::Windowed);
            if pick == 0 && full_screen {
                if let Some(sky) = sky.as_deref_mut() {
                    sky.flash(now);
                }
            }
        }
    }
    // `NETSTORM_THUNDER_SHOT=PATH`: one flash a second into the battle,
    // windowed or not, shot at once (PATH) and after the fade (PATH-after).
    if let (Some(sky), Ok(path)) = (sky.as_deref_mut(), std::env::var("NETSTORM_THUNDER_SHOT")) {
        let born = *clock.sky_born.get_or_insert(now);
        let path = std::path::PathBuf::from(path);
        let shot = |commands: &mut Commands, p: std::path::PathBuf| {
            println!("thunder test: screenshot -> {}", p.display());
            commands
                .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(p));
        };
        if clock.test_stage == 0 && now - born > 1.0 {
            sky.flash(now);
            shot(&mut commands, path.clone());
            clock.test_stage = 1;
        } else if clock.test_stage == 1 && now - born > 1.8 {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("thunder").to_string();
            shot(&mut commands, path.with_file_name(format!("{stem}-after.png")));
            clock.test_stage = 2;
        }
    }
    if let Some(sky) = sky.as_deref_mut() {
        if sky.step(now) {
            let rgba = sky.rgba();
            if let Some(mut img) = images.get_mut(&sky.image) {
                img.data = Some(rgba);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ns_formats::Palette;

    fn sky() -> SkyPalette {
        let mut pal = [[0u8; 3]; 256];
        for (i, c) in pal.iter_mut().enumerate() {
            *c = [i as u8, 100, 250];
        }
        SkyPalette {
            image: Handle::default(),
            indices: vec![230, 241],
            base: Palette(pal).0,
            cur: pal,
            fade: None,
        }
    }

    #[test]
    fn flash_brightens_the_clouds_and_fades_back_in_half_a_second() {
        let mut s = sky();
        s.flash(10.0);
        assert!(s.step(10.0));
        assert_eq!(s.colour(230), [255, 164, 255]);
        assert_eq!(s.colour(227), [227, 100, 250]);
        assert_eq!(s.colour(246), [246, 100, 250]);
        // Ten steps (1/128 second each) later each channel is ten closer.
        s.step(10.0 + 10.5 / 128.0);
        assert_eq!(s.colour(230), [245, 154, 250]);
        s.step(10.0 + 0.49);
        assert_ne!(s.colour(230), s.base[230]);
        s.step(10.51);
        assert_eq!(s.colour(230), s.base[230]);
        assert!(s.fade.is_none());
        assert!(!s.step(11.0));
    }

    #[test]
    fn pan_follows_get_x_pan() {
        assert_eq!(pan_offset(0, 320.0), 0.0);
        assert_eq!(pan_offset(10000, 320.0), 320.0);
        assert_eq!(pan_offset(-2500, 320.0), -160.0);
        assert_eq!(pan_offset(-20000, 320.0), -320.0);
    }
}
