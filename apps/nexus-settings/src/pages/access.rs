use super::{Fx, State};
use crate::rows::{Group, Row, Value, group};

const TEXT: [u32; 5] = [100, 125, 150, 175, 200];
const POINTER: [(i64, &str); 4] = [
    (24, "Normal"),
    (32, "Large"),
    (48, "Larger"),
    (64, "Largest"),
];

pub fn groups(s: &State) -> Vec<Group> {
    let a = &s.settings().appearance;
    let text = (a.text_factor() * 100.0).round() as u32;
    let size = s.get_number("pointer", "size", 24.0) as i64;
    let seeing = vec![
        Row::list(
            "text-size",
            "Text size",
            TEXT.iter().map(|t| format!("{t} %")).collect(),
            TEXT.iter().position(|t| *t == text),
        )
        .help("In apps. Display scale makes everything bigger."),
        Row::list(
            "pointer-size",
            "Pointer size",
            POINTER.iter().map(|p| p.1.to_owned()).collect(),
            POINTER.iter().position(|p| p.0 == size),
        ),
        Row::toggle("contrast", "High contrast", a.contrast)
            .help("Stronger lines and brighter or darker words."),
        Row::toggle("less-motion", "Less motion", a.reduce_motion)
            .help("Fades in place of movement."),
    ];
    vec![group("Seeing", seeing)]
}

pub fn act(s: &mut State, id: &str, value: Value, fx: &mut Fx) {
    match (id, value) {
        ("text-size", Value::Pick(i)) => {
            if let Some(t) = TEXT.get(i) {
                s.save(fx, |set| set.appearance.text_scale = f64::from(*t) / 100.0);
            }
        }
        ("pointer-size", Value::Pick(i)) => {
            if let Some(p) = POINTER.get(i) {
                s.edit(fx, "pointer", "size", p.0);
                // Programs that draw their own pointer read the shared file.
                s.save(fx, |_| {});
            }
        }
        ("contrast", _) => s.save(fx, |set| set.appearance.contrast ^= true),
        ("less-motion", _) => s.save(fx, |set| set.appearance.reduce_motion ^= true),
        _ => {}
    }
}
