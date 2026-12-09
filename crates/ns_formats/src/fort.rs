//! Fort files (`d/*.fort`): a saved island, and for a mission the whole
//! battlefield.
//!
//! The original writes a fort as a section catalog (`DataManager.cpp`): a two-byte header, then each section as a u16 length
//! (counting itself) and its bytes, in the fixed order of the name list
//! (`Subscriber/State/Mission/CoreData/Chaff/Badges/Territory/
//! TypeNames/CompressedData/Technology/Money/Deck/Reserved2-4`), then one
//! `Terr%02d` section per territory (`template.cpp`).
//!
//! * `Territory` holds 20 six-byte records. A
//!   record with bit 0 of byte 1 set and bit 1 clear is built
//!   (`islandbuilder.cpp`): byte 0 is a puzzle-piece shape
//!   (low six bits) and rotation (high two), byte 2 the chunk offset of the
//!   shape on the world (`x | y << 4`), byte 3 the seed of its terrain.
//!   A chunk is 16x16 cells; the world is 16x16 chunks.
//! * `TypeNames` maps the type codes used below to types: a count, then a
//!   u32 hash of each type's name.
//! * `Chaff` (every chunk of the world) and `Terr%02d` (the chunks of one
//!   territory, row by row) are object lists (`template_read_map`): a version byte, then per chunk `0x63`, a u16 count and
//!   that many objects. An object is a position byte
//!   (`x << 4 | y` within the chunk), a type code (0xF6 and above: a bridge
//!   owned by player `0xFF - code`), then fields that depend on the type's
//!   flags: a frame byte, a selection byte or word, a direction byte, a turn
//!   byte, an owner byte, and for a container its contents.
//!   An object's position is the bottom-right cell of its footprint.

use crate::typedef::TypeDef;
use crate::FormatError;

/// The section names in file order.
pub const SECTIONS: [&str; 15] = [
    "Subscriber",
    "State",
    "Mission",
    "CoreData",
    "Chaff",
    "Badges",
    "Territory",
    "TypeNames",
    "CompressedData",
    "Technology",
    "Money",
    "Deck",
    "Reserved2",
    "Reserved3",
    "Reserved4",
];

/// Territories a fort can hold.
pub const TERRITORIES: usize = 20;
/// Cells along a chunk's side.
pub const CHUNK: i32 = 16;
/// Chunks along the world's side.
pub const WORLD_CHUNKS: i32 = 16;

/// The puzzle-piece shapes territories are made of (`puzzlePiece` canons): width and height in chunks, then a letter per chunk, row
/// by row (`.` for none). The letter names the chunk's piece; the port
/// works out which neighbours connect from the shape itself.
pub const SHAPES: [(i32, i32, &str); 24] = [
    (3, 3, ".L.FAGINH"),
    (3, 3, "FG.BAGINH"),
    (3, 3, "FCGBADINH"),
    (2, 2, "OG.N"),
    (3, 1, "OKM"),
    (3, 2, "OKG..N"),
    (3, 2, "OCM.N."),
    (2, 2, "FGIH"),
    (3, 2, "OG..IM"),
    (3, 2, "OCG.IH"),
    (3, 2, "FKGN.N"),
    (3, 3, ".L.OAM.N."),
    (3, 3, "L..IG..IM"),
    (3, 3, "FKGJ.JIKH"),
    (3, 3, ".L.OAG.IH"),
    (3, 3, "..LOCD.IH"),
    (3, 2, "OCG.IH"),
    (3, 3, "FKGN.J..N"),
    (3, 2, ".FMOH."),
    (3, 3, "L..BKGN.N"),
    (3, 3, ".L.FEGN.N"),
    (4, 1, "PPPP"),
    (2, 3, "PP.P.P"),
    (2, 3, ".PPP.P"),
];

/// The flags of a type that decide how its objects are stored: the
/// original's `typeFlags` (+0xE8) and `kindFlags` (+0xEC) words with the
/// bits it derives after loading (`RiftType.cpp`), and the
/// modes containers use for their contents (+0xFC, +0x100).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TypeFlags {
    pub save: u32,
    pub kind: u32,
    pub contents_mode: u32,
    pub record_mode: u32,
}

const SAVE_FRAME: u32 = 0x20;
const SAVE_QA: u32 = 0x1000;
const SAVE_QB: u32 = 0x2000;
const CONTAINER: u32 = 0x20000;
const KIND_BRIDGE: u32 = 4;
const KIND_FACTORY: u32 = 0x4000;
/// Kinds that store an owner byte.
const OWNED: u32 = 0x5D77_CF00;
/// Kinds always neutral (geysers, buried).
const NEUTRAL: u32 = 0x1000_2000;

/// `typeflags` words and the bits they set.
const SAVE_WORDS: [(&str, u32); 19] = [
    ("carribleinvehicle", 0x10000),
    ("container", CONTAINER),
    ("default_hotspot", 1),
    ("defaulthotspot", 1),
    ("shadow", 0x40000),
    ("flyershadow", 0x400000),
    ("not_selectable", 0x800_0000),
    ("notselectable", 0x800_0000),
    ("createsisland", 0x400),
    ("maydroponrim", 4),
    ("maydroponisle", 2),
    ("surface", 0x800),
    ("randframe", 0x100000),
    ("matchframe", 0x200000),
    ("opaquecollide", 0x800000),
    ("dontsave", 0x2000_0000),
    ("saveframe", SAVE_FRAME),
    ("saveqa", SAVE_QA),
    ("saveqb", SAVE_QB),
];
const KIND_WORDS: [(&str, u32); 28] = [
    ("not_real", 0x200_0000),
    ("notreal", 0x200_0000),
    ("dropblocking", 0x10),
    ("shotblocking", 0x20),
    ("fencepost", 1),
    ("fence", 0x2000_0000),
    ("buried", 0x2000),
    ("nugget", 0x8000),
    ("bomb", 0x100),
    ("emplacement", 0x40000),
    ("bridge", KIND_BRIDGE),
    ("walker", 0x10000),
    ("balloon", 0x20000),
    ("island", 2),
    ("islandthreebythree", 0x100_0000),
    ("factory", KIND_FACTORY),
    ("vortex", 0x200),
    ("edgefarm", 0x80000),
    ("guy", 0x400),
    ("geyser", 0x1000_0000),
    ("flyer", 0x100000),
    ("residence", 0x4000_0000),
    ("fringe", 0x1000),
    ("priest", 0x200000),
    ("dais", 0x400000),
    ("altar", 0x8000_0000),
    ("islandstalag", 0),
    ("ship", 0),
];
/// `group = "..."` values in order.
const GROUPS: [&str; 10] = ["archer", "cannon", "blocker", "aviary", "flyer", "battery", "fence", "walker", "balloon", "misc"];

/// The storage flags of a type definition.
pub fn type_flags(def: &TypeDef) -> TypeFlags {
    let mut save = 0;
    let mut kind = 0;
    for f in &def.flags {
        let f = f.to_ascii_lowercase();
        if let Some(&(_, b)) = SAVE_WORDS.iter().find(|(w, _)| *w == f) {
            save |= b;
        } else if let Some(&(_, b)) = KIND_WORDS.iter().find(|(w, _)| *w == f) {
            kind |= b;
        }
    }
    if def.get("maxHitPoints").is_some() {
        save |= 0x10;
    }
    match def.string("group").and_then(|g| GROUPS.iter().position(|x| x.eq_ignore_ascii_case(g))) {
        Some(5) => kind |= 0x800,
        Some(0) | Some(1) => kind |= 0x800_0000,
        Some(2) => kind |= 0x400_0000,
        _ => {}
    }
    let (mut contents_mode, mut record_mode) = (0, 0);
    // Walkers, balloons, factories and vortexes hold what they carry.
    if kind & 0x34200 != 0 {
        save |= CONTAINER;
        contents_mode = if kind & 0x30000 != 0 { 0x20 } else { 0x10 };
    }
    if kind & 0x100 != 0 {
        record_mode |= 1;
    }
    if kind & 0x2000 != 0 {
        save |= SAVE_QA;
    }
    TypeFlags { save, kind, contents_mode, record_mode }
}

/// The hash the original names types by.
pub fn name_hash(name: &str) -> u32 {
    name.bytes()
        .enumerate()
        .fold(0u32, |h, (i, c)| h.wrapping_add(((c as i8 as i32) << ((i & 3) * 8)) as u32))
}

/// One territory of a fort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Territory {
    /// Its index (the `Terr%02d` section).
    pub index: usize,
    pub shape: u8,
    pub rotation: u8,
    /// The shape's top-left chunk.
    pub chunk_x: i32,
    pub chunk_y: i32,
    pub seed: u8,
    /// The chunks it covers, row by row.
    pub chunks: Vec<(i32, i32)>,
}

/// An object of a fort.
#[derive(Debug, Clone, PartialEq)]
pub struct FortObject {
    pub type_name: String,
    /// Bottom-right cell of its footprint.
    pub x: i32,
    pub y: i32,
    /// The player slot (1-8) it belongs to; 0 for none.
    pub owner: u8,
    /// The territory it was saved with; `None` for the world's chaff.
    pub territory: Option<usize>,
    pub frame: Option<u8>,
    pub selection: Option<i32>,
    /// Types of the units it carries (a vortex's captive, a factory's
    /// work, an Obelisk's Spell).
    pub contents: Vec<String>,
}

/// A decoded fort.
#[derive(Debug, Clone, Default)]
pub struct Fort {
    pub sections: Vec<(String, Vec<u8>)>,
    pub territories: Vec<Territory>,
    pub objects: Vec<FortObject>,
    /// Object lists that could not be read (a type the data lacks).
    pub problems: Vec<String>,
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Result<u8, FormatError> {
        let v = *self.b.get(self.p).ok_or_else(|| FormatError::new("fort", "object list ends early"))?;
        self.p += 1;
        Ok(v)
    }
    fn i16(&mut self) -> Result<i16, FormatError> {
        Ok(i16::from_le_bytes([self.u8()?, self.u8()?]))
    }
    fn u16(&mut self) -> Result<u16, FormatError> {
        Ok(u16::from_le_bytes([self.u8()?, self.u8()?]))
    }
}

/// The types a fort's codes refer to.
pub struct TypeTable<'a> {
    names: Vec<Option<&'a str>>,
    flags: &'a dyn Fn(&str) -> Option<TypeFlags>,
}

impl<'a> TypeTable<'a> {
    fn name(&self, code: u8) -> Option<&'a str> {
        self.names.get(code as usize).copied().flatten()
    }
    fn flags(&self, name: &str) -> TypeFlags {
        (self.flags)(name).unwrap_or_default()
    }
}

impl Fort {
    /// Splits a fort into its sections.
    pub fn sections(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, FormatError> {
        if data.len() < 2 || data[0] != b'F' {
            return Err(FormatError::new("fort", "not a fort file"));
        }
        let names = SECTIONS.iter().map(|s| s.to_string()).chain((0..TERRITORIES).map(|i| format!("Terr{i:02}")));
        let mut p = 2;
        let mut out = Vec::new();
        for name in names {
            if p + 2 > data.len() {
                break;
            }
            let len = u16::from_le_bytes([data[p], data[p + 1]]) as usize;
            if len < 2 || p + len > data.len() {
                return Err(FormatError::new("fort", format!("section {name} runs past the end")));
            }
            out.push((name, data[p + 2..p + len].to_vec()));
            p += len;
        }
        Ok(out)
    }

    pub fn section(&self, name: &str) -> &[u8] {
        self.sections.iter().find(|(n, _)| n == name).map_or(&[], |(_, b)| b.as_slice())
    }

    /// Reads a fort. `names` are the type names the data knows (their
    /// hashes identify the fort's type codes); `default_names` is the
    /// original's own type order, for forts without a `TypeNames` table;
    /// `flags` gives a type's storage flags.
    pub fn parse(
        data: &[u8],
        names: &[&str],
        default_names: &[&str],
        flags: &dyn Fn(&str) -> Option<TypeFlags>,
    ) -> Result<Fort, FormatError> {
        let mut fort = Fort { sections: Self::sections(data)?, ..Fort::default() };
        // Territories.
        let terr = fort.section("Territory").to_vec();
        for (i, r) in terr.chunks_exact(6).take(TERRITORIES).enumerate() {
            if r[1] & 1 == 0 || r[1] & 2 != 0 {
                continue;
            }
            let shape = r[0] & 0x3F;
            let (w, h, cells) = SHAPES[shape as usize % SHAPES.len()];
            let (cx, cy) = ((r[2] & 15) as i32, (r[2] >> 4) as i32);
            let chunks = (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .filter(|&(x, y)| cells.as_bytes()[(y * w + x) as usize] != b'.')
                .map(|(x, y)| (cx + x, cy + y))
                .collect();
            fort.territories.push(Territory { index: i, shape, rotation: r[0] >> 6, chunk_x: cx, chunk_y: cy, seed: r[3], chunks });
        }
        // Type codes.
        let tn = fort.section("TypeNames");
        let codes: Vec<Option<&str>> = if tn.is_empty() {
            (0..256).map(|c: usize| c.checked_sub(70).and_then(|i| default_names.get(i).copied())).collect()
        } else {
            let n = tn[0] as usize;
            (0..n)
                .map(|i| {
                    let h = tn.get(1 + i * 4..5 + i * 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    h.and_then(|h| names.iter().copied().find(|n| name_hash(n) == h))
                })
                .collect()
        };
        let table = TypeTable { names: codes, flags };
        // Objects: the world's chaff, then each territory's.
        let chaff = fort.section("Chaff").to_vec();
        if !chaff.is_empty() {
            let all: Vec<(i32, i32)> = (0..WORLD_CHUNKS).flat_map(|y| (0..WORLD_CHUNKS).map(move |x| (x, y))).collect();
            if let Err(e) = read_objects(&chaff, &all, None, &table, &mut fort.objects) {
                fort.problems.push(format!("Chaff: {}", e.message));
            }
        }
        for t in fort.territories.clone() {
            let sec = fort.section(&format!("Terr{:02}", t.index)).to_vec();
            if sec.len() > 1 {
                if let Err(e) = read_objects(&sec, &t.chunks, Some(t.index), &table, &mut fort.objects) {
                    fort.problems.push(format!("Terr{:02}: {}", t.index, e.message));
                }
            }
        }
        Ok(fort)
    }
}

fn read_objects(
    data: &[u8],
    chunks: &[(i32, i32)],
    territory: Option<usize>,
    types: &TypeTable,
    out: &mut Vec<FortObject>,
) -> Result<(), FormatError> {
    let mut r = Reader { b: data, p: 0 };
    let version = r.u8()?;
    for &(cx, cy) in chunks {
        if r.p >= data.len() {
            break;
        }
        if r.u8()? != 0x63 {
            return Err(FormatError::new("fort", "bad chunk marker"));
        }
        for _ in 0..r.u16()? {
            read_object(&mut r, version, cx * CHUNK, cy * CHUNK, territory, types, out)?;
        }
    }
    if r.p != data.len() {
        return Err(FormatError::new("fort", format!("{} bytes left over", data.len() - r.p)));
    }
    Ok(())
}

fn read_object(
    r: &mut Reader,
    version: u8,
    bx: i32,
    by: i32,
    territory: Option<usize>,
    types: &TypeTable,
    out: &mut Vec<FortObject>,
) -> Result<(), FormatError> {
    let pos = r.u8()?;
    let code = r.u8()?;
    let (x, y) = (bx + (pos >> 4) as i32, by + (pos & 15) as i32);
    let (name, mut owner) = if code >= 0xF6 {
        ("bridge", 0xFF - code)
    } else if code == 0 {
        if r.u8()? != 0 {
            return Err(FormatError::new("fort", "empty object with data"));
        }
        return Ok(());
    } else {
        (types.name(code).ok_or_else(|| FormatError::new("fort", format!("unknown type code {code}")))?, 0)
    };
    // The 3x3 island marker carries one byte and nothing else.
    if name.eq_ignore_ascii_case("island") {
        r.u8()?;
        out.push(FortObject { type_name: name.into(), x, y, owner: 0, territory, frame: None, selection: None, contents: Vec::new() });
        return Ok(());
    }
    let f = types.flags(name);
    let mut frame = None;
    let mut selection = None;
    if f.save & SAVE_FRAME != 0 {
        frame = Some(r.u8()?);
    }
    if f.save & SAVE_QA != 0 {
        selection = Some(r.u8()? as i32);
    }
    if f.save & SAVE_QB != 0 {
        selection = Some(r.i16()? as i32);
    }
    if f.kind & KIND_BRIDGE != 0 {
        frame = Some(r.u8()?);
    }
    if version >= 2 && f.kind & KIND_FACTORY != 0 {
        r.u8()?; // turn
    }
    if version > 0 && f.kind & OWNED != 0 {
        owner = r.u8()?;
        if !(1..9).contains(&owner) {
            owner = 1;
        }
    }
    if f.kind & NEUTRAL != 0 || name.eq_ignore_ascii_case("noIsland") {
        owner = 0;
    }
    let mut contents = Vec::new();
    if f.save & CONTAINER != 0 {
        read_contents(r, name, types, &mut contents)?;
    }
    // An Obelisk's selection is the type code of the Spell it holds.
    if name.eq_ignore_ascii_case("buried") {
        if let Some(spell) = selection.and_then(|c| types.names.get(c as usize).copied().flatten()) {
            contents.push(spell.to_string());
        }
    }
    out.push(FortObject { type_name: name.into(), x, y, owner, territory, frame, selection, contents });
    Ok(())
}

/// A container's contents.
fn read_contents(r: &mut Reader, holder: &str, types: &TypeTable, out: &mut Vec<String>) -> Result<(), FormatError> {
    let n = r.u8()?;
    for _ in 0..n {
        let code = r.u8()?;
        let name = if code >= 0xF6 { "bridge" } else { types.name(code).ok_or_else(|| FormatError::new("fort", format!("unknown type code {code}")))? };
        let f = types.flags(name);
        if f.save & SAVE_QA != 0 {
            r.u8()?;
        }
        if f.save & SAVE_QB != 0 {
            r.i16()?;
        }
        if f.record_mode == 0 && types.flags(holder).contents_mode == 0 {
            r.u8()?;
        }
        out.push(name.to_string());
        if f.save & CONTAINER != 0 {
            let mut inner = Vec::new();
            read_contents(r, name, types, &mut inner)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_the_original() {
        // `TypeNames` entries of the CD's forts.
        assert_eq!(name_hash("dude"), u32::from_le_bytes(*b"dude"));
        assert_eq!(name_hash(""), 0);
    }

    #[test]
    fn shapes_have_their_sizes() {
        for (w, h, cells) in SHAPES {
            assert_eq!(cells.len() as i32, w * h);
        }
    }
}
