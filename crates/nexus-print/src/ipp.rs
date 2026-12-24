//! The IPP message format (RFC 8010), as much as CUPS and printers use.
//! Everything read here may come from a printer on the network: sizes and
//! counts are limited and text is cleaned before anyone sees it.

/// The largest message that is read.
pub const MAX_MESSAGE: usize = 4 << 20;
const MAX_VALUES: usize = 40_000;
const MAX_GROUPS: usize = 4096;
const MAX_DEPTH: usize = 8;
const MAX_TEXT: usize = 1024;

pub const OPERATION: u8 = 0x01;
pub const JOB: u8 = 0x02;
pub const PRINTER: u8 = 0x04;

pub const INTEGER: u8 = 0x21;
pub const BOOLEAN: u8 = 0x22;
pub const ENUM: u8 = 0x23;
pub const RANGE: u8 = 0x33;
pub const TEXT: u8 = 0x41;
pub const NAME: u8 = 0x42;
pub const KEYWORD: u8 = 0x44;
pub const URI: u8 = 0x45;
pub const CHARSET: u8 = 0x47;
pub const LANGUAGE: u8 = 0x48;
pub const MIME: u8 = 0x49;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i32),
    Bool(bool),
    Str(String),
    Range(i32, i32),
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attr {
    pub name: String,
    pub tag: u8,
    pub values: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub tag: u8,
    pub attrs: Vec<Attr>,
}

impl Group {
    pub fn get(&self, name: &str) -> &[Value] {
        self.attrs
            .iter()
            .find(|a| a.name == name)
            .map_or(&[], |a| &a.values)
    }

    pub fn str(&self, name: &str) -> Option<&str> {
        self.get(name).iter().find_map(|v| match v {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        })
    }

    pub fn strs(&self, name: &str) -> Vec<String> {
        self.get(name)
            .iter()
            .filter_map(|v| match v {
                Value::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn int(&self, name: &str) -> Option<i32> {
        self.get(name).iter().find_map(|v| match v {
            Value::Int(i) => Some(*i),
            _ => None,
        })
    }

    pub fn ints(&self, name: &str) -> Vec<i32> {
        self.get(name)
            .iter()
            .filter_map(|v| match v {
                Value::Int(i) => Some(*i),
                _ => None,
            })
            .collect()
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        self.get(name).iter().find_map(|v| match v {
            Value::Bool(b) => Some(*b),
            _ => None,
        })
    }
}

/// A request or an answer. `code` is the operation or the status.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub code: u16,
    pub id: u32,
    pub groups: Vec<Group>,
}

impl Message {
    pub fn request(operation: u16) -> Self {
        let mut m = Self {
            code: operation,
            id: 1,
            groups: Vec::new(),
        };
        m.add(
            OPERATION,
            "attributes-charset",
            CHARSET,
            Value::Str("utf-8".into()),
        );
        m.add(
            OPERATION,
            "attributes-natural-language",
            LANGUAGE,
            Value::Str("en".into()),
        );
        m
    }

    /// Add a value to the group with this tag, which is made if needed. The
    /// same name again adds to its set.
    pub fn add(&mut self, group: u8, name: &str, tag: u8, value: Value) {
        if self.groups.last().is_none_or(|g| g.tag != group) {
            self.groups.push(Group {
                tag: group,
                attrs: Vec::new(),
            });
        }
        let attrs = &mut self.groups.last_mut().expect("just made").attrs;
        match attrs.last_mut() {
            Some(a) if a.name == name => a.values.push(value),
            _ => attrs.push(Attr {
                name: name.into(),
                tag,
                values: vec![value],
            }),
        }
    }

    pub fn groups_of(&self, tag: u8) -> impl Iterator<Item = &Group> {
        self.groups.iter().filter(move |g| g.tag == tag)
    }

    /// The words an answer gives for its status.
    pub fn status_words(&self) -> String {
        self.groups_of(OPERATION)
            .find_map(|g| g.str("status-message"))
            .unwrap_or("")
            .to_owned()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![2, 0];
        out.extend(self.code.to_be_bytes());
        out.extend(self.id.to_be_bytes());
        for g in &self.groups {
            out.push(g.tag);
            for a in &g.attrs {
                for (i, v) in a.values.iter().enumerate() {
                    let bytes: Vec<u8> = match v {
                        Value::Int(n) => n.to_be_bytes().to_vec(),
                        Value::Bool(b) => vec![u8::from(*b)],
                        Value::Str(s) => s.as_bytes().to_vec(),
                        Value::Range(a, b) => [a.to_be_bytes(), b.to_be_bytes()].concat(),
                        Value::Other => Vec::new(),
                    };
                    let name = if i == 0 { a.name.as_bytes() } else { b"" };
                    out.push(a.tag);
                    out.extend((name.len() as u16).to_be_bytes());
                    out.extend(name);
                    let len = bytes.len().min(u16::MAX as usize);
                    out.extend((len as u16).to_be_bytes());
                    out.extend(&bytes[..len]);
                }
            }
        }
        out.push(0x03);
        out
    }

    /// Read a message; `None` when it is not one or is too large.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_MESSAGE {
            return None;
        }
        let mut r = Reader(bytes);
        r.take(2)?;
        let code = r.u16()?;
        let id = u32::from_be_bytes(r.take(4)?.try_into().ok()?);
        let mut groups: Vec<Group> = Vec::new();
        let (mut values, mut depth) = (0usize, 0usize);
        loop {
            let tag = r.take(1)?[0];
            if tag == 0x03 {
                break;
            }
            if tag < 0x10 {
                if groups.len() >= MAX_GROUPS {
                    return None;
                }
                depth = 0;
                groups.push(Group {
                    tag,
                    attrs: Vec::new(),
                });
                continue;
            }
            let n = r.u16()? as usize;
            let name = r.take(n)?;
            let n = r.u16()? as usize;
            let data = r.take(n)?;
            values += 1;
            if values > MAX_VALUES {
                return None;
            }
            // Collections are skipped whole: nothing here reads them.
            if tag == 0x34 {
                if depth == 0
                    && !name.is_empty()
                    && let Some(g) = groups.last_mut()
                {
                    g.attrs.push(Attr {
                        name: clean(name),
                        tag,
                        values: vec![Value::Other],
                    });
                }
                depth += 1;
                if depth > MAX_DEPTH {
                    return None;
                }
                continue;
            }
            if tag == 0x37 {
                depth = depth.checked_sub(1)?;
                continue;
            }
            if depth > 0 {
                continue;
            }
            let value = value(tag, data);
            let g = groups.last_mut()?;
            if name.is_empty() {
                g.attrs.last_mut()?.values.push(value);
            } else {
                g.attrs.push(Attr {
                    name: clean(name),
                    tag,
                    values: vec![value],
                });
            }
        }
        Some(Self { code, id, groups })
    }
}

fn value(tag: u8, data: &[u8]) -> Value {
    let int = |b: &[u8]| b.try_into().ok().map(i32::from_be_bytes);
    match tag {
        INTEGER | ENUM => int(data).map_or(Value::Other, Value::Int),
        BOOLEAN => data.first().map_or(Value::Other, |b| Value::Bool(*b != 0)),
        RANGE if data.len() == 8 => match (int(&data[..4]), int(&data[4..])) {
            (Some(a), Some(b)) => Value::Range(a, b),
            _ => Value::Other,
        },
        // Text and name with a language: skip the language.
        0x35 | 0x36 => {
            let mut r = Reader(data);
            let text = r.u16().and_then(|n| r.take(n as usize)).and_then(|_| {
                let n = r.u16()?;
                r.take(n as usize)
            });
            text.map_or(Value::Other, |t| Value::Str(clean(t)))
        }
        0x40..=0x5f => Value::Str(clean(data)),
        _ => Value::Other,
    }
}

/// Text without control characters or direction overrides, and not too long.
pub fn clean(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}' | '\u{2029}' => '\u{fffd}',
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '\u{fffd}',
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .take(MAX_TEXT)
        .collect()
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let mut m = Message::request(2);
        m.add(
            OPERATION,
            "printer-uri",
            URI,
            Value::Str("ipp://x/y".into()),
        );
        m.add(JOB, "copies", INTEGER, Value::Int(3));
        m.add(JOB, "page-ranges", RANGE, Value::Range(1, 2));
        m.add(JOB, "page-ranges", RANGE, Value::Range(4, 4));
        m.add(JOB, "x", BOOLEAN, Value::Bool(true));
        let back = Message::decode(&m.encode()).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.groups[1].get("page-ranges").len(), 2);
    }

    #[test]
    fn hostile_answers_are_refused_or_cleaned() {
        assert_eq!(Message::decode(b""), None);
        assert_eq!(Message::decode(&[2, 0, 0, 0, 0, 0, 0, 1]), None);
        // A value longer than the message.
        let bad = [2, 0, 0, 0, 0, 0, 0, 1, 4, 0x41, 0, 1, b'a', 0xff, 0xff, 3];
        assert_eq!(Message::decode(&bad), None);
        // A value before any group.
        let bad = [2, 0, 0, 0, 0, 0, 0, 1, 0x41, 0, 1, b'a', 0, 1, b'b', 3];
        assert_eq!(Message::decode(&bad), None);
        // Collections without end.
        let mut bad = vec![2, 0, 0, 0, 0, 0, 0, 1, 4];
        for _ in 0..50 {
            bad.extend([0x34, 0, 0, 0, 0]);
        }
        bad.push(3);
        assert_eq!(Message::decode(&bad), None);
        assert_eq!(Message::decode(&vec![0; MAX_MESSAGE + 1]), None);
        assert_eq!(clean(b"a\x1b[2J\nb\xe2\x80\xae"), "a\u{fffd}[2J b\u{fffd}");
        assert_eq!(clean(&[b'a'; 5000]).len(), MAX_TEXT);
    }

    #[test]
    fn noise_never_panics() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for round in 0..20_000 {
            let mut bytes = vec![2, 0, 0, 0, 0, 0, 0, 1, 4];
            for _ in 0..(round % 90) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                bytes.push((seed % 0x50) as u8);
            }
            let _ = Message::decode(&bytes);
        }
    }
}
