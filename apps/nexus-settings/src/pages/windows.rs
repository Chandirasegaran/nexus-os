use super::{Fx, State};
use crate::rows::{Group, Row, Value, group};

/// What a hot corner can do: the action's name and ours.
const ACTIONS: [(&str, &str); 8] = [
    ("none", "Nothing"),
    ("overview", "Overview"),
    ("start", "Start menu"),
    ("search", "Search"),
    ("show-desktop", "Show desktop"),
    ("notifications", "Notifications"),
    ("quick-settings", "Quick settings"),
    ("lock", "Lock screen"),
];

const CORNERS: [(&str, &str, &str, &str); 4] = [
    ("corner-top-left", "top_left", "Top left corner", "overview"),
    ("corner-top-right", "top_right", "Top right corner", "none"),
    (
        "corner-bottom-left",
        "bottom_left",
        "Bottom left corner",
        "none",
    ),
    (
        "corner-bottom-right",
        "bottom_right",
        "Bottom right corner",
        "show-desktop",
    ),
];

pub fn groups(s: &State) -> Vec<Group> {
    let windows = vec![
        Row::toggle("snap", "Snap to edges", s.get_bool("windows", "snap", true))
            .help("Drag a window to an edge or corner to fit it there."),
        Row::slider(
            "gap",
            "Gap between windows",
            s.get_number("windows", "gap", 12.0) as u32,
            0,
            32,
            4,
            " px",
        )
        .help("Around snapped windows."),
        Row::toggle(
            "join",
            "Join new workspaces",
            s.get_bool("windows", "join", false),
        )
        .help("Their windows share the space without overlapping."),
    ];
    let names: Vec<String> = ACTIONS.iter().map(|a| a.1.to_owned()).collect();
    let corners = CORNERS
        .iter()
        .map(|(id, key, name, default)| {
            let now = s.get_str("hot_corners", key, default);
            let at = ACTIONS.iter().position(|a| a.0 == now);
            Row::list(*id, *name, names.clone(), at)
        })
        .collect();
    let spaces = vec![
        Row::choice(
            "workspace-maps",
            "Workspace maps",
            &["While switching", "Always"],
            usize::from(s.settings().top_bar.workspaces),
        )
        .help("The small pictures of workspaces in the top bar."),
    ];
    vec![
        group("Windows", windows),
        group("Hot corners", corners),
        group("Workspaces", spaces),
    ]
}

pub fn act(s: &mut State, id: &str, value: Value, fx: &mut Fx) {
    match (id, value) {
        ("snap", _) => {
            let on = s.get_bool("windows", "snap", true);
            s.edit(fx, "windows", "snap", !on);
        }
        ("join", _) => {
            let on = s.get_bool("windows", "join", false);
            s.edit(fx, "windows", "join", !on);
        }
        ("gap", Value::Number(v)) => s.edit(fx, "windows", "gap", i64::from(v)),
        ("workspace-maps", Value::Pick(i)) => s.save(fx, |set| set.top_bar.workspaces = i == 1),
        (_, Value::Pick(i)) => {
            if let (Some(c), Some(a)) = (CORNERS.iter().find(|c| c.0 == id), ACTIONS.get(i)) {
                s.edit(fx, "hot_corners", c.1, a.0);
            }
        }
        _ => {}
    }
}
