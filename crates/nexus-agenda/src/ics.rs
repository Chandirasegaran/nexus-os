//! iCalendar text (RFC 5545) as a tree that keeps every line it does not
//! understand, so saving a file never loses what another program wrote.

/// One content line: `NAME;params:value`, value still escaped.
#[derive(Debug, Clone, PartialEq)]
pub struct Prop {
    pub name: String,
    /// Raw, without the leading `;`.
    pub params: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Component {
    pub name: String,
    pub props: Vec<Prop>,
    pub children: Vec<Component>,
}

/// Larger files are refused.
pub const MAX_BYTES: usize = 8_000_000;
const MAX_DEPTH: usize = 8;

impl Prop {
    pub fn new(name: &str, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            params: String::new(),
            value: value.into(),
        }
    }

    pub fn param(&self, key: &str) -> Option<String> {
        split_outside_quotes(&self.params, ';').find_map(|p| {
            let (k, v) = p.split_once('=')?;
            k.eq_ignore_ascii_case(key)
                .then(|| v.trim_matches('"').to_owned())
        })
    }

    pub fn text(&self) -> String {
        unescape(&self.value)
    }
}

fn split_outside_quotes(s: &str, sep: char) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    s.split(move |c| {
        if c == '"' {
            quoted = !quoted;
        }
        c == sep && !quoted
    })
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(c) => out.push(c),
            None => out.push('\\'),
        }
    }
    out
}

fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        match (raw.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ if raw.is_empty() => {}
            _ => lines.push(raw.to_owned()),
        }
    }
    lines
}

fn line(text: &str) -> Option<Prop> {
    let mut quoted = false;
    let mut semi = None;
    for (i, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted && semi.is_none() => semi = Some(i),
            ':' if !quoted => {
                let (name, params) = match semi {
                    Some(s) => (&text[..s], &text[s + 1..i]),
                    None => (&text[..i], ""),
                };
                return Some(Prop {
                    name: name.trim_start_matches('\u{feff}').to_ascii_uppercase(),
                    params: params.into(),
                    value: text[i + 1..].into(),
                });
            }
            _ => {}
        }
    }
    None
}

/// The first `VCALENDAR` of the file.
pub fn parse(text: &str) -> Result<Component, &'static str> {
    if text.len() > MAX_BYTES {
        return Err("The file is too large");
    }
    let mut stack: Vec<Component> = Vec::new();
    for l in unfold(text) {
        let Some(p) = line(&l) else { continue };
        match p.name.as_str() {
            "BEGIN" => {
                if stack.len() >= MAX_DEPTH {
                    return Err("The file is damaged");
                }
                let name = p.value.trim().to_ascii_uppercase();
                if stack.is_empty() && name != "VCALENDAR" {
                    return Err("Not a calendar file");
                }
                stack.push(Component {
                    name,
                    ..Component::default()
                });
            }
            "END" => {
                let done = stack.pop().ok_or("The file is damaged")?;
                if done.name != p.value.trim().to_ascii_uppercase() {
                    return Err("The file is damaged");
                }
                match stack.last_mut() {
                    Some(parent) => parent.children.push(done),
                    None => return Ok(done),
                }
            }
            _ => match stack.last_mut() {
                Some(c) => c.props.push(p),
                None => return Err("Not a calendar file"),
            },
        }
    }
    Err("Not a calendar file")
}

fn fold(out: &mut String, line: &str) {
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out.push_str("\r\n");
}

impl Component {
    pub fn named(name: &str) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// An empty calendar of ours.
    pub fn calendar() -> Self {
        let mut c = Self::named("VCALENDAR");
        c.props = vec![
            Prop::new("VERSION", "2.0"),
            Prop::new("PRODID", "-//NexusOS//Calendar//EN"),
        ];
        c
    }

    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> {
        self.props.iter().filter(move |p| p.name == name)
    }

    /// Replace every `name` by `new` at the place of the first, or add it.
    pub fn set(&mut self, name: &str, new: Option<Prop>) {
        let at = self.props.iter().position(|p| p.name == name);
        self.props.retain(|p| p.name != name);
        if let Some(new) = new {
            let at = at.unwrap_or(self.props.len()).min(self.props.len());
            self.props.insert(at, new);
        }
    }

    pub fn set_text(&mut self, name: &str, text: &str) {
        // Unchanged words keep their parameters (language and the like).
        if self.prop(name).map(Prop::text).unwrap_or_default() == text {
            return;
        }
        self.set(name, (!text.is_empty()).then(|| Prop::new(name, escape(text))));
    }

    pub fn write(&self) -> String {
        let mut out = String::new();
        self.write_into(&mut out);
        out
    }

    fn write_into(&self, out: &mut String) {
        fold(out, &format!("BEGIN:{}", self.name));
        for p in &self.props {
            let sep = if p.params.is_empty() { "" } else { ";" };
            fold(out, &format!("{}{sep}{}:{}", p.name, p.params, p.value));
        }
        for c in &self.children {
            c.write_into(out);
        }
        fold(out, &format!("END:{}", self.name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OTHER: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Work\r\nBEGIN:VTIMEZONE\r\nTZID:Europe/Paris\r\nBEGIN:STANDARD\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:1\r\nSUMMARY;LANGUAGE=en:Team\\, weekly\r\nATTENDEE;CN=\"A;B: C\":mailto:a@example.org\r\nDESCRIPTION:one\\ntwo and a very long line that goes on and on and on and o\r\n n past the fold é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn what_is_not_understood_stays() {
        let c = parse(OTHER).unwrap();
        let e = &c.children[1];
        assert_eq!(e.prop("SUMMARY").unwrap().text(), "Team, weekly");
        assert_eq!(e.prop("ATTENDEE").unwrap().param("cn").unwrap(), "A;B: C");
        assert!(e.prop("DESCRIPTION").unwrap().text().starts_with("one\ntwo"));
        let again = c.write();
        assert_eq!(parse(&again).unwrap(), c);
        assert!(again.split("\r\n").all(|l| l.len() <= 75));
    }

    #[test]
    fn words_round_trip() {
        let s = "a;b,c\\d\ne";
        assert_eq!(unescape(&escape(s)), s);
        let mut c = parse(OTHER).unwrap();
        c.children[1].set_text("SUMMARY", "Team, weekly");
        assert_eq!(c.children[1].prop("SUMMARY").unwrap().params, "LANGUAGE=en");
        c.children[1].set_text("SUMMARY", "");
        assert!(c.children[1].prop("SUMMARY").is_none());
    }

    #[test]
    fn junk_is_refused_not_a_crash() {
        for junk in [
            "",
            "hello",
            "BEGIN:VEVENT\nEND:VEVENT",
            "BEGIN:VCALENDAR\nEND:VEVENT",
            "END:VCALENDAR",
            &"BEGIN:VCALENDAR\n".repeat(100),
        ] {
            assert!(parse(junk).is_err(), "{junk:.40}");
        }
    }
}
