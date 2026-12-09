//! Readers for the original NetStorm: Islands At War (1997, v10.37) data.
//!
//! Every format here was recovered from the shipped executable and its
//! restored functions; the module docs cite the original routines.

pub mod fort;
pub mod mission;
pub mod palette;
pub mod shapes;
pub mod smacker;
pub mod taff;
pub mod typedef;
pub mod vfs;
pub mod winhelp;

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

pub use fort::{Fort, FortObject, Territory};
pub use mission::MissionScript;
pub use palette::{IndexedImage, Palette};
pub use smacker::Smacker;
pub use shapes::{Frame, ShapeBank, ShapeFile, SHAPE_BANK_TYPES};
pub use taff::TaffArchive;
pub use typedef::{FrameDef, TypeDef, Value};
pub use vfs::Vfs;
pub use winhelp::HelpFile;

#[derive(Debug, Clone)]
pub struct FormatError {
    pub format: &'static str,
    pub message: String,
}

impl FormatError {
    pub fn new(format: &'static str, message: impl Into<String>) -> Self {
        Self { format, message: message.into() }
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.format, self.message)
    }
}

impl std::error::Error for FormatError {}

/// Weather themes; each has its own units and music.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Theme {
    Wind,
    Rain,
    Thunder,
    Sun,
}

impl Theme {
    pub const ALL: [Theme; 4] = [Theme::Wind, Theme::Rain, Theme::Thunder, Theme::Sun];
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "wind" => Some(Theme::Wind),
            "rain" => Some(Theme::Rain),
            "thunder" => Some(Theme::Thunder),
            "sun" => Some(Theme::Sun),
            _ => None,
        }
    }
    /// Background music track (`music/*.mus`, names from the executable).
    pub fn music(self) -> &'static str {
        match self {
            Theme::Wind => "music/wind22.mus",
            Theme::Rain => "music/rain22.mus",
            Theme::Thunder => "music/thu22.mus",
            Theme::Sun => "music/sun22.mus",
        }
    }
}

/// A type definition joined with its sprites.
#[derive(Debug, Clone)]
pub struct UnitType {
    pub def: TypeDef,
    /// Index into [`ShapeFile::banks`], when the type has sprites.
    pub bank: Option<usize>,
}

/// Everything the engine needs from an original installation.
pub struct GameData {
    pub vfs: Vfs,
    pub shapes: ShapeFile,
    /// Keyed by lowercase type name.
    pub types: BTreeMap<String, UnitType>,
    pub palette: Palette,
    pub problems: Vec<String>,
}

impl GameData {
    /// Loads `netstorm.tarc`, `d/_shapes.shp` and every `.type` definition.
    pub fn load(game_dir: impl AsRef<Path>, mod_dirs: &[&Path]) -> Result<Self, FormatError> {
        let mut vfs = Vfs::new();
        vfs.mount_game_dir(game_dir)?;
        for m in mod_dirs {
            vfs.mount_mod_dir(m);
        }
        Self::from_vfs(vfs)
    }

    pub fn from_vfs(vfs: Vfs) -> Result<Self, FormatError> {
        let shp = vfs
            .read("d/_shapes.shp")
            .ok_or_else(|| FormatError::new("data", "d/_shapes.shp not found"))?;
        let shapes = ShapeFile::parse(&shp)?;
        // `setup.cfg` sets fortPal, battlePal and chalPal to "gifcloud" and
        // GamePalSpec to `{DataDir}\{local.1}.COL`, so every mode draws
        // with `d/gifcloud.col` (the commented-out lines above them still
        // read "sunny" and "cloudy"). `d/sunny.gif` carries the older one.
        let palette = match vfs.read("d/gifcloud.col") {
            Some(d) => Palette::from_col(&d)?,
            None => vfs
                .read("d/sunny.gif")
                .map(|d| Palette::from_gif(&d))
                .transpose()?
                .unwrap_or_else(Palette::grayscale),
        };
        let mut types = BTreeMap::new();
        let mut problems = Vec::new();
        for path in vfs.list().into_iter().filter(|p| p.ends_with(".type")) {
            let Some(text) = vfs.read_text(&path) else { continue };
            // The original identifies a type by its file name, not by the
            // `typename` inside (anim.type declares "Flare"): RiftType.cpp
            // copies ns_rift_definition_names[file] into the record.
            let stem = path.trim_start_matches("d/").trim_end_matches(".type").to_string();
            match typedef::parse_types(&text) {
                Ok(defs) => {
                    let single = defs.len() == 1;
                    for mut def in defs {
                        if single {
                            def.name = SHAPE_BANK_TYPES
                                .iter()
                                .find(|n| n.eq_ignore_ascii_case(&stem))
                                .map(|n| n.to_string())
                                .unwrap_or_else(|| stem.clone());
                        }
                        let key = def.name.to_ascii_lowercase();
                        let bank = shapes.banks.iter().position(|b| b.type_name.eq_ignore_ascii_case(&def.name));
                        if let Some(b) = bank {
                            let n = shapes.banks[b].frames.len();
                            let lines = def.frames.len();
                            if n != lines && n != lines * 2 {
                                problems.push(format!(
                                    "{}: {} frame lines but shape bank has {} images",
                                    def.name, lines, n
                                ));
                            }
                        }
                        types.insert(key, UnitType { def, bank });
                    }
                }
                Err(e) => problems.push(format!("{path}: {e}")),
            }
        }
        Ok(Self { vfs, shapes, types, palette, problems })
    }

    /// A value of `d/setup.cfg` (XOR `mydoghasfleas` like the archive;
    /// `key = value` lines, `//` comments), quotes taken off.
    pub fn setup_value(&self, key: &str) -> Option<String> {
        let mut raw = self.vfs.read("d/setup.cfg")?;
        taff::xor_transform(&mut raw);
        let text: String = raw.iter().map(|&c| c as char).collect();
        text.lines().find_map(|l| {
            let l = l.split("//").next()?.trim();
            let (k, v) = l.split_once('=')?;
            k.trim().eq_ignore_ascii_case(key).then(|| v.trim().trim_matches('"').to_string())
        })
    }

    pub fn unit(&self, name: &str) -> Option<&UnitType> {
        self.types.get(&name.to_ascii_lowercase())
    }

    /// Sprite for frame line `line` of a type (primary image).
    pub fn frame(&self, type_name: &str, line: usize) -> Option<&Frame> {
        let u = self.unit(type_name)?;
        self.shapes.banks.get(u.bank?)?.frames.get(line)
    }

    /// Shadow / secondary image for frame line `line`, if the bank has one.
    pub fn secondary_frame(&self, type_name: &str, line: usize) -> Option<&Frame> {
        let u = self.unit(type_name)?;
        let bank = self.shapes.banks.get(u.bank?)?;
        bank.secondary(line, u.def.frames.len())
    }

    pub fn mission(&self, name: &str, language: &str) -> Option<MissionScript> {
        self.vfs.read_text(&format!("d/{name}.{language}")).map(|t| MissionScript::parse(&t))
    }

    /// Reads `d/{name}.fort` with this data's types.
    pub fn fort(&self, name: &str) -> Option<Result<Fort, FormatError>> {
        let data = self.vfs.read(&format!("d/{name}.fort"))?;
        let mut names: Vec<&str> = self.types.values().map(|u| u.def.name.as_str()).collect();
        names.extend(SHAPE_BANK_TYPES.iter().copied());
        let flags = |n: &str| self.unit(n).map(|u| fort::type_flags(&u.def));
        Some(Fort::parse(&data, &names, &SHAPE_BANK_TYPES, &flags))
    }

    /// Mission names that have an English script and a `.fort` map.
    pub fn missions(&self) -> Vec<String> {
        let all = self.vfs.list();
        let mut out: Vec<String> = all
            .iter()
            .filter_map(|p| p.strip_prefix("d/")?.strip_suffix(".fort"))
            .filter(|m| all.iter().any(|p| p == &format!("d/{m}.english")))
            .map(String::from)
            .collect();
        out.sort();
        out
    }
}

/// Locates the original game directory: `$NETSTORM_DIR`, then `game/` or
/// `../game/` relative to the current directory and its ancestors.
pub fn find_game_dir() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("NETSTORM_DIR") {
        let p = std::path::PathBuf::from(p);
        if p.join("d").is_dir() {
            return Some(p);
        }
    }
    let mut dir = std::env::current_dir().ok()?;
    loop {
        for cand in [dir.join("game"), dir.clone()] {
            if cand.join("d").join("_shapes.shp").is_file() {
                return Some(cand);
            }
        }
        if !dir.pop() {
            return None;
        }
    }
}
