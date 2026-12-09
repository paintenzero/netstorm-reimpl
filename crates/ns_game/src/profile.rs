//! The player's record between multiplayer battles: the Knowledge the
//! Furies have given him, his Altar's level, his Rank, and how many games
//! he has played and won (`View Player Info`). The original kept these on
//! its account server; the port keeps them in `profile.ini` beside the
//! Options.

use ns_sim::Knowledge;

/// The three Generators; a new player knows one of them (the original
/// picks `Generator[playerId % 3]`).
const GENERATORS: [&str; 3] = ["windbattery", "rainbattery", "thunderbattery"];

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub knowledge: Knowledge,
    pub games: u32,
    pub wins: u32,
    /// Saved to disk (not in test runs).
    pub keep: bool,
}

impl Profile {
    /// A new player: the Golem, the Sun Disc Thrower, the Sun Cannon and
    /// one Generator ("You will start over again with the Sun Disc
    /// Thrower, the Sun Cannon, and one Generator", `help.english`).
    pub fn new(name: &str) -> Self {
        // The original numbered its accounts; the port takes the name's
        // hash for the number.
        let id = name.bytes().fold(0x811C_9DC5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
        let basics: Vec<String> = ["sunwalker", "sunarcher", "suncannon", GENERATORS[id as usize % 3]].iter().map(|s| s.to_string()).collect();
        // The home territory's seed, 1 to 254 as a new fort gets one
        // (the original draws it, `rand(254) + 1`; the port takes it from
        // the name's hash).
        let home = (1 + (id >> 8) % 254) as u8;
        Self { knowledge: Knowledge { tech: basics.clone(), altar: 1, rank: 0, basics, home, fort: Vec::new() }, games: 0, wins: 0, keep: false }
    }

    pub fn parse(name: &str, text: &str) -> Self {
        let mut p = Self::new(name);
        let list = |v: &str| -> Vec<String> { v.split(',').map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).collect() };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let n = v.parse::<u32>().ok();
            match k {
                "knowledge" if !list(v).is_empty() => p.knowledge.tech = list(v),
                "basics" if !list(v).is_empty() => p.knowledge.basics = list(v),
                "altar" => p.knowledge.altar = n.map_or(1, |n| n.clamp(1, ns_sim::world::MAX_ALTAR as u32) as u8),
                "rank" => p.knowledge.rank = n.map_or(0, |n| n.min(ns_sim::world::MAX_RANK as u32) as u8),
                "home" => {
                    if let Some(h) = n.filter(|h| (1..=255).contains(h)) {
                        p.knowledge.home = h as u8;
                    }
                }
                "fort" => p.knowledge.fort = parse_fort(v),
                "games" => p.games = n.unwrap_or(0),
                "wins" => p.wins = n.unwrap_or(0),
                _ => {}
            }
        }
        p
    }

    pub fn format(&self) -> String {
        let k = &self.knowledge;
        let fort: Vec<String> = k.fort.iter().map(|b| format!("{}:{}:{}:{}:{}", b.type_name, b.x, b.y, b.facing, b.upgrades)).collect();
        format!(
            "knowledge={}\nbasics={}\naltar={}\nrank={}\nhome={}\nfort={}\ngames={}\nwins={}\n",
            k.tech.join(","),
            k.basics.join(","),
            k.altar,
            k.rank,
            k.home,
            fort.join(","),
            self.games,
            self.wins
        )
    }

    /// The saved record, or a new one.
    pub fn load(name: &str) -> Self {
        let mut p = crate::prefs::file("profile.ini").and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(|| Self::new(name), |t| Self::parse(name, &t));
        p.keep = true;
        p
    }

    pub fn save(&self) {
        if !self.keep {
            return;
        }
        let Some(f) = crate::prefs::file("profile.ini") else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&f, self.format()) {
            eprintln!("cannot save the profile to {}: {e}", f.display());
        }
    }
}

/// `fort=type:x:y:facing:upgrades,...`: the buildings kept on the home
/// island (see [`ns_sim::PlayerSetup::fort`]).
fn parse_fort(v: &str) -> Vec<ns_sim::Kept> {
    v.split(',')
        .filter_map(|b| {
            let f: Vec<&str> = b.trim().split(':').collect();
            let [t, x, y, facing, upgrades] = f[..] else { return None };
            Some(ns_sim::Kept { type_name: t.to_ascii_lowercase(), x: x.parse().ok()?, y: y.parse().ok()?, facing: facing.parse().ok()?, upgrades: upgrades.parse().ok()? })
        })
        .filter(|b| !b.type_name.is_empty())
        .take(ns_sim::mapgen::MAX_KEPT)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut p = Profile::new("Ken");
        assert_eq!(p.knowledge.tech.len(), 4);
        assert!(GENERATORS.iter().any(|g| p.knowledge.tech.iter().any(|t| t == g)));
        p.knowledge.tech.push("windarcher".into());
        p.knowledge.altar = 3;
        p.knowledge.rank = 2;
        assert_ne!(p.knowledge.home, 0);
        p.knowledge.home = 200;
        p.games = 5;
        p.wins = 3;
        p.knowledge.fort = vec![
            ns_sim::Kept { type_name: "suncannon".into(), x: 12, y: -3, facing: 2, upgrades: 0 },
            ns_sim::Kept { type_name: "sunfactory".into(), x: 4, y: 9, facing: 4, upgrades: 2 },
        ];
        assert_eq!(Profile::parse("Ken", &p.format()), p);
        assert_eq!(Profile::parse("Ken", "altar=9\nrank=99\n").knowledge.altar, 3);
    }
}
