//! `.type` unit/terrain definitions (text, inside `netstorm.tarc`).
//!
//! ```text
//! typename raincannon constructor
//! typeflags createsisland emplacement saveFrame shadow;
//! {
//!     description="Ice Cannon";
//!     maxHitPoints = 600;
//!     range = 28;
//! }
//! L00 : default : "rcannon.gif" #00 : "rcannon.gif" #50;   // N
//! ```
//!
//! The original parser (`RiftType.cpp`) keys each frame line by
//! `(side, orientation, image)`: the first letter of the label is the side,
//! the second letter (or `'P'` when absent) the orientation and the trailing
//! digits the image number. The `.gif` references are build-time provenance
//! only: at run time each type consumes the next bank of `_shapes.shp`, with
//! entry *i* belonging to frame line *i* (see [`crate::shapes`]).

use std::collections::BTreeMap;

use crate::FormatError;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Str(String),
    Ident(String),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            Value::Str(s) | Value::Ident(s) => s.trim().parse().ok(),
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Float(f) => Some(*f as i64),
            Value::Str(s) | Value::Ident(s) => s.trim().parse().ok(),
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) | Value::Ident(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImageRef {
    pub file: String,
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameDef {
    /// Full label as written, e.g. `L00`, `AA01`.
    pub label: String,
    pub side: u8,
    pub orientation: u8,
    pub image: u32,
    /// Lowercase flags such as `default`, `help`, `rim`, `fringe`, `lit`.
    pub flags: Vec<String>,
    pub primary: Option<ImageRef>,
    /// Second image, usually the shadow (`s_*.gif`) or an alternate state.
    pub secondary: Option<ImageRef>,
}

impl FrameDef {
    pub fn has_flag(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x.eq_ignore_ascii_case(f))
    }
}

#[derive(Debug, Clone, Default)]
pub struct TypeDef {
    pub name: String,
    /// Words after the type name (`constructor`, `client`).
    pub modifiers: Vec<String>,
    /// Lowercase `typeflags`.
    pub flags: Vec<String>,
    /// Settings keyed by lowercase name.
    pub settings: BTreeMap<String, Value>,
    pub frames: Vec<FrameDef>,
}

impl TypeDef {
    pub fn has_flag(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x.eq_ignore_ascii_case(f))
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.settings.get(&key.to_ascii_lowercase())
    }
    pub fn int(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(Value::as_i64)
    }
    pub fn float(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Value::as_f64)
    }
    pub fn string(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Value::as_str)
    }
    /// Index of the frame tagged `default` (the original stores it at +0x118).
    pub fn default_frame(&self) -> usize {
        self.frames.iter().position(|f| f.has_flag("default")).unwrap_or(0)
    }
    pub fn find_frame(&self, side: u8, orientation: u8, image: u32) -> Option<usize> {
        self.frames
            .iter()
            .position(|f| f.side == side && f.orientation == orientation && f.image == image)
    }
    /// Frames of a side (the animation set for one facing or one state).
    pub fn side_frames(&self, side: u8) -> Vec<usize> {
        (0..self.frames.len()).filter(|&i| self.frames[i].side == side).collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    Num(String),
    Hash,
    Colon,
    Semi,
    Eq,
    LBrace,
    RBrace,
    Comma,
}

fn tokenize(src: &str) -> Vec<(usize, Tok)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1;
    while i < b.len() {
        let c = b[i];
        match c {
            b'\n' => {
                line += 1;
                i += 1;
            }
            c if c.is_ascii_whitespace() => i += 1,
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 2;
            }
            b'"' => {
                let start = i + 1;
                i += 1;
                while i < b.len() && b[i] != b'"' && b[i] != b'\n' {
                    i += 1;
                }
                out.push((line, Tok::Str(src[start..i.min(b.len())].to_string())));
                i += 1;
            }
            b'#' => {
                out.push((line, Tok::Hash));
                i += 1;
            }
            b':' => {
                out.push((line, Tok::Colon));
                i += 1;
            }
            b';' => {
                out.push((line, Tok::Semi));
                i += 1;
            }
            b'=' => {
                out.push((line, Tok::Eq));
                i += 1;
            }
            b'{' => {
                out.push((line, Tok::LBrace));
                i += 1;
            }
            b'}' => {
                out.push((line, Tok::RBrace));
                i += 1;
            }
            b',' => {
                out.push((line, Tok::Comma));
                i += 1;
            }
            c if c.is_ascii_digit() || ((c == b'-' || c == b'+' || c == b'.') && b.get(i + 1).is_some_and(|n| n.is_ascii_digit() || *n == b'.')) => {
                let start = i;
                i += 1;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                    i += 1;
                }
                out.push((line, Tok::Num(src[start..i].to_string())));
            }
            _ => {
                let start = i;
                while i < b.len()
                    && !b[i].is_ascii_whitespace()
                    && !matches!(b[i], b'"' | b'#' | b':' | b';' | b'=' | b'{' | b'}' | b',')
                    && !(b[i] == b'/' && matches!(b.get(i + 1), Some(b'/') | Some(b'*')))
                {
                    i += 1;
                }
                if i == start {
                    i += 1; // stray byte
                } else {
                    out.push((line, Tok::Word(src[start..i].to_string())));
                }
            }
        }
    }
    out
}

fn parse_number(s: &str) -> Value {
    if let Ok(i) = s.parse::<i64>() {
        return Value::Int(i);
    }
    match s.trim_end_matches(['f', 'F']).parse::<f64>() {
        Ok(f) => Value::Float(f),
        Err(_) => Value::Ident(s.to_string()),
    }
}

fn split_label(label: &str) -> (u8, u8, u32) {
    let letters: String = label.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let digits = &label[letters.len()..];
    let lb = letters.as_bytes();
    let side = lb.first().copied().unwrap_or(b'A').to_ascii_uppercase();
    let orientation = lb.get(1).copied().unwrap_or(b'P').to_ascii_uppercase();
    (side, orientation, digits.parse().unwrap_or(0))
}

/// Parses one `.type` file. Files define exactly one type on the CD, but the
/// parser accepts several for mod convenience.
pub fn parse_types(src: &str) -> Result<Vec<TypeDef>, FormatError> {
    let toks = tokenize(src);
    let mut types = Vec::new();
    let mut i = 0;
    let err = |line: usize, m: &str| FormatError::new("type", format!("line {line}: {m}"));
    while i < toks.len() {
        let (line, ref t) = toks[i];
        match t {
            Tok::Word(w) if w.eq_ignore_ascii_case("typename") => {
                let mut def = TypeDef::default();
                i += 1;
                match toks.get(i) {
                    Some((_, Tok::Word(n))) => def.name = n.clone(),
                    _ => return Err(err(line, "typename without a name")),
                }
                i += 1;
                while let Some((l, Tok::Word(m))) = toks.get(i) {
                    if *l != line || m.eq_ignore_ascii_case("typeflags") {
                        break;
                    }
                    def.modifiers.push(m.to_ascii_lowercase());
                    i += 1;
                }
                types.push(def);
            }
            Tok::Word(w) if w.eq_ignore_ascii_case("typeflags") => {
                let def = types.last_mut().ok_or_else(|| err(line, "typeflags before typename"))?;
                i += 1;
                while let Some((_, t)) = toks.get(i) {
                    match t {
                        Tok::Semi => {
                            i += 1;
                            break;
                        }
                        Tok::LBrace => break,
                        Tok::Word(f) => def.flags.push(f.to_ascii_lowercase()),
                        _ => {}
                    }
                    i += 1;
                }
            }
            Tok::LBrace => {
                let def = types.last_mut().ok_or_else(|| err(line, "settings before typename"))?;
                i += 1;
                while i < toks.len() && toks[i].1 != Tok::RBrace {
                    // key = value ;
                    if let Tok::Word(key) = &toks[i].1 {
                        if toks.get(i + 1).map(|t| &t.1) == Some(&Tok::Eq) {
                            let value = match toks.get(i + 2).map(|t| &t.1) {
                                Some(Tok::Num(n)) => parse_number(n),
                                Some(Tok::Str(s)) => Value::Str(s.clone()),
                                Some(Tok::Word(w)) => Value::Ident(w.clone()),
                                _ => Value::Str(String::new()),
                            };
                            def.settings.insert(key.to_ascii_lowercase(), value);
                            i += 3;
                            continue;
                        }
                    }
                    i += 1;
                }
                i += 1;
            }
            Tok::Word(label) | Tok::Num(label)
                if toks.get(i + 1).map(|t| &t.1) == Some(&Tok::Colon) =>
            {
                let def = types.last_mut().ok_or_else(|| err(line, "frame before typename"))?;
                let (side, orientation, image) = split_label(label);
                let mut frame = FrameDef {
                    label: label.clone(),
                    side,
                    orientation,
                    image,
                    flags: Vec::new(),
                    primary: None,
                    secondary: None,
                };
                i += 2;
                // flags until next colon
                while let Some((_, t)) = toks.get(i) {
                    match t {
                        Tok::Colon => {
                            i += 1;
                            break;
                        }
                        Tok::Semi => break,
                        Tok::Word(f) => frame.flags.push(f.to_ascii_lowercase()),
                        _ => {}
                    }
                    i += 1;
                }
                // up to two image references
                let mut images = Vec::new();
                while let Some((_, t)) = toks.get(i) {
                    match t {
                        Tok::Semi => {
                            i += 1;
                            break;
                        }
                        Tok::Str(file) => {
                            let mut index = 0;
                            if toks.get(i + 1).map(|t| &t.1) == Some(&Tok::Hash) {
                                if let Some((_, Tok::Num(n))) = toks.get(i + 2) {
                                    index = n.parse().unwrap_or(0);
                                }
                                i += 2;
                            }
                            images.push(ImageRef { file: file.clone(), index });
                        }
                        // A line without a terminating semicolon ends at the next label.
                        Tok::Word(_) if toks.get(i + 1).map(|t| &t.1) == Some(&Tok::Colon) => break,
                        _ => {}
                    }
                    i += 1;
                }
                let mut it = images.into_iter();
                frame.primary = it.next();
                frame.secondary = it.next();
                def.frames.push(frame);
            }
            _ => i += 1,
        }
    }
    if types.is_empty() {
        return Err(FormatError::new("type", "no typename found"));
    }
    Ok(types)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cannon() {
        let src = r#"typename raincannon constructor
typeflags createsisland emplacement saveFrame shadow;
{
	description="Ice Cannon";
	maxHitPoints = 600;
	hotFootRatioY = 0.625;
//	hotFootY = 10;
}
L00	: default : "rcannon.gif" #00 : "rcannon.gif" #50;		// N
M01	:         : "rcannon.gif" #10 : "rcannon.gif" #60;
AA01 : rim fringe  : "risle.gif" #17 ;
P00     : help : "b_rcannon.gif" #00 ;
"#;
        let t = &parse_types(src).unwrap()[0];
        assert_eq!(t.name, "raincannon");
        assert_eq!(t.modifiers, vec!["constructor"]);
        assert!(t.has_flag("shadow"));
        assert_eq!(t.int("maxhitpoints"), Some(600));
        assert_eq!(t.float("hotFootRatioY"), Some(0.625));
        assert_eq!(t.string("description"), Some("Ice Cannon"));
        assert!(t.get("hotfooty").is_none());
        assert_eq!(t.frames.len(), 4);
        assert_eq!((t.frames[0].side, t.frames[0].orientation, t.frames[0].image), (b'L', b'P', 0));
        assert_eq!(t.frames[0].secondary.as_ref().unwrap().index, 50);
        assert_eq!((t.frames[2].side, t.frames[2].orientation, t.frames[2].image), (b'A', b'A', 1));
        assert_eq!(t.frames[2].flags, vec!["rim", "fringe"]);
        assert!(t.frames[3].has_flag("help"));
        assert_eq!(t.default_frame(), 0);
    }
}
