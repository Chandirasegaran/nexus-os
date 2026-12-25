//! A program's menu, as `com.canonical.dbusmenu` sends it, cut to limits.

use crate::{Icon, clip, icon};
use std::{collections::HashMap, path::PathBuf};
use zbus::zvariant::{OwnedValue, Value};

/// Deepest submenu, most lines of one menu, most letters of one line.
pub const DEPTH: u8 = 5;
pub const MOST: usize = 200;
pub const LABEL: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Toggle {
    /// A tick, or not.
    Check(bool),
    /// One of a set of choices.
    Radio(bool),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub id: i32,
    pub label: String,
    pub separator: bool,
    pub enabled: bool,
    pub toggle: Option<Toggle>,
    pub icon: Option<Icon>,
    /// Such as `Ctrl+Q`.
    pub shortcut: String,
    /// It opens another list, which is `children`.
    pub submenu: bool,
    pub children: Vec<Entry>,
}

/// One node on the wire: id, properties, children.
pub type Node = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn text<'a>(map: &'a HashMap<String, OwnedValue>, key: &str) -> Option<&'a str> {
    match inner(map.get(key)?) {
        Value::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn number(map: &HashMap<String, OwnedValue>, key: &str) -> Option<i64> {
    match inner(map.get(key)?) {
        Value::I32(n) => Some((*n).into()),
        Value::U32(n) => Some((*n).into()),
        _ => None,
    }
}

fn flag(map: &HashMap<String, OwnedValue>, key: &str, default: bool) -> bool {
    match map.get(key).map(|v| inner(v)) {
        Some(Value::Bool(b)) => *b,
        _ => default,
    }
}

/// Through any number of variants around a value.
fn inner<'a>(value: &'a Value<'a>) -> &'a Value<'a> {
    let mut at = value;
    while let Value::Value(v) = at {
        at = v;
    }
    at
}

/// `_Open` is Open; `__` is one underscore.
pub fn label(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '_' {
            out.push(c);
        } else if chars.peek() == Some(&'_') {
            out.push('_');
            chars.next();
        }
    }
    clip(&out, LABEL)
}

fn shortcut(value: &Value<'_>) -> String {
    let Value::Array(presses) = inner(value) else {
        return String::new();
    };
    let Some(Value::Array(keys)) = presses.iter().next() else {
        return String::new();
    };
    let words: Vec<String> = keys
        .iter()
        .take(5)
        .filter_map(|k| match k {
            Value::Str(s) => Some(match s.as_str() {
                "Control" => "Ctrl".to_owned(),
                "Super" => "Win".to_owned(),
                s => {
                    let mut c = s.chars();
                    let first = c.next().map(|f| f.to_uppercase().to_string());
                    clip(&format!("{}{}", first.unwrap_or_default(), c.as_str()), 12)
                }
            }),
            _ => None,
        })
        .collect();
    words.join("+")
}

struct Walk<'a> {
    left: usize,
    data_dirs: &'a [PathBuf],
    theme: Option<&'a str>,
}

impl Walk<'_> {
    fn children(&mut self, values: &[OwnedValue], depth: u8) -> Vec<Entry> {
        let mut out: Vec<Entry> = Vec::new();
        for value in values {
            if self.left == 0 {
                break;
            }
            let Value::Structure(node) = inner(value) else {
                continue;
            };
            let [Value::I32(id), Value::Dict(props), Value::Array(kids)] = node.fields() else {
                continue;
            };
            let props: HashMap<String, OwnedValue> = props
                .iter()
                .filter_map(|(k, v)| match k {
                    Value::Str(k) => Some((k.to_string(), v.try_to_owned().ok()?)),
                    _ => None,
                })
                .collect();
            let kids: Vec<OwnedValue> = kids
                .iter()
                .take(MOST)
                .filter_map(|v| v.try_to_owned().ok())
                .collect();
            if let Some(entry) = self.entry(*id, &props, &kids, depth) {
                // No two lines in a row, and none at the top.
                if entry.separator && out.last().is_none_or(|l| l.separator) {
                    continue;
                }
                out.push(entry);
            }
        }
        if out.last().is_some_and(|l| l.separator) {
            out.pop();
        }
        out
    }

    fn entry(
        &mut self,
        id: i32,
        props: &HashMap<String, OwnedValue>,
        kids: &[OwnedValue],
        depth: u8,
    ) -> Option<Entry> {
        if !flag(props, "visible", true) || self.left == 0 {
            return None;
        }
        self.left -= 1;
        if text(props, "type") == Some("separator") {
            return Some(Entry {
                id,
                separator: true,
                ..Entry::default()
            });
        }
        let on = number(props, "toggle-state") == Some(1);
        let toggle = match text(props, "toggle-type") {
            Some("checkmark") => Some(Toggle::Check(on)),
            Some("radio") => Some(Toggle::Radio(on)),
            _ => None,
        };
        let icon = match props.get("icon-data").map(|v| inner(v)) {
            Some(Value::Array(a)) if a.len() <= 1 << 18 => {
                let bytes: Vec<u8> = a
                    .iter()
                    .filter_map(|v| match v {
                        Value::U8(b) => Some(*b),
                        _ => None,
                    })
                    .collect();
                icon::png(&bytes)
            }
            _ => None,
        }
        .or_else(|| icon::find(text(props, "icon-name")?, self.theme, self.data_dirs));
        let submenu = text(props, "children-display") == Some("submenu") || !kids.is_empty();
        let children = if submenu && depth < DEPTH {
            self.children(kids, depth + 1)
        } else {
            Vec::new()
        };
        Some(Entry {
            id,
            label: label(text(props, "label").unwrap_or_default()),
            separator: false,
            enabled: flag(props, "enabled", true),
            toggle,
            icon,
            shortcut: props
                .get("shortcut")
                .map_or_else(String::new, |v| shortcut(v)),
            submenu: submenu && depth < DEPTH,
            children,
        })
    }
}

/// The lines of the menu under `root`.
pub fn read(root: &Node, theme: Option<&str>, data_dirs: &[PathBuf]) -> Vec<Entry> {
    Walk {
        left: MOST,
        data_dirs,
        theme,
    }
    .children(&root.2, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{Array, Dict, Signature, StructureBuilder};

    fn node(id: i32, props: &[(&str, Value<'static>)], kids: Vec<OwnedValue>) -> OwnedValue {
        let mut dict = Dict::new(&Signature::Str, &Signature::Variant);
        for (k, v) in props {
            dict.append(
                Value::from((*k).to_owned()),
                Value::Value(Box::new(v.try_clone().unwrap())),
            )
            .unwrap();
        }
        let mut list = Array::new(&Signature::Variant);
        for k in kids {
            list.append(Value::Value(Box::new(Value::from(k)))).unwrap();
        }
        let s = StructureBuilder::new()
            .append_field(Value::I32(id))
            .append_field(Value::Dict(dict))
            .append_field(Value::Array(list))
            .build()
            .unwrap();
        OwnedValue::try_from(Value::Structure(s)).unwrap()
    }

    fn root(kids: Vec<OwnedValue>) -> Node {
        (0, HashMap::new(), kids)
    }

    fn word(s: &'static str) -> Value<'static> {
        Value::from(s)
    }

    #[test]
    fn lines_states_and_submenus_are_read() {
        let sub = node(
            5,
            &[
                ("label", word("_More")),
                ("children-display", word("submenu")),
            ],
            vec![node(6, &[("label", word("In"))], vec![])],
        );
        let lines = read(
            &root(vec![
                node(1, &[("type", word("separator"))], vec![]),
                node(
                    2,
                    &[
                        ("label", word("A__b _c")),
                        ("toggle-type", word("checkmark")),
                        ("toggle-state", Value::I32(1)),
                    ],
                    vec![],
                ),
                node(3, &[("type", word("separator"))], vec![]),
                node(3, &[("type", word("separator"))], vec![]),
                node(
                    4,
                    &[("label", word("off")), ("enabled", Value::Bool(false))],
                    vec![],
                ),
                node(
                    9,
                    &[("label", word("unseen")), ("visible", Value::Bool(false))],
                    vec![],
                ),
                sub,
                node(7, &[("type", word("separator"))], vec![]),
            ]),
            None,
            &[],
        );
        let labels: Vec<_> = lines.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["A_b c", "", "off", "More"]);
        assert_eq!(lines[0].toggle, Some(Toggle::Check(true)));
        assert!(lines[1].separator && !lines[2].enabled);
        assert!(lines[3].submenu);
        assert_eq!(lines[3].children[0].label, "In");
    }

    #[test]
    fn a_menu_too_long_or_deep_is_cut() {
        let many = (0..1000)
            .map(|i| node(i, &[("label", word("x"))], vec![]))
            .collect();
        assert_eq!(read(&root(many), None, &[]).len(), MOST);
        let mut deep = node(100, &[("label", word("leaf"))], vec![]);
        for i in 0..20 {
            deep = node(i, &[("label", word("d"))], vec![deep]);
        }
        let mut lines = read(&root(vec![deep]), None, &[]);
        let mut depth = 0;
        while let Some(first) = lines.into_iter().next() {
            depth += 1;
            lines = first.children;
        }
        assert_eq!(depth, DEPTH);
        let long = node(1, &[("label", Value::from("y".repeat(5000)))], vec![]);
        assert_eq!(
            read(&root(vec![long]), None, &[])[0].label.chars().count(),
            LABEL + 1
        );
    }

    #[test]
    fn shortcuts_read_as_keys() {
        let mut keys = Array::new(&Signature::Str);
        keys.append(word("Control")).unwrap();
        keys.append(word("q")).unwrap();
        let mut presses = Array::new(keys.signature());
        presses.append(Value::Array(keys)).unwrap();
        assert_eq!(shortcut(&Value::Array(presses)), "Ctrl+Q");
    }
}
