//! Technical Help: the CD's Windows Help files (`help/README.HLP`, which
//! jumps into `HELP.HLP`, `VENDOR.HLP` and `VOCAB.HLP`) shown in the
//! game's page window.
//!
//! The original's Help menu ran `techHelpExe` on `techHelpFile` (`setup.cfg`:
//! `\help\help.exe \help\readme.hlp`): the Windows 95
//! help viewer, which opened on the Contents of `README.CNT`. Windows no
//! longer ships that viewer, so the port reads the files
//! ([`ns_formats::winhelp`]) and lays their topics out as pages: the
//! Contents first ("Help Topics: NetStorm"), then a topic per page with its
//! jumps as links and its pictures.

use bevy::prelude::Color;
use ns_formats::winhelp::{HelpFile, Link};

use crate::markup::{Button, Doc, Line, LineKind, LINK, TEXT};
use crate::sprites::Sprites;

/// The file the Help menu opens.
pub const START: &str = "readme.hlp";
/// Link targets: `hlp:<file>` (its Contents) or `hlp:<file>:<hash>`.
const PREFIX: &str = "hlp:";

/// A page target: the file and, for a topic, its context hash.
pub fn parse_target(target: &str) -> Option<(String, Option<i32>)> {
    let rest = target.strip_prefix(PREFIX)?;
    match rest.split_once(':') {
        Some((f, h)) => Some((f.to_ascii_lowercase(), h.parse().ok())),
        None => Some((rest.to_ascii_lowercase(), None)),
    }
}

fn target(file: &str, hash: i32) -> String {
    format!("{PREFIX}{}:{hash}", file.to_ascii_lowercase())
}

fn buttons() -> Vec<Button> {
    vec![
        Button { label: "Help Topics".into(), action: "Tell".into(), target: format!("{PREFIX}{START}") },
        Button { label: "Close".into(), action: "Close".into(), target: String::new() },
    ]
}

fn line(kind: LineKind, spans: Vec<(String, Color, bool)>, link: Option<String>) -> Line {
    Line { kind, spans, icon: None, link, inline: Vec::new() }
}

fn gap() -> Line {
    line(LineKind::Gap, Vec::new(), None)
}

/// The page for a target.
pub fn doc(sprites: &Sprites, file: &str, hash: Option<i32>) -> Doc {
    let missing = |what: String| Doc { title: "Technical Help".into(), lines: vec![line(LineKind::Body, vec![(what, TEXT, false)], None)], buttons: buttons(), ..Doc::default() };
    let Some(help) = sprites.help_file(file) else {
        return missing(format!("The help file help/{} is not on this disc.", file.to_uppercase()));
    };
    match hash {
        None => contents(sprites, file, &help),
        Some(h) => match help.topic(h) {
            Some(i) => topic(sprites, file, &help, i),
            None => missing("This topic is not in the help file.".into()),
        },
    }
}

/// The Contents tab: the `.CNT` file's books and topics.
fn contents(sprites: &Sprites, file: &str, help: &HelpFile) -> Doc {
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let cnt = sprites.data.vfs.read(&format!("help/{stem}.cnt")).map(|b| b.iter().map(|&c| c as char).collect::<String>()).unwrap_or_default();
    let mut lines = Vec::new();
    for raw in cnt.lines() {
        let raw = raw.trim();
        if raw.starts_with(':') || raw.is_empty() {
            continue;
        }
        let Some((level, rest)) = raw.split_once(' ') else { continue };
        let level: usize = level.parse().unwrap_or(1);
        let indent = "    ".repeat(level.saturating_sub(1));
        match rest.split_once('=') {
            None => {
                lines.push(line(LineKind::Heading, vec![(format!("{indent}{rest}"), TEXT, true)], None));
            }
            Some((title, ctx)) => {
                let ctx = ctx.split('>').next().unwrap_or(ctx);
                let (ctx, in_file) = ctx.split_once('@').map_or((ctx, file.to_string()), |(c, f)| (c, f.to_ascii_lowercase()));
                let hash = ns_formats::winhelp::context_hash(ctx.trim());
                let ok = sprites.help_file(&in_file).is_some_and(|h| h.topic(hash).is_some());
                let link = ok.then(|| target(&in_file, hash));
                lines.push(line(LineKind::Body, vec![(format!("{indent}{title}"), if ok { LINK } else { TEXT }, false)], link));
            }
        }
    }
    if lines.is_empty() {
        for (i, t) in help.topics.iter().enumerate() {
            let link = help.topic_hash(i).map(|h| target(file, h));
            lines.push(line(LineKind::Body, vec![(t.title.clone(), if link.is_some() { LINK } else { TEXT }, false)], link));
        }
    }
    Doc { title: format!("Help Topics: {}", help.title), lines, buttons: buttons(), ..Doc::default() }
}

/// One topic: its lines with their fonts, jumps and pictures.
fn topic(sprites: &Sprites, file: &str, help: &HelpFile, i: usize) -> Doc {
    let t = &help.topics[i];
    let mut lines: Vec<Line> = Vec::new();
    let mut skipped_title = false;
    for l in &t.lines {
        if let Some(n) = l.picture {
            lines.push(Line { kind: LineKind::Body, spans: Vec::new(), icon: Some((format!("@hlp:{file}"), n.to_string())), link: None, inline: Vec::new() });
            continue;
        }
        let text: String = l.spans.iter().map(|s| s.text.as_str()).collect();
        if text.trim().is_empty() {
            if lines.last().is_some_and(|l| l.kind != LineKind::Gap) {
                lines.push(gap());
            }
            continue;
        }
        // The topic's own heading repeats its title.
        if !skipped_title && lines.is_empty() {
            let (a, b) = (text.trim().trim_end_matches('?').to_ascii_lowercase(), t.title.trim().trim_end_matches('?').to_ascii_lowercase());
            if a.starts_with(&b) || b.starts_with(&a) {
                skipped_title = true;
                continue;
            }
        }
        let mut link = None;
        let mut spans = Vec::new();
        for s in &l.spans {
            let font = help.fonts.get(s.font as usize);
            let reach = s.link.as_ref().and_then(|k| resolve(sprites, file, k));
            if link.is_none() {
                link = reach.clone();
            }
            let symbol = font.is_some_and(|f| f.face.to_ascii_lowercase().contains("wingdings"));
            let text = if symbol { s.text.replace('è', " > ") } else { s.text.clone() };
            // Jumps in the link colour; the page's dark text colours read
            // as white on the marble.
            let color = if reach.is_some() { LINK } else { TEXT };
            spans.push((text, color, font.is_some_and(|f| f.bold)));
        }
        let heading = l.spans.iter().all(|s| help.fonts.get(s.font as usize).is_some_and(|f| f.half_points >= 24));
        lines.push(line(if heading { LineKind::Heading } else { LineKind::Body }, spans, link));
    }
    while lines.first().is_some_and(|l| l.kind == LineKind::Gap) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.kind == LineKind::Gap) {
        lines.pop();
    }
    Doc { title: t.title.clone(), lines, buttons: buttons(), ..Doc::default() }
}

/// The target of a jump, when its file and topic are on the disc (jumps
/// into Windows' own `windows.hlp` are not).
fn resolve(sprites: &Sprites, file: &str, k: &Link) -> Option<String> {
    let f = k.file.as_deref().map_or_else(|| file.to_string(), str::to_ascii_lowercase);
    sprites.help_file(&f)?.topic(k.hash)?;
    Some(target(&f, k.hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        assert_eq!(parse_target("hlp:README.HLP"), Some(("readme.hlp".into(), None)));
        assert_eq!(parse_target(&target("Help.hlp", -5)), Some(("help.hlp".into(), Some(-5))));
        assert_eq!(parse_target("other"), None);
    }
}
