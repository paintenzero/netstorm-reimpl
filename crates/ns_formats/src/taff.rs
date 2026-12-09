//! `netstorm.tarc`: the "TAFF v0.2" archive that holds unit definitions,
//! mission scripts, mission maps and palettes.
//!
//! Layout (all little-endian), confirmed against `play/tarc.py` and the CD:
//!
//! ```text
//! 0x00  "TAFF v0.2\x1a" + 6 zero bytes
//! 0x10  u32 version (2), u32 count, u32 flags (2), u32 offsets_at (44),
//!       u32 names_at, u32 names_len, u32 payload_at
//! 0x2c  u32[count] record offsets, relative to names_at
//! ....  records: u32 payload_offset, u32 size, NUL-terminated path
//! ....  payload, each entry XOR-obfuscated with the key "mydoghasfleas"
//! ```

use std::collections::BTreeMap;

use crate::FormatError;

const MAGIC: &[u8; 16] = b"TAFF v0.2\x1a\0\0\0\0\0\0";
const XOR_KEY: &[u8] = b"mydoghasfleas";

#[derive(Debug, Clone)]
pub struct TaffEntry {
    /// Path as stored, with `/` separators and no leading slash (e.g. `d/raincannon.type`).
    pub name: String,
    pub offset: usize,
    pub size: usize,
}

#[derive(Debug, Clone)]
pub struct TaffArchive {
    data: Vec<u8>,
    payload: usize,
    /// Keyed by lowercase path.
    entries: BTreeMap<String, TaffEntry>,
}

/// The archive's reversible obfuscation (XOR with a repeating 13-byte key).
pub fn xor_transform(data: &mut [u8]) {
    for (i, b) in data.iter_mut().enumerate() {
        *b ^= XOR_KEY[i % XOR_KEY.len()];
    }
}

fn u32_at(d: &[u8], at: usize) -> Result<usize, FormatError> {
    d.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
        .ok_or_else(|| FormatError::new("taff", format!("truncated at {at:#x}")))
}

impl TaffArchive {
    pub fn parse(data: Vec<u8>) -> Result<Self, FormatError> {
        if data.len() < 44 || &data[..16] != MAGIC {
            return Err(FormatError::new("taff", "not a TAFF v0.2 archive"));
        }
        let count = u32_at(&data, 20)?;
        let offsets_at = u32_at(&data, 28)?;
        let names_at = u32_at(&data, 32)?;
        let payload = u32_at(&data, 40)?;
        if payload > data.len() || names_at > payload {
            return Err(FormatError::new("taff", "invalid directory bounds"));
        }
        let mut entries = BTreeMap::new();
        for i in 0..count {
            let record = names_at + u32_at(&data, offsets_at + i * 4)?;
            let offset = u32_at(&data, record)?;
            let size = u32_at(&data, record + 4)?;
            let name_end = data[record + 8..payload]
                .iter()
                .position(|&b| b == 0)
                .ok_or_else(|| FormatError::new("taff", "unterminated entry name"))?;
            let raw = &data[record + 8..record + 8 + name_end];
            let name = String::from_utf8_lossy(raw).replace('\\', "/");
            let name = name.trim_start_matches('/').to_string();
            if payload + offset + size > data.len() {
                return Err(FormatError::new("taff", format!("entry {name} out of bounds")));
            }
            entries.insert(name.to_ascii_lowercase(), TaffEntry { name, offset, size });
        }
        Ok(Self { data, payload, entries })
    }

    pub fn entries(&self) -> impl Iterator<Item = &TaffEntry> {
        self.entries.values()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.entries.contains_key(&normalize(path))
    }

    /// Returns the de-obfuscated bytes of an entry.
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let e = self.entries.get(&normalize(path))?;
        let start = self.payload + e.offset;
        let mut out = self.data[start..start + e.size].to_vec();
        xor_transform(&mut out);
        Some(out)
    }
}

pub(crate) fn normalize(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches('/').to_ascii_lowercase()
}
