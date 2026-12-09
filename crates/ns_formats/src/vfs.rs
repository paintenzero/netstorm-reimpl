//! Layered virtual file system.
//!
//! Lookup order for a path such as `d/raincannon.type`:
//! 1. mod directories, last added wins (plain files, no obfuscation);
//! 2. loose files under the game directory (`<root>/d/raincannon.type`);
//! 3. `netstorm.tarc` (and any other `*.tarc` in the root).
//!
//! The original engine also merged loose files with `*.tarc` catalogues
//! (`ns_load_archive_catalog`), so mods use the same mechanism.

use std::path::{Path, PathBuf};

use crate::taff::{normalize, TaffArchive};
use crate::FormatError;

#[derive(Debug, Default)]
pub struct Vfs {
    root: Option<PathBuf>,
    mods: Vec<PathBuf>,
    archives: Vec<TaffArchive>,
}

impl Vfs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mounts an original NetStorm installation or CD directory.
    pub fn mount_game_dir(&mut self, root: impl AsRef<Path>) -> Result<(), FormatError> {
        let root = root.as_ref().to_path_buf();
        if !root.join("d").is_dir() && !root.join("netstorm.tarc").is_file() {
            return Err(FormatError::new(
                "vfs",
                format!("{} does not look like a NetStorm directory (no d/ or netstorm.tarc)", root.display()),
            ));
        }
        let mut tarcs: Vec<PathBuf> = std::fs::read_dir(&root)
            .map_err(|e| FormatError::new("vfs", e.to_string()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("tarc")))
            .collect();
        tarcs.sort();
        for t in tarcs {
            let data = std::fs::read(&t).map_err(|e| FormatError::new("vfs", format!("{}: {e}", t.display())))?;
            self.archives.push(TaffArchive::parse(data)?);
        }
        self.root = Some(root);
        Ok(())
    }

    pub fn mount_archive(&mut self, archive: TaffArchive) {
        self.archives.push(archive);
    }

    /// Adds a mod directory on top of everything mounted so far.
    pub fn mount_mod_dir(&mut self, dir: impl AsRef<Path>) {
        self.mods.push(dir.as_ref().to_path_buf());
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    fn find_case_insensitive(base: &Path, rel: &str) -> Option<PathBuf> {
        let mut cur = base.to_path_buf();
        for part in rel.split('/') {
            let direct = cur.join(part);
            if direct.exists() {
                cur = direct;
                continue;
            }
            let found = std::fs::read_dir(&cur)
                .ok()?
                .filter_map(|e| e.ok())
                .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?;
            cur = found.path();
        }
        cur.is_file().then_some(cur)
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let rel = normalize(path);
        for m in self.mods.iter().rev() {
            if let Some(p) = Self::find_case_insensitive(m, &rel) {
                return std::fs::read(p).ok();
            }
        }
        if let Some(root) = &self.root {
            if let Some(p) = Self::find_case_insensitive(root, &rel) {
                return std::fs::read(p).ok();
            }
        }
        self.archives.iter().rev().find_map(|a| a.read(&rel))
    }

    /// Whether a loose file (in a mod directory or the game directory)
    /// exists, without reading it: for large files such as the intro movie.
    pub fn has_file(&self, path: &str) -> bool {
        let rel = normalize(path);
        self.mods.iter().chain(&self.root).any(|m| Self::find_case_insensitive(m, &rel).is_some())
    }

    pub fn read_text(&self, path: &str) -> Option<String> {
        // The CD's text is Windows-1252; map bytes 0x80..0xFF through Latin-1,
        // which covers every character the shipped scripts use.
        self.read(path).map(|b| b.iter().map(|&c| c as char).collect())
    }

    /// All paths known to the archives and mod directories (lowercase).
    pub fn list(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .archives
            .iter()
            .flat_map(|a| a.entries().map(|e| e.name.to_ascii_lowercase()))
            .collect();
        for m in &self.mods {
            walk(m, m, &mut out);
        }
        out.sort();
        out.dedup();
        out
    }
}

fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(base, &p, out);
        } else if let Ok(rel) = p.strip_prefix(base) {
            out.push(rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase());
        }
    }
}
