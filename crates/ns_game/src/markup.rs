//! NetStorm's small HTML dialect, used by the help file (`d/help.english`),
//! the mission briefings (`d/<mission>.english`) and `d/tell.english`.
//!
//! Supported, as the original `StyleText` renderer understood it:
//! `<h2>`, `<p>`, `<br>`, `<b>`, `<i>`, `<q>` (quotation), `<c>` (a key or
//! command), `<a name="...">` anchors, `<a href="#...">` links, `<info>` (the
//! unit's statistics), `<!"type.frame">` inline pictures,
//! `<?{global.flag}> ... </?>` conditionals, the `~` colour codes (`~y`
//! yellow, `~r` red, `~w` white, `~l` link blue, `~i` highlight, `~.` reset,
//! `~[Itype.frame]` pictures) and `$Button=Label,Action,Target` lines.
//!
//! The front-end pages add `$Menu=Label,Action,Target` (a column of
//! buttons in the page), `$Checked=Label,Action,Target,Done,Enabled` (a
//! campaign mission: checked once won, playable once the one before it is
//! won), `$Timeout=Seconds,Action,Target` and `<$Config,Name=Value>`, which
//! sets a saved value when the page is shown (`DoneTutorial1=1`).

use bevy::prelude::Color;

pub const TEXT: Color = Color::srgb(1.0, 1.0, 1.0);
pub const LINK: Color = Color::srgb(0.55, 0.75, 1.0);
pub const KEY: Color = Color::srgb(0.91, 0.84, 0.39);
/// `~y` and `~r`: the game's `colorYellow` and `colorRed` (see `gump::YELLOW`).
pub const YELLOW: Color = Color::srgb_u8(239, 188, 45);
pub const RED: Color = Color::srgb_u8(255, 0, 0);
/// Placeholder for an inline picture while a line is being built.
const INLINE_MARK: char = '\u{E000}';

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineKind {
    Heading,
    Body,
    Quote,
    /// An empty line between paragraphs.
    Gap,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub kind: LineKind,
    pub spans: Vec<(String, Color, bool)>,
    /// A picture at the start of the line, as (type, frame label).
    pub icon: Option<(String, String)>,
    /// The first link on the line; clicking the line follows it.
    pub link: Option<String>,
    /// Pictures inside the line (type, frame), each after this many
    /// characters, in order.
    pub inline: Vec<(String, String, usize)>,
}

impl Line {
    fn new(kind: LineKind) -> Self {
        Self { kind, spans: Vec::new(), icon: None, link: None, inline: Vec::new() }
    }
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.0.as_str()).collect()
    }
    fn is_empty(&self) -> bool {
        self.icon.is_none() && self.spans.iter().all(|s| s.0.trim().is_empty())
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Button {
    pub label: String,
    pub action: String,
    pub target: String,
}

/// A `$Menu` or `$Checked` entry.
#[derive(Clone, PartialEq, Debug)]
pub struct MenuEntry {
    pub label: String,
    pub action: String,
    pub target: String,
    /// `$Checked`: whether it is checked; `None` for a `$Menu`.
    pub checked: Option<bool>,
    pub enabled: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Doc {
    pub title: String,
    pub lines: Vec<Line>,
    pub buttons: Vec<Button>,
    pub menu: Vec<MenuEntry>,
    /// `$Timeout`: after this many seconds, this action.
    pub timeout: Option<(f64, Button)>,
    /// `<$Config,Name=Value>` settings.
    pub config: Vec<(String, String)>,
}

/// Whether a substituted flag value is set: not empty, not `0`, and not a
/// placeholder nobody filled in.
pub fn is_set(v: &str) -> bool {
    let v = v.trim();
    !v.is_empty() && v != "0" && !v.starts_with('{')
}

/// The text of `<a name="anchor">` up to the next anchor that is not stacked
/// directly on it. Anchors are matched without case.
pub fn section<'a>(src: &'a str, anchor: &str) -> Option<&'a str> {
    let lower = src.to_ascii_lowercase();
    let key = format!("<a name=\"{}\">", anchor.to_ascii_lowercase());
    let start = lower.find(&key)? + key.len();
    // Skip further anchors stacked on this one.
    let mut body = start;
    loop {
        let rest = lower[body..].trim_start();
        if rest.starts_with("<a name=") {
            let skip = lower.len() - rest.len();
            body = skip + rest.find('>')? + 1;
        } else {
            break;
        }
    }
    let end = lower[body..].find("<a name=").map(|i| body + i).unwrap_or(src.len());
    Some(&src[body..end])
}

/// Parses a page. `flag` answers `<?{global.name}>` conditionals and `info`
/// supplies the lines that replace `<info>`.
pub fn parse(src: &str, flag: &dyn Fn(&str) -> bool, info: &dyn Fn() -> Vec<String>) -> Doc {
    let mut doc = Doc::default();
    let mut p = Parser { lines: Vec::new(), cur: Line::new(LineKind::Body), color: TEXT, bold: false, quote: false, heading: false, link: None };
    // Conditionals first: drop the bodies whose flag is false.
    let src = conditionals(src, flag);
    // `<$Command,...>` tags act when the page is shown; only `$Config` is
    // kept.
    let mut plain = String::with_capacity(src.len());
    let mut rest = src.as_str();
    while let Some(i) = rest.find("<$") {
        plain.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('>') else {
            rest = "";
            break;
        };
        let tag = &rest[i + 2..i + end];
        if let Some(kv) = tag.strip_prefix("Config,") {
            if let Some((k, v)) = kv.split_once('=') {
                doc.config.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        rest = &rest[i + end + 1..];
    }
    plain.push_str(rest);
    let fields = |rest: &str, n: usize| -> Vec<String> {
        // `&#44;`: a comma inside a field (labels the viewer builds).
        let mut v: Vec<String> = rest.splitn(n, ',').map(|f| f.trim().replace("&#44;", ",")).collect();
        v.resize(n, String::new());
        v
    };
    for raw in plain.lines() {
        let t = raw.trim();
        if let Some(rest) = t.strip_prefix("$Menu=") {
            let f = fields(rest, 3);
            doc.menu.push(MenuEntry { label: f[0].clone(), action: f[1].clone(), target: f[2].clone(), checked: None, enabled: true });
            continue;
        }
        if let Some(rest) = t.strip_prefix("$Checked=") {
            let f = fields(rest, 5);
            doc.menu.push(MenuEntry {
                label: f[0].clone(),
                action: f[1].clone(),
                target: f[2].clone(),
                checked: Some(is_set(&f[3])),
                enabled: is_set(&f[4]),
            });
            continue;
        }
        if let Some(rest) = t.strip_prefix("$Timeout=") {
            let f = fields(rest, 3);
            if let Ok(secs) = f[0].parse::<f64>() {
                doc.timeout = Some((secs, Button { label: String::new(), action: f[1].clone(), target: f[2].clone() }));
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("$Button=").or_else(|| t.strip_prefix("$ButtonInstant=")) {
            let mut it = rest.splitn(3, ',');
            let label = it.next().unwrap_or("").trim().to_string();
            let action = it.next().unwrap_or("").trim().to_string();
            let target = it.next().unwrap_or("").trim().to_string();
            doc.buttons.push(Button { label, action, target });
            continue;
        }
        if t.starts_with('$') || t.starts_with("//") {
            continue;
        }
        p.feed(raw, info);
        p.text(" ");
    }
    p.flush();
    let mut lines: Vec<Line> = Vec::new();
    for l in p.lines {
        if l.kind == LineKind::Gap {
            if lines.last().is_none_or(|x| x.kind == LineKind::Gap || x.kind == LineKind::Heading) {
                continue;
            }
        } else if l.is_empty() {
            continue;
        }
        lines.push(l);
    }
    while lines.last().is_some_and(|l| l.kind == LineKind::Gap) {
        lines.pop();
    }
    if let Some(i) = lines.iter().position(|l| l.kind == LineKind::Heading) {
        doc.title = lines[i].text().trim().to_string();
        lines.remove(i);
        while lines.first().is_some_and(|l| l.kind == LineKind::Gap) {
            lines.remove(0);
        }
    }
    doc.lines = lines;
    doc
}

fn conditionals(src: &str, flag: &dyn Fn(&str) -> bool) -> String {
    let mut out = String::new();
    let mut rest = src;
    // `<?{name}>` keeps its body when the flag is set, `<?!{name}>` when not.
    while let Some(i) = rest.find("<?") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let (negate, after) = match after.strip_prefix('!') {
            Some(a) => (true, a),
            None => (false, after),
        };
        let Some(after) = after.strip_prefix('{') else {
            out.push_str("<?");
            rest = &rest[i + 2..];
            continue;
        };
        let Some(close) = after.find("}>") else {
            rest = after;
            break;
        };
        let name = after[..close].trim().trim_start_matches("global.");
        let body = &after[close + 2..];
        let end = body.find("</?>").unwrap_or(body.len());
        if flag(name) != negate {
            out.push_str(&body[..end]);
        }
        rest = body.get(end + 4..).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// Replaces `{name}` placeholders (`{param.1}`, `{version}`, ...); unknown
/// names and conditionals (`<?{name}>`) are left alone.
pub fn substitute(src: &str, value: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let in_cond = out.ends_with("<?") || out.ends_with("<?!");
        let after = &rest[i + 1..];
        // The closing brace, past any nested `{...}`
        // (`{@tell.tip{tipNumber}|...}`).
        let mut depth = 0;
        let close = after.char_indices().find(|&(_, c)| {
            match c {
                '{' => depth += 1,
                '}' if depth == 0 => return true,
                '}' => depth -= 1,
                _ => {}
            }
            false
        });
        match close.map(|(j, _)| j) {
            Some(j) if !in_cond => {
                let key = substitute(&after[..j], value);
                match value(&key) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('{');
                        out.push_str(&after[..=j]);
                    }
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

struct Parser {
    lines: Vec<Line>,
    cur: Line,
    color: Color,
    bold: bool,
    quote: bool,
    heading: bool,
    link: Option<String>,
}

impl Parser {
    fn flush(&mut self) {
        let kind = if self.heading {
            LineKind::Heading
        } else if self.quote {
            LineKind::Quote
        } else {
            LineKind::Body
        };
        let mut l = std::mem::replace(&mut self.cur, Line::new(kind));
        l.kind = if l.kind == LineKind::Gap { LineKind::Body } else { l.kind };
        // Collapse runs of spaces.
        for s in &mut l.spans {
            let mut t = String::with_capacity(s.0.len());
            let mut space = false;
            for ch in s.0.chars() {
                let ws = ch.is_whitespace();
                if !(ws && space) {
                    t.push(if ws { ' ' } else { ch });
                }
                space = ws;
            }
            s.0 = t;
        }
        if let Some(first) = l.spans.first_mut() {
            first.0 = first.0.trim_start().to_string();
        }
        if let Some(last) = l.spans.last_mut() {
            last.0 = last.0.trim_end().to_string();
        }
        let mut seen = 0;
        let mut k = 0;
        for sp in &mut l.spans {
            let mut kept = String::with_capacity(sp.0.len());
            for ch in sp.0.chars() {
                if ch == INLINE_MARK {
                    if let Some(inl) = l.inline.get_mut(k) {
                        inl.2 = seen;
                    }
                    k += 1;
                } else {
                    kept.push(ch);
                    seen += 1;
                }
            }
            sp.0 = kept;
        }
        if !l.is_empty() {
            self.lines.push(l);
        }
    }

    fn gap(&mut self) {
        self.flush();
        self.lines.push(Line::new(LineKind::Gap));
    }

    fn text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let color = if self.link.is_some() { LINK } else { self.color };
        let bold = self.bold || self.heading;
        match self.cur.spans.last_mut() {
            Some(last) if last.1 == color && last.2 == bold => last.0.push_str(s),
            _ => self.cur.spans.push((s.to_string(), color, bold)),
        }
        if self.link.is_some() && self.cur.link.is_none() {
            self.cur.link = self.link.clone();
        }
    }

    fn image(&mut self, spec: &str) {
        let spec = spec.trim_matches('"');
        let (ty, frame) = spec.split_once('.').unwrap_or((spec, "0"));
        if self.cur.is_empty() && self.cur.icon.is_none() {
            self.cur.icon = Some((ty.to_string(), frame.to_string()));
        } else {
            // Marked in the text; `flush` turns the mark into an offset once
            // the spaces are collapsed.
            self.cur.inline.push((ty.to_string(), frame.to_string(), 0));
            self.text(&INLINE_MARK.to_string());
        }
    }

    fn tilde(&mut self, code: char) {
        self.color = match code {
            'y' => YELLOW,
            'r' => RED,
            'w' => TEXT,
            'l' => LINK,
            'i' => KEY,
            '.' => TEXT,
            _ => self.color,
        };
    }

    fn feed(&mut self, line: &str, info: &dyn Fn() -> Vec<String>) {
        let mut rest = line;
        while !rest.is_empty() {
            let lt = rest.find('<');
            let tl = rest.find('~');
            let next = match (lt, tl) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => {
                    self.text(rest);
                    return;
                }
            };
            self.text(&rest[..next]);
            rest = &rest[next..];
            if rest.starts_with('~') {
                if let Some(r) = rest.strip_prefix("~[") {
                    let end = r.find(']').unwrap_or(r.len());
                    // `~[Itype.frame]`: a picture.
                    if let Some(spec) = r[..end].strip_prefix('I') {
                        self.image(spec);
                    }
                    rest = r.get(end + 1..).unwrap_or("");
                } else {
                    let mut ch = rest[1..].chars();
                    if let Some(c) = ch.next() {
                        self.tilde(c);
                    }
                    rest = ch.as_str();
                }
                continue;
            }
            // A tag.
            let Some(end) = rest.find('>') else {
                self.text(rest);
                return;
            };
            let tag = &rest[1..end];
            rest = &rest[end + 1..];
            let lower = tag.trim().to_ascii_lowercase();
            if let Some(img) = tag.strip_prefix('!') {
                self.image(img);
                continue;
            }
            if let Some(code) = lower.strip_prefix('~') {
                if let Some(c) = code.chars().next() {
                    self.tilde(c);
                }
                continue;
            }
            match lower.as_str() {
                "p" | "/p" => self.gap(),
                "br" | "br/" => self.flush(),
                "b" | "c" => {
                    self.bold = true;
                    if lower == "c" {
                        self.color = KEY;
                    }
                }
                "/b" => self.bold = false,
                "/c" => {
                    self.bold = false;
                    self.color = TEXT;
                }
                "i" | "/i" => {}
                "q" => {
                    self.flush();
                    self.quote = true;
                    self.cur.kind = LineKind::Quote;
                }
                "/q" => {
                    self.flush();
                    self.quote = false;
                    self.cur.kind = LineKind::Body;
                    self.gap();
                }
                "h2" | "h1" | "h3" => {
                    self.flush();
                    self.heading = true;
                    self.cur.kind = LineKind::Heading;
                }
                "/h2" | "/h1" | "/h3" => {
                    self.flush();
                    self.heading = false;
                    self.cur.kind = LineKind::Body;
                }
                "info" => {
                    self.flush();
                    for l in info() {
                        self.text(&l);
                        self.flush();
                    }
                    self.gap();
                }
                "/a" => self.link = None,
                _ if lower.starts_with("a href=") => {
                    let target = tag[7..].trim().trim_matches('"').trim_start_matches('#');
                    let target = target.split('"').next().unwrap_or(target).trim_start_matches('#').to_string();
                    self.link = Some(target);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_nested_names() {
        let value = |k: &str| match k {
            "tipNumber" => Some("5".to_string()),
            "@tell.tip5|none" => Some("Use F5".to_string()),
            _ => None,
        };
        assert_eq!(substitute("A {@tell.tip{tipNumber}|none}. <?{tipNumber}>x</?> {other}", &value), "A Use F5. <?{tipNumber}>x</?> {other}");
    }

    #[test]
    fn parses_help_markup() {
        let src = r##"<a name="one">
<a name="two">
<h2>Title</h2>
<q>"A saying."</q>
<p>
Hello <c>F3</c> and <a href="#other">a link</a>.
<br>
<!"mana.4"> - Wind<br>
<?{inMission}>Mission only<br></?><?!{inMission}>Battle only<br></?>
$Button=OK,DoNothing,0
<a name="three">
Not here."##;
        let body = section(src, "ONE").unwrap();
        assert!(!body.contains("Not here"));
        let doc = parse(body, &|f| f == "inMission", &Vec::new);
        assert_eq!(doc.title, "Title");
        assert_eq!(doc.buttons, vec![Button { label: "OK".into(), action: "DoNothing".into(), target: "0".into() }]);
        let texts: Vec<String> = doc.lines.iter().map(|l| l.text()).collect();
        assert!(texts.contains(&"\"A saying.\"".to_string()), "{texts:?}");
        let hello = doc.lines.iter().find(|l| l.text().starts_with("Hello")).unwrap();
        assert_eq!(hello.link.as_deref(), Some("other"));
        assert!(hello.spans.iter().any(|s| s.0 == "F3" && s.1 == KEY && s.2));
        let wind = doc.lines.iter().find(|l| l.text().contains("Wind")).unwrap();
        assert_eq!(wind.icon, Some(("mana".into(), "4".into())));
        let sym = parse("<p>\n   The   symbol is <!\"mana.5\">.", &|_| false, &Vec::new);
        assert_eq!(sym.lines[0].inline, vec![("mana".into(), "5".into(), 14)]);
        let two = parse("<p>\nA lit icon <!\"mana.7\">\nmeans yes.  A gray icon <!\"mana.3\"> means no.", &|_| false, &Vec::new);
        assert_eq!(two.lines[0].inline, vec![("mana".into(), "7".into(), 11), ("mana".into(), "3".into(), 35)]);
        assert_eq!(two.lines[0].text(), "A lit icon  means yes. A gray icon  means no.");
        assert_eq!(sym.lines[0].text(), "The symbol is .");
        assert!(texts.iter().any(|t| t == "Mission only"));
        let off = parse(body, &|_| false, &Vec::new);
        assert!(!off.lines.iter().any(|l| l.text() == "Mission only"));
        assert!(off.lines.iter().any(|l| l.text() == "Battle only"));
        assert!(!texts.iter().any(|t| t == "Battle only"));
        let sub = substitute("<?{param.2}>Hi {param.1}{x}</?>", &|k| (k == "param.1").then(|| "Bob".to_string()));
        assert_eq!(sub, "<?{param.2}>Hi Bob{x}</?>");
    }
}
