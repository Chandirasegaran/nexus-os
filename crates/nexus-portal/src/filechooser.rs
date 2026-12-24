//! `org.freedesktop.impl.portal.FileChooser`: OpenFile, SaveFile, SaveFiles.

use crate::frontend::{self, Asking, CANCELLED, FAILED, OK, Options, Results, lock, value};
use nexus_portal::asker;
use nexus_portal::picker::{
    Choice, Filter, FilterKind, FilterRule, MAX_BUTTON, MAX_CHOICES, MAX_FILES, MAX_FILTERS,
    MAX_IPC_BYTES, MAX_LABEL, MAX_OPTIONS, MAX_PATTERN, MAX_RULES, MAX_TITLE, PickerAnswer,
    PickerMode, PickerRequest, clean_text, file_uri, path_from_bytes, sanitize_file_name,
    sanitize_folder_bytes, sanitize_parent_window, sanitize_save_name,
};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use zbus::{
    ObjectServer,
    message::Header,
    zvariant::{Array, ObjectPath, Structure, Value},
};

pub struct FileChooser;

fn parse_bytes(v: &Value<'_>) -> Option<Vec<u8>> {
    let arr: &Array<'_> = v.downcast_ref().ok()?;
    let mut out = Vec::with_capacity(arr.len().min(4096));
    for item in arr.iter().take(4097) {
        let b: u8 = item.downcast_ref().ok()?;
        out.push(b);
    }
    Some(out)
}

fn parse_files(v: &Value<'_>) -> Vec<Vec<u8>> {
    let Ok(arr) = v.downcast_ref::<Array<'_>>() else {
        return Vec::new();
    };
    arr.iter()
        .take(MAX_FILES)
        .filter_map(parse_bytes)
        .filter_map(|b| sanitize_file_name(&b))
        .collect()
}

fn parse_filter(v: &Value<'_>) -> Option<Filter> {
    let s: &Structure<'_> = v.downcast_ref().ok()?;
    let fields = s.fields();
    let raw_name: &str = fields.first()?.downcast_ref().ok()?;
    let rules_arr: &Array<'_> = fields.get(1)?.downcast_ref().ok()?;
    let mut rules = Vec::new();
    for item in rules_arr.iter().take(MAX_RULES) {
        let Ok(rule) = item.downcast_ref::<Structure<'_>>() else {
            continue;
        };
        let rf = rule.fields();
        let Ok(kind_num) = rf.first().map(|v| v.downcast_ref::<u32>()).transpose() else {
            continue;
        };
        let Some(kind) = kind_num.and_then(|n| match n {
            0 => Some(FilterKind::Glob),
            1 => Some(FilterKind::Mime),
            _ => None,
        }) else {
            continue;
        };
        let Some(pat) = rf.get(1).and_then(|v| v.downcast_ref::<&str>().ok()) else {
            continue;
        };
        let pattern = clean_text(pat, MAX_PATTERN);
        if !pattern.is_empty() {
            rules.push(FilterRule { kind, pattern });
        }
    }
    let name = clean_text(raw_name, MAX_LABEL);
    let name = if name.is_empty() {
        "Files".into()
    } else {
        name
    };
    Some(Filter { name, rules })
}

fn parse_filters(options: &Options<'_>) -> (Vec<Filter>, Option<usize>) {
    let mut filters = options
        .get("filters")
        .and_then(|v| v.downcast_ref::<Array<'_>>().ok())
        .map(|arr| {
            arr.iter()
                .take(MAX_FILTERS)
                .filter_map(parse_filter)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let current = options.get("current_filter").and_then(parse_filter);
    let idx = match current {
        Some(wanted) => {
            if let Some(pos) = filters.iter().position(|f| *f == wanted) {
                Some(pos)
            } else if filters.len() < MAX_FILTERS {
                filters.push(wanted);
                Some(filters.len() - 1)
            } else {
                None
            }
        }
        None => (!filters.is_empty()).then_some(0),
    };
    (filters, idx)
}

fn parse_choice(v: &Value<'_>) -> Option<Choice> {
    let s: &Structure<'_> = v.downcast_ref().ok()?;
    let f = s.fields();
    let id = clean_text(f.first()?.downcast_ref::<&str>().ok()?, MAX_LABEL);
    let label = clean_text(f.get(1)?.downcast_ref::<&str>().ok()?, MAX_LABEL);
    if id.is_empty() || label.is_empty() {
        return None;
    }
    let opts_arr: &Array<'_> = f.get(2)?.downcast_ref().ok()?;
    let mut options = Vec::new();
    for item in opts_arr.iter().take(MAX_OPTIONS) {
        let Ok(opt) = item.downcast_ref::<Structure<'_>>() else {
            continue;
        };
        let of = opt.fields();
        let (Some(oid), Some(olabel)) = (
            of.first().and_then(|v| v.downcast_ref::<&str>().ok()),
            of.get(1).and_then(|v| v.downcast_ref::<&str>().ok()),
        ) else {
            continue;
        };
        let (oid, olabel) = (clean_text(oid, MAX_LABEL), clean_text(olabel, MAX_LABEL));
        if !oid.is_empty() && !olabel.is_empty() {
            options.push((oid, olabel));
        }
    }
    let init = clean_text(f.get(3)?.downcast_ref::<&str>().ok()?, MAX_LABEL);
    let selected = if options.is_empty() {
        if init == "true" { "true" } else { "false" }.to_owned()
    } else if options.iter().any(|(oid, _)| *oid == init) {
        init
    } else {
        options[0].0.clone()
    };
    Some(Choice {
        id,
        label,
        options,
        selected,
    })
}

fn parse_choices(options: &Options<'_>) -> Vec<Choice> {
    options
        .get("choices")
        .and_then(|v| v.downcast_ref::<Array<'_>>().ok())
        .map(|arr| {
            arr.iter()
                .take(MAX_CHOICES)
                .filter_map(parse_choice)
                .collect()
        })
        .unwrap_or_default()
}

fn folder_from_options(options: &Options<'_>) -> (Option<Vec<u8>>, Option<String>) {
    let mut folder = options
        .get("current_folder")
        .and_then(parse_bytes)
        .and_then(|b| sanitize_folder_bytes(&b));
    let mut file_name = None;
    if let Some(raw_file) = options.get("current_file").and_then(parse_bytes)
        && let Some(clean_file) = sanitize_folder_bytes(&raw_file)
    {
        let p = path_from_bytes(&clean_file);
        if let Some(parent) = p.parent().and_then(|d| {
            use std::os::unix::ffi::OsStrExt;
            sanitize_folder_bytes(d.as_os_str().as_bytes())
        }) {
            folder = Some(parent);
        }
        if let Some(name) = p.file_name() {
            let s = sanitize_save_name(&name.to_string_lossy());
            if !s.is_empty() {
                file_name = Some(s);
            }
        }
    }
    (folder, file_name)
}

fn app_key_of(who: &asker::Asker) -> String {
    let raw = if !who.app_id.is_empty() {
        &who.app_id
    } else {
        &who.name
    };
    let clean = clean_text(raw, MAX_LABEL);
    if clean.is_empty() {
        "program".into()
    } else {
        clean
    }
}

fn build_request(
    mode: PickerMode,
    who: &asker::Asker,
    parent_window: &str,
    title: &str,
    default_title: &str,
    default_accept: &str,
    options: &Options<'_>,
) -> PickerRequest {
    let (filters, current_filter) = parse_filters(options);
    let (current_folder, _) = folder_from_options(options);
    let title = clean_text(title, MAX_TITLE);
    let accept = frontend::option_str(options, "accept_label")
        .map(|s| clean_text(&s, MAX_BUTTON))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_accept.to_owned());
    PickerRequest {
        mode,
        app_key: app_key_of(who),
        app_name: clean_text(&who.name, MAX_LABEL),
        parent_window: sanitize_parent_window(parent_window),
        title: if title.is_empty() {
            default_title.to_owned()
        } else {
            title
        },
        accept_label: accept,
        current_folder,
        filters,
        current_filter,
        choices: parse_choices(options),
    }
}

async fn run_picker(asking: &Asking, request: &PickerRequest) -> Option<PickerAnswer> {
    let json = serde_json::to_vec(request).ok()?;
    let asking = asking.clone();
    blocking::unblock(move || {
        let program = std::env::current_exe()
            .ok()?
            .with_file_name("nexus-portal-files");
        let mut child = Command::new(program)
            .arg("--standalone")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .inspect_err(|err| eprintln!("cannot open file picker: {err}"))
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&json);
        }
        let mut out = child.stdout.take()?;
        *lock(&asking) = Some(child);
        let mut answer = Vec::new();
        let _ = out
            .by_ref()
            .take(MAX_IPC_BYTES as u64)
            .read_to_end(&mut answer);
        let status = lock(&asking).take()?.wait().ok()?;
        if !status.success() {
            return None;
        }
        let line = std::str::from_utf8(&answer).ok()?.lines().next()?;
        serde_json::from_str::<PickerAnswer>(line).ok()
    })
    .await
}

fn build_results(had_choices: bool, answer: PickerAnswer) -> Results {
    let mut results = Results::new();
    let uris: Vec<String> = answer.paths.iter().map(|p| file_uri(p)).collect();
    if let Some(v) = value(uris) {
        results.insert("uris", v);
    }
    if had_choices && let Some(v) = value(answer.choices) {
        results.insert("choices", v);
    }
    if let Some(filter) = answer.current_filter {
        let rules: Vec<(u32, String)> = filter
            .rules
            .into_iter()
            .map(|r| {
                let kind = match r.kind {
                    FilterKind::Glob => 0,
                    FilterKind::Mime => 1,
                };
                (kind, r.pattern)
            })
            .collect();
        if let Some(v) = value((filter.name, rules)) {
            results.insert("current_filter", v);
        }
    }
    results
}

async fn handle_request(
    server: &ObjectServer,
    bus: &zbus::Connection,
    header: &Header<'_>,
    handle: &ObjectPath<'_>,
    request: PickerRequest,
) -> (u32, Results) {
    if !frontend::from_portal(bus, header).await {
        return (FAILED, Results::new());
    }
    let had_choices = !request.choices.is_empty();
    let answer = frontend::with_request(server, handle, async |asking| {
        run_picker(&asking, &request).await
    })
    .await;
    match answer {
        Some(ans) if !ans.paths.is_empty() => (OK, build_results(had_choices, ans)),
        _ => (CANCELLED, Results::new()),
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    #[allow(clippy::too_many_arguments)]
    async fn open_file(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let who = asker::identify(bus, app_id, handle.as_str()).await;
        let multiple = frontend::option_bool(&options, "multiple");
        let directory = frontend::option_bool(&options, "directory");
        let default_title = if directory {
            "Choose a folder"
        } else if multiple {
            "Choose files"
        } else {
            "Choose a file"
        };
        let default_accept = if directory { "Select" } else { "Open" };
        let req = build_request(
            PickerMode::OpenFile {
                multiple,
                directory,
            },
            &who,
            parent_window,
            title,
            default_title,
            default_accept,
            &options,
        );
        handle_request(server, bus, &header, &handle, req).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn save_file(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let who = asker::identify(bus, app_id, handle.as_str()).await;
        let (_, from_file) = folder_from_options(&options);
        let name = frontend::option_str(&options, "current_name")
            .map(|s| sanitize_save_name(&s))
            .filter(|s| !s.is_empty())
            .or(from_file)
            .unwrap_or_default();
        let req = build_request(
            PickerMode::SaveFile { current_name: name },
            &who,
            parent_window,
            title,
            "Save file",
            "Save",
            &options,
        );
        handle_request(server, bus, &header, &handle, req).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn save_files(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let who = asker::identify(bus, app_id, handle.as_str()).await;
        let files = options.get("files").map(parse_files).unwrap_or_default();
        let req = build_request(
            PickerMode::SaveFiles { files },
            &who,
            parent_window,
            title,
            "Save files",
            "Save",
            &options,
        );
        handle_request(server, bus, &header, &handle, req).await
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_filters_choices_and_files_from_options() {
        let mut opts = Options::new();
        let filters_val = Value::from(vec![
            ("Images", vec![(0u32, "*.png"), (1u32, "image/jpeg")]),
            ("Bad\u{202e}", vec![(99u32, "ignore"), (0u32, "*.txt")]),
        ]);
        let cur_val = Value::from(("Images", vec![(0u32, "*.png"), (1u32, "image/jpeg")]));
        let choices_val = Value::from(vec![
            ("ro", "Open read-only", Vec::<(&str, &str)>::new(), "true"),
            (
                "enc",
                "Encoding",
                vec![("utf8", "UTF-8"), ("latin1", "Latin-1")],
                "utf8",
            ),
        ]);
        let files_val = Value::from(vec![b"one.txt\0".to_vec(), b"../evil".to_vec()]);
        opts.insert("filters", filters_val);
        opts.insert("current_filter", cur_val);
        opts.insert("choices", choices_val);
        opts.insert("files", files_val);
        let (filters, current) = parse_filters(&opts);
        assert_eq!(filters.len(), 2);
        assert_eq!(current, Some(0));
        assert_eq!(filters[1].rules.len(), 1);
        let choices = parse_choices(&opts);
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].selected, "true");
        assert_eq!(choices[1].selected, "utf8");
        assert_eq!(parse_files(opts.get("files").unwrap()), vec![b"one.txt"]);
    }

    #[test]
    fn builds_percent_encoded_results() {
        let ans = PickerAnswer {
            paths: vec![b"/tmp/a\xffb.txt".to_vec()],
            current_filter: Some(Filter {
                name: "Text".into(),
                rules: vec![FilterRule {
                    kind: FilterKind::Glob,
                    pattern: "*.txt".into(),
                }],
            }),
            choices: vec![("ro".into(), "true".into())],
        };
        let res = build_results(true, ans);
        let uris: Vec<String> = res
            .get("uris")
            .unwrap()
            .try_clone()
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(uris, vec!["file:///tmp/a%FFb.txt"]);
        assert!(res.contains_key("choices"));
        assert!(res.contains_key("current_filter"));
    }
}
