//! Mission scripts (`d/<mission>.english`, `.german`, ...).
//!
//! An INI-like text: a `[Header]` section of `key = value` lines that set up
//! the players (`myStartMoney`, `ai2Tech`, `ai3Color`, ...), followed by
//! briefing pages (`[A.]`, `[A1.]`, ...) in a small HTML dialect with
//! `$Button=Label,Action,Target.` commands.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Default)]
pub struct MissionScript {
    /// `[Header]` values keyed by lowercase name, quotes removed.
    pub header: BTreeMap<String, String>,
    /// Remaining sections in file order: (name, raw text).
    pub pages: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AiSetup {
    pub slot: u32,
    pub name: String,
    pub tech: Vec<String>,
    pub start_money: i64,
    pub color: String,
    pub allies: Vec<u32>,
    pub enemy: Option<u32>,
    /// The Brain's settings (`AiParameters`).
    pub params: AiParams,
    /// `ai<N>Off`: the computer player does nothing (the tutorials).
    pub off: bool,
    /// `ai<N>NoTemple`: it starts without its Temple.
    pub no_temple: bool,
}

/// The original's `AiParameters` (filled by `TutorialMission::setParams`): how a computer
/// player plays. Missions set them with `ai<N>...` keys over `ai...` ones.
#[derive(Debug, Clone, PartialEq)]
pub struct AiParams {
    /// `TimeBetweenMoves`: seconds from one move to the next (`Brain::act`
    /// sets the next move at `frameTime + timeBetweenMoves`). Default 3.
    pub time_between_moves: f64,
    /// `Collectors`: how many Golems it keeps collecting (3).
    pub collectors: u32,
    /// `GeyserAttachments`: geysers it joins to its ground before turning
    /// on the enemy (3).
    pub geyser_attachments: u32,
    /// `MaxInHand`: bridge pieces it holds at once (4).
    pub max_in_hand: u32,
    /// `BridgeDrawRate` (6.0).
    pub bridge_draw_rate: f64,
    /// `Ability`: a bit per [`ABILITIES`] name, all set unless a mission
    /// clears one with `"!NAME"` (`AiParameters::setAiAbility`).
    pub ability: u32,
}

/// The ability names, in bit order.
pub const ABILITIES: [&str; 13] = [
    "FOCUS_ON_THINGS_THAT_ATTACK_BUILDINGS",
    "BUILD_BLOCKERS_WHEN_BUILDINGS_HARMED",
    "ATTACH_TO_ENEMY_ISLAND",
    "STOP_COLLECTING_FROM_DANGEROUS_GEYSERS",
    "COLLECT_STORM_POWER",
    "ENCIRCLE_ENEMY_ISLAND",
    "CONCENTRATE_FIRE",
    "REPEAT_SUCCESSFUL_DROPS",
    "CAPTURE_ENEMY_PRIEST",
    "BUILD_DAIS",
    "SACRIFICE_ENEMY_PRIEST",
    "USE_PRIEST_TO_COLLECT",
    "BUILD_BRIDGES",
];

impl Default for AiParams {
    fn default() -> Self {
        Self { time_between_moves: 3.0, collectors: 3, geyser_attachments: 3, max_in_hand: 4, bridge_draw_rate: 6.0, ability: 0xFFFF }
    }
}

impl AiParams {
    /// Whether ability `name` (one of [`ABILITIES`]) is on.
    pub fn can(&self, name: &str) -> bool {
        ABILITIES.iter().position(|a| *a == name).is_none_or(|i| self.ability & (1 << i) != 0)
    }

    /// Applies an `Ability` value: `"NAME;!NAME;..."` sets or clears bits.
    pub fn set_abilities(&mut self, list: &str) {
        for item in list.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (on, name) = match item.strip_prefix('!') {
                Some(n) => (false, n.trim()),
                None => (true, item),
            };
            if let Some(i) = ABILITIES.iter().position(|a| a.eq_ignore_ascii_case(name)) {
                if on {
                    self.ability |= 1 << i;
                } else {
                    self.ability &= !(1 << i);
                }
            }
        }
    }
}

impl MissionScript {
    pub fn parse(src: &str) -> Self {
        let mut m = MissionScript::default();
        let mut section = String::new();
        let mut body = String::new();
        let flush = |m: &mut MissionScript, section: &str, body: &mut String| {
            if !section.is_empty() && !section.eq_ignore_ascii_case("header") {
                m.pages.push((section.to_string(), std::mem::take(body)));
            }
            body.clear();
        };
        for raw in src.lines() {
            let line = raw.trim_end_matches('\r');
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') && t.len() > 2 {
                flush(&mut m, &section, &mut body);
                section = t[1..t.len() - 1].to_string();
                continue;
            }
            if section.eq_ignore_ascii_case("header") {
                let code = t.split("//").next().unwrap_or("").trim();
                if let Some((k, v)) = code.split_once('=') {
                    let v = v.trim().trim_matches('"').to_string();
                    m.header.insert(k.trim().to_ascii_lowercase(), v);
                }
            } else {
                body.push_str(line);
                body.push('\n');
            }
        }
        flush(&mut m, &section, &mut body);
        m
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.header.get(&key.to_ascii_lowercase()).map(String::as_str)
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        self.get(key)?.trim().parse().ok()
    }

    pub fn title(&self) -> Option<&str> {
        self.get("title")
    }

    pub fn my_tech(&self) -> Vec<String> {
        split_list(self.get("myTech").unwrap_or(""))
    }

    /// `techAllowed` ("deny;all;allow;windVortex;sunArcher"): the types
    /// the human may build at all, lowercase; empty when nothing is denied.
    pub fn tech_allowed(&self) -> Vec<String> {
        let mut allow = false;
        let mut all_denied = false;
        let mut out = Vec::new();
        for t in split_list(self.get("techAllowed").unwrap_or("")) {
            match t.to_ascii_lowercase().as_str() {
                "deny" => allow = false,
                "allow" => allow = true,
                "all" => all_denied = !allow,
                name if allow => out.push(name.to_string()),
                _ => {}
            }
        }
        if all_denied { out } else { Vec::new() }
    }

    /// `myProd`: Knowledge already in the human's Production Window.
    pub fn my_prod(&self) -> Vec<String> {
        split_list(self.get("myProd").unwrap_or(""))
    }

    /// The AI profile of player `n` (`AiProfile` loading):
    /// the unnumbered `ai...` keys, then `ai<n>...` over them.
    pub fn ai_profile(&self, n: u32) -> AiSetup {
        let get = |s: &str| self.get(&format!("ai{n}{s}")).or_else(|| self.get(&format!("ai{s}")));
        let int = |s: &str| get(s).and_then(|v| v.trim().parse::<i64>().ok());
        AiSetup {
            slot: n,
            name: get("name").unwrap_or("").to_string(),
            tech: split_list(get("tech").unwrap_or("")),
            start_money: int("startmoney").unwrap_or(0),
            color: get("color").unwrap_or("").to_string(),
            allies: get("allylist").unwrap_or("").split([',', ';', ' ']).filter_map(|s| s.trim().parse().ok()).collect(),
            enemy: int("enemy").map(|v| v as u32),
            params: self.ai_params(n),
            off: int("off").unwrap_or(0) != 0,
            no_temple: int("notemple").unwrap_or(0) != 0,
        }
    }

    /// The `AiParameters` of player `n`: `setParams` runs once with the
    /// unnumbered keys and once with `ai<n>...`, a present key overriding.
    pub fn ai_params(&self, n: u32) -> AiParams {
        let mut a = AiParams::default();
        for prefix in ["ai".to_string(), format!("ai{n}")] {
            let get = |s: &str| self.get(&format!("{prefix}{s}"));
            let num = |s: &str| get(s).and_then(|v| v.trim().parse::<f64>().ok());
            if let Some(v) = num("TimeBetweenMoves") {
                a.time_between_moves = v;
            }
            if let Some(v) = num("BridgeDrawRate") {
                a.bridge_draw_rate = v;
            }
            if let Some(v) = num("Collectors") {
                a.collectors = v.max(0.0) as u32;
            }
            if let Some(v) = num("GeyserAttachments") {
                a.geyser_attachments = v.max(0.0) as u32;
            }
            if let Some(v) = num("MaxInHand") {
                a.max_in_hand = v.max(0.0) as u32;
            }
            if let Some(v) = get("Ability") {
                a.set_abilities(v);
            }
        }
        a
    }

    /// AI players declared as `ai<N>Name`, ordered by slot.
    pub fn ai_players(&self) -> Vec<AiSetup> {
        let mut slots: Vec<u32> = self
            .header
            .keys()
            .filter_map(|k| k.strip_prefix("ai")?.strip_suffix("name")?.parse().ok())
            .collect();
        slots.sort_unstable();
        slots
            .into_iter()
            .map(|n| {
                let key = |s: &str| format!("ai{n}{s}");
                AiSetup {
                    slot: n,
                    name: self.get(&key("name")).unwrap_or("").to_string(),
                    tech: split_list(self.get(&key("tech")).unwrap_or("")),
                    start_money: self.int(&key("startmoney")).unwrap_or(0),
                    color: self.get(&key("color")).unwrap_or("").to_string(),
                    allies: self
                        .get(&key("allylist"))
                        .unwrap_or("")
                        .split([',', ';', ' '])
                        .filter_map(|s| s.trim().parse().ok())
                        .collect(),
                    enemy: self.int(&key("enemy")).map(|v| v as u32),
                    params: self.ai_params(n),
                    off: self.int(&key("off")).or(self.int("aiOff")).unwrap_or(0) != 0,
                    no_temple: self.int(&key("notemple")).or(self.int("aiNoTemple")).unwrap_or(0) != 0,
                }
            })
            .collect()
    }
}

fn split_list(s: &str) -> Vec<String> {
    s.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_parameters_take_slot_keys_over_shared_ones() {
        let src = "[Header]
aiTimeBetweenMoves = 2
aiCollectors = 4
ai3Collectors = 0
ai3GeyserAttachments = 8
aiAbility = \"!SACRIFICE_ENEMY_PRIEST\"
ai3Ability = \"!COLLECT_STORM_POWER;!ATTACH_TO_ENEMY_ISLAND\"
ai2Name = a
ai3Name = b
";
        let m = MissionScript::parse(src);
        let d = AiParams::default();
        assert_eq!((d.time_between_moves, d.collectors, d.geyser_attachments, d.max_in_hand, d.ability), (3.0, 3, 3, 4, 0xFFFF));
        let a2 = m.ai_params(2);
        assert_eq!((a2.time_between_moves, a2.collectors, a2.geyser_attachments), (2.0, 4, 3));
        assert!(!a2.can("SACRIFICE_ENEMY_PRIEST") && a2.can("COLLECT_STORM_POWER"));
        let a3 = m.ai_params(3);
        assert_eq!((a3.collectors, a3.geyser_attachments), (0, 8));
        assert!(!a3.can("SACRIFICE_ENEMY_PRIEST") && !a3.can("COLLECT_STORM_POWER") && !a3.can("ATTACH_TO_ENEMY_ISLAND") && a3.can("BUILD_BRIDGES"));
        assert_eq!(m.ai_players()[1].params, a3);
    }

    #[test]
    fn parses_header_and_pages() {
        let src = "[Header]\r\nmissionType = \"Tutorial\"\r\nmyStartMoney = 4600\r\nmyTech = \"sunWalker;rainCannon\"\r\n// Lower-left enemy\r\nai3Name = \"Prince of Thunder\"\r\nai3StartMoney = 2000\r\nai3AllyList = 4\r\nai3Enemy = 2\r\nai3Color = red\r\ntitle=\"To the Rescue!\"\r\n\r\n[A.]\r\n<h2>To The Rescue!</h2>\r\n$Button=More,Tell,A1.\r\n";
        let m = MissionScript::parse(src);
        assert_eq!(m.int("myStartMoney"), Some(4600));
        assert_eq!(m.title(), Some("To the Rescue!"));
        assert_eq!(m.my_tech(), vec!["sunWalker", "rainCannon"]);
        let ai = m.ai_players();
        assert_eq!(ai.len(), 1);
        assert_eq!(ai[0].slot, 3);
        assert_eq!(ai[0].allies, vec![4]);
        assert_eq!(ai[0].enemy, Some(2));
        assert_eq!(m.pages.len(), 1);
        assert!(m.pages[0].1.contains("$Button"));
    }
}
