//! What a query finds: apps, a sum, a conversion, actions, settings, files,
//! and last a command to run or a search on the web.

use crate::{apps::Catalogue, effect::Effect, index::Index, session::Verb};
use nexus_config::used::Kind;
use nexus_ui::glyph;
use shell_core::calc;
use std::path::Path;

#[derive(Debug, Clone)]
pub enum Picture {
    App(String),
    Symbol(&'static str),
    /// A picture of the file itself.
    Thumb(iced::widget::image::Handle),
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub group: &'static str,
    pub label: String,
    pub detail: String,
    pub picture: Picture,
    pub effect: Effect,
    /// What this is on the list of recently used things.
    pub used: Option<(nexus_config::used::Kind, String)>,
}

/// A query word matches the start of a word, as in the prototype.
pub fn word_match(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with(query)
        || name
            .match_indices(query)
            .any(|(i, _)| name[..i].ends_with([' ', '-', '_', '.']))
}

/// Encode for the query part of a URL.
pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub struct Context<'a> {
    pub apps: &'a Catalogue,
    pub index: Option<&'a Index>,
    pub home: &'a Path,
    pub dark: bool,
    pub dnd: bool,
    /// Whether there is a Settings app to open pages in.
    pub settings_app: bool,
    pub running: Vec<String>,
}

pub fn results(query: &str, cx: &Context) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    let mut out = Vec::new();
    if q.is_empty() {
        return out;
    }
    // The same engine as the Calculator app, so that both agree.
    if let Some(v) = calc::quick(query, &calc::Style::from_env()) {
        out.push(Hit {
            group: "Calculator",
            label: format!("= {}", v.shown),
            detail: "Copy".into(),
            picture: Picture::Symbol(glyph::SUM),
            effect: Effect::Copy(v.copy),
            used: None,
        });
    }
    let mut apps: Vec<_> = cx
        .apps
        .apps
        .iter()
        .filter(|a| word_match(&a.entry.name, &q) || word_match(&a.id, &q))
        .collect();
    // The app of exactly that name is never crowded out, and so stays above
    // the command of the same name.
    apps.sort_by_key(|a| a.entry.name.to_lowercase() != q);
    out.extend(
        apps.into_iter()
            .take(6)
            .map(|a| Hit {
                group: "Apps",
                label: a.entry.name.clone(),
                detail: if cx.running.contains(&a.id) {
                    "Running".into()
                } else {
                    String::new()
                },
                picture: Picture::App(a.id.clone()),
                effect: Effect::Launch(a.id.clone()),
                used: Some((Kind::App, a.id.clone())),
            }),
    );
    let actions = [
        (
            if cx.dark {
                "Turn off dark mode"
            } else {
                "Turn on dark mode"
            },
            Effect::Dark(!cx.dark),
        ),
        (
            if cx.dnd {
                "Turn off do not disturb"
            } else {
                "Turn on do not disturb"
            },
            Effect::Dnd(!cx.dnd),
        ),
        ("Show desktop", Effect::Action("show-desktop".into())),
        ("Open Overview", Effect::Action("overview".into())),
        ("Sleep", Effect::Session(Verb::Sleep)),
        ("Restart", Effect::Session(Verb::Restart)),
        ("Shut down", Effect::Session(Verb::ShutDown)),
        ("Sign out", Effect::Session(Verb::SignOut)),
    ];
    out.extend(
        actions
            .into_iter()
            .filter(|(name, _)| word_match(name, &q))
            .take(4)
            .map(|(name, effect)| Hit {
                group: "Actions",
                label: name.into(),
                detail: String::new(),
                picture: Picture::Symbol(glyph::ACTION),
                effect,
                used: None,
            }),
    );
    if cx.settings_app {
        out.extend(
            nexus_config::pages::search(&q)
                .into_iter()
                .take(4)
                .map(|e| Hit {
                    group: "Settings",
                    label: e.name.into(),
                    detail: nexus_config::pages::page_name(e.page)
                        .unwrap_or_default()
                        .into(),
                    picture: Picture::Symbol(glyph::SLIDERS),
                    effect: Effect::Exec(
                        ["nexus-settings", "--page", e.page, "--row", e.row]
                            .map(String::from)
                            .to_vec(),
                    ),
                    used: Some((Kind::Page, format!("{}:{}", e.page, e.row))),
                }),
        );
    }
    if let Some(index) = cx.index {
        out.extend(index.search(&q, 6).into_iter().map(|f| {
            let parent = f.path.parent().unwrap_or(cx.home);
            let detail = match parent.strip_prefix(cx.home) {
                Ok(p) if p.as_os_str().is_empty() => "Home".into(),
                Ok(p) => p.display().to_string(),
                Err(_) => parent.display().to_string(),
            };
            Hit {
                group: "Files",
                label: f
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                detail,
                picture: Picture::Symbol(file_glyph(&f.path, f.dir)),
                used: Some((Kind::File, f.path.to_string_lossy().into_owned())),
                effect: Effect::OpenPath(f.path),
            }
        }));
    }
    let words = crate::apps::split(query.trim());
    if words
        .first()
        .is_some_and(|p| !p.contains('=') && crate::apps::in_path(p))
    {
        out.push(Hit {
            group: "Run",
            label: query.trim().into(),
            detail: "Command".into(),
            picture: Picture::Symbol(glyph::ACTION),
            effect: Effect::Run(query.trim().into()),
            used: None,
        });
    }
    out.push(Hit {
        group: "Web",
        label: format!("Search the web for \u{201c}{}\u{201d}", query.trim()),
        detail: "Opens the browser".into(),
        picture: Picture::Symbol(glyph::GLOBE),
        effect: Effect::OpenUrl(format!(
            "https://duckduckgo.com/?q={}",
            url_encode(query.trim())
        )),
        used: None,
    });
    out
}

pub fn file_glyph(path: &Path, dir: bool) -> &'static str {
    if dir {
        return glyph::FOLDER;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => glyph::IMAGE,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => glyph::AUDIO,
        _ => glyph::TEXT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_come_in_order() {
        let apps = crate::apps::tests::catalogue(&["foot", "Dark Room"]);
        let cx = Context {
            apps: &apps,
            index: None,
            home: Path::new("/h"),
            dark: false,
            dnd: false,
            settings_app: false,
            running: vec![],
        };
        let groups: Vec<&str> = results("dar", &cx).iter().map(|h| h.group).collect();
        assert_eq!(groups, ["Apps", "Actions", "Web"]);
        assert_eq!(url_encode("a b&c"), "a%20b%26c");
        assert!(results("  ", &cx).is_empty());
    }

    #[test]
    fn an_app_of_that_name_comes_before_the_command() {
        let names = [
            "A test", "B test", "C test", "D test", "E test", "F test", "Test",
        ];
        let apps = crate::apps::tests::catalogue(&names);
        let cx = Context {
            apps: &apps,
            index: None,
            home: Path::new("/h"),
            dark: false,
            dnd: false,
            settings_app: false,
            running: vec![],
        };
        let hits = results("test", &cx);
        assert_eq!(hits[0].label, "Test");
        assert!(
            hits.iter().position(|h| h.group == "Run") > Some(0),
            "the command row follows"
        );
    }
}
