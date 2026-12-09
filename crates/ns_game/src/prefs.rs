//! The player's Options (the original's Options menu), kept between runs
//! in a small `key=value` file like the original's `netstorm.ini` entries
//! (`music=`, `musicVolume=`, ...).

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// "Play Music".
    pub music: bool,
    /// "Music Volume", 1-5.
    pub music_volume: u8,
    /// "Sound Effect Volume", 1-5.
    pub volume: u8,
    /// "Wind Noise".
    pub wind: bool,
    /// "Speaker Swap L/R".
    pub swap: bool,
    /// "Edge Scroll in Fullscreen".
    pub edge_scroll: bool,
    /// "Cursor Snap To Grid": the placement ghost jumps from cell to cell.
    pub snap: bool,
    /// "Auto-Demo": the demo battle starts after a minute at the title.
    pub auto_demo: bool,
    /// "Tell Tips at Startup".
    pub tips: bool,
    /// The next tip of `[TipList]` to show.
    pub next_tip: u32,
    /// The intro movie has played once (the original's `intro` setting).
    pub intro: bool,
    /// The start screen's `[Welcome]` pages have been shown
    /// (`welcomeGiven`, set by `[Welcome2]`); until then the start screen
    /// opens them instead of a tip.
    pub welcome_given: bool,
    /// Missions won, lowercase (the original's `Done<Mission>` settings,
    /// which unlock the campaign's missions in turn).
    pub done: Vec<String>,
    /// "Don't Show This Again" on the Serenisphere's welcome page
    /// (`noShowChalIntro`).
    pub no_chal_intro: bool,
    /// The STUN servers the Serenisphere's battles find their way across
    /// routers with (`stun=`, comma-separated; empty for the defaults).
    pub stun: Vec<String>,
    /// TURN servers (`turn=`) that relay a battle for players who cannot
    /// reach each other directly, and their login (`turnUser=`,
    /// `turnPass=`).
    pub turn: Vec<String>,
    pub turn_user: String,
    pub turn_pass: String,
    /// The challenge server the Multiplayer button tries first (`server=`;
    /// empty for the public one).
    pub server: String,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            music: true,
            music_volume: 4,
            volume: 5,
            wind: true,
            swap: false,
            edge_scroll: true,
            snap: true,
            auto_demo: true,
            tips: true,
            next_tip: 0,
            intro: false,
            welcome_given: false,
            done: Vec::new(),
            no_chal_intro: false,
            stun: Vec::new(),
            turn: Vec::new(),
            turn_user: String::new(),
            turn_pass: String::new(),
            server: String::new(),
        }
    }
}

fn list(v: &str) -> Vec<String> {
    v.split(',').map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).collect()
}

fn path() -> Option<PathBuf> {
    file("options.ini")
}

/// A file of this program's own settings folder.
pub(crate) fn file(name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("NetStorm Engine").join(name))
}

impl Prefs {
    /// Parses `key=value` lines; unknown keys and bad values are ignored.
    pub fn parse(text: &str) -> (Self, Option<bool>) {
        let mut p = Prefs::default();
        let mut sound = None;
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let flag = v == "1";
            let num = v.parse::<u32>().ok();
            match k {
                "sound" => sound = Some(flag),
                "music" => p.music = flag,
                "musicVolume" => p.music_volume = num.map_or(p.music_volume, |n| n.clamp(1, 5) as u8),
                "soundVolume" => p.volume = num.map_or(p.volume, |n| n.clamp(1, 5) as u8),
                "windNoise" => p.wind = flag,
                "speakerSwap" => p.swap = flag,
                "edgeScroll" => p.edge_scroll = flag,
                "cursorSnap" => p.snap = flag,
                "autoDemo" => p.auto_demo = flag,
                "tellTips" => p.tips = flag,
                "nextTip" => p.next_tip = num.unwrap_or(0),
                "intro" => p.intro = flag,
                "welcomeGiven" => p.welcome_given = flag,
                "noShowChalIntro" => p.no_chal_intro = flag,
                "stun" => p.stun = list(v),
                "turn" => p.turn = list(v),
                "turnUser" => p.turn_user = v.to_string(),
                "turnPass" => p.turn_pass = v.to_string(),
                "server" => p.server = v.to_string(),
                "done" => p.done = v.split(',').map(|m| m.trim().to_ascii_lowercase()).filter(|m| !m.is_empty()).collect(),
                _ => {}
            }
        }
        (p, sound)
    }

    pub fn format(&self, sound: bool) -> String {
        let b = |v: bool| if v { 1 } else { 0 };
        format!(
            "sound={}\nmusic={}\nmusicVolume={}\nsoundVolume={}\nwindNoise={}\nspeakerSwap={}\nedgeScroll={}\ncursorSnap={}\nautoDemo={}\ntellTips={}\nnextTip={}\nintro={}\nwelcomeGiven={}\nnoShowChalIntro={}\ndone={}\n",
            b(sound),
            b(self.music),
            self.music_volume,
            self.volume,
            b(self.wind),
            b(self.swap),
            b(self.edge_scroll),
            b(self.snap),
            b(self.auto_demo),
            b(self.tips),
            self.next_tip,
            b(self.intro),
            b(self.welcome_given),
            b(self.no_chal_intro),
            self.done.join(",")
        ) + &self.net_lines()
    }

    /// The network lines, written only when set.
    fn net_lines(&self) -> String {
        let mut s = String::new();
        for (k, v) in [("stun", self.stun.join(",")), ("turn", self.turn.join(",")), ("turnUser", self.turn_user.clone()), ("turnPass", self.turn_pass.clone()), ("server", self.server.clone())] {
            if !v.is_empty() {
                s += &format!("{k}={v}\n");
            }
        }
        s
    }

    /// The STUN and TURN servers for WebRTC battles.
    pub fn ice(&self) -> ns_net::Ice {
        let mut ice = ns_net::Ice::default();
        if !self.stun.is_empty() {
            ice.stun = self.stun.clone();
        }
        ice.turn = self.turn.clone();
        ice.username = (!self.turn_user.is_empty()).then(|| self.turn_user.clone());
        ice.credential = (!self.turn_pass.is_empty()).then(|| self.turn_pass.clone());
        ice
    }

    /// A `<$Config,Name=Value>` from a page: `Done<Mission>` marks a
    /// mission won, `tellTips`, `autoDemo` and `welcomeGiven` set those
    /// options.
    pub fn set_config(&mut self, key: &str, value: &str) {
        let on = crate::markup::is_set(value);
        let k = key.trim();
        if k.len() > 4 && k[..4].eq_ignore_ascii_case("done") {
            let m = k[4..].to_ascii_lowercase();
            self.done.retain(|d| *d != m);
            if on {
                self.done.push(m);
            }
        } else if k.eq_ignore_ascii_case("tellTips") {
            self.tips = on;
        } else if k.eq_ignore_ascii_case("autoDemo") {
            self.auto_demo = on;
        } else if k.eq_ignore_ascii_case("noShowChalIntro") {
            self.no_chal_intro = on;
        } else if k.eq_ignore_ascii_case("welcomeGiven") {
            self.welcome_given = on;
        }
    }

    /// The saved values the start-screen pages read: `Done<Mission>` and
    /// `autoDemo` (`mayEditMissions` is never set).
    pub fn global(&self, key: &str) -> Option<String> {
        let k = key.trim().trim_start_matches("global.");
        if k.len() > 4 && k[..4].eq_ignore_ascii_case("done") {
            let m = k[4..].to_ascii_lowercase();
            return Some(if self.done.contains(&m) { "1" } else { "0" }.into());
        }
        let b = |v: bool| Some(if v { "1" } else { "0" }.to_string());
        match k.to_ascii_lowercase().as_str() {
            "autodemo" => b(self.auto_demo),
            "telltips" => b(self.tips),
            "noshowchalintro" => b(self.no_chal_intro),
            "welcomegiven" => b(self.welcome_given),
            "mayeditmissions" => b(false),
            _ => None,
        }
    }

    /// The saved options, or the defaults.
    pub fn load() -> (Self, Option<bool>) {
        path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self, sound: bool) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&p, self.format(sound)) {
            eprintln!("cannot save options to {}: {e}", p.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let p = Prefs { music: false, music_volume: 2, swap: true, snap: false, next_tip: 7, intro: true, welcome_given: true, no_chal_intro: true, ..Prefs::default() };
        assert_eq!(Prefs::parse(&p.format(false)), (p, Some(false)));
        assert_eq!(Prefs::parse("musicVolume=9\njunk\n").0.music_volume, 5);
        let p = Prefs { turn: vec!["turn:relay.example:3478".into()], turn_user: "u".into(), turn_pass: "p".into(), ..Prefs::default() };
        assert_eq!(Prefs::parse(&p.format(true)).0, p);
        let ice = p.ice();
        assert_eq!((ice.stun, ice.turn.len(), ice.username.as_deref()), (ns_net::Ice::default().stun, 1, Some("u")));
    }
}
