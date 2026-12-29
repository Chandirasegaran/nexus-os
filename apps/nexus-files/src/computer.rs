//! The Disks page: every disk and partition as a card with how full it is.
//! The cards are the side bar's disk rows, so a click opens, mounts or unlocks
//! exactly as there.

use crate::app::{Files, Msg};
use crate::sidebar::{Row, SideEvent};
use crate::types;
use iced::widget::{Space, column, container, mouse_area, row, text};
use iced::{Alignment, Color, Element, Length};
use nexus_ui::{Kind, Ui};

const WIDE: f32 = 268.0;
const BAR: f32 = WIDE - 28.0;
const FAILING_ON_DARK: Color = Color::from_rgb8(0xDE, 0x6F, 0x52);
const FAILING_ON_LIGHT: Color = Color::from_rgb8(0xB0, 0x3A, 0x22);

/// The rows that are disks, with their places in the list.
pub fn cards(rows: &[Row]) -> impl Iterator<Item = (usize, &Row)> {
    rows.iter()
        .enumerate()
        .filter(|(_, r)| r.disk.is_some() || r.system)
}

/// For the tests: the health line under each card that has one.
pub fn health_lines(rows: &[Row]) -> Vec<(String, String)> {
    cards(rows)
        .filter_map(|(_, r)| Some((r.label.clone(), r.health?.words())))
        .collect()
}

/// What is said below the name, and how full the bar is.
fn about(row: &Row) -> (String, Option<f32>) {
    if row.place.is_some() {
        let words = row.space.map_or_else(String::new, |(free, all)| {
            format!("{} free of {}", types::size(free), types::size(all))
        });
        return (words, row.used);
    }
    let how = if row.locked {
        "Locked"
    } else {
        "Not opened yet"
    };
    let words = match row.size {
        0 => how.to_owned(),
        n => format!("{} · {how}", types::size(n)),
    };
    (words, None)
}

fn bar<'a>(ui: Ui, used: Option<f32>) -> Element<'a, Msg> {
    let strip = move |width: f32, color: iced::Color| {
        container(Space::new().width(width).height(6)).style(move |_| container::Style {
            background: Some(color.into()),
            border: iced::border::rounded(3),
            ..container::Style::default()
        })
    };
    let Some(used) = used else {
        return Space::new().height(6).into();
    };
    iced::widget::stack![
        strip(BAR, ui.line()),
        strip((BAR * used.clamp(0.0, 1.0)).max(6.0), ui.accent())
    ]
    .into()
}

fn card<'a>(ui: Ui, i: usize, r: &'a Row) -> Element<'a, Msg> {
    let (words, used) = about(r);
    let mut head = row![
        nexus_ui::glyph::line(r.glyph, 22.0, ui.ink()),
        container(
            ui.text(r.label.as_str())
                .size(14)
                .wrapping(text::Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(10)
    .height(30)
    .align_y(Alignment::Center);
    if r.eject {
        head = head.push(ui.button(
            "Eject",
            Kind::Plain,
            Some(Msg::Side(SideEvent::Eject(i))),
            false,
        ));
    }
    let mut body = column![head, bar(ui, used), ui.muted(words).size(12)].spacing(8);
    if let Some(health) = r.health {
        let line = if health.failing {
            let red = if ui.dark {
                FAILING_ON_DARK
            } else {
                FAILING_ON_LIGHT
            };
            ui.text(health.words()).color(ui.color_of(red))
        } else {
            ui.muted(health.words())
        };
        body = body.push(line.size(12));
    }
    let card = ui.well(container(body).padding(14).width(WIDE), 12.0);
    mouse_area(card)
        .on_press(Msg::Side(SideEvent::Click(i)))
        .on_right_press(Msg::Side(SideEvent::Menu(i)))
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

pub fn view<'a>(f: &'a Files, ui: Ui) -> Element<'a, Msg> {
    let list = row(cards(&f.rows).map(|(i, r)| card(ui, i, r)))
        .spacing(12)
        .wrap()
        .vertical_spacing(12);
    let page = column![ui.heading("Disks").size(16), list].spacing(16);
    ui.scroll(container(page).padding(20).width(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disks::Disk;
    use crate::sidebar::{Drives, rows};

    #[test]
    fn every_disk_and_the_system_get_a_card_but_the_side_bar_hides_system_parts() {
        let env = nexus_fs::Env {
            home: "/nowhere".into(),
            ..nexus_fs::Env::from_system()
        };
        let disk = |name: &str, system| Disk {
            id: format!("/d/{name}"),
            name: name.into(),
            size: 4_000_000_000,
            mounted: None,
            locked: false,
            removable: false,
            phone: false,
            system,
            health: None,
        };
        let drives = Drives {
            system: None,
            disks: vec![disk("STICK", false), disk("EFI", true)],
            network: Vec::new(),
        };
        let rows = rows(&env, &crate::store::Prefs::default(), &drives);
        let names: Vec<&str> = cards(&rows).map(|(_, r)| r.label.as_str()).collect();
        assert_eq!(names, ["System", "STICK", "EFI"]);
        assert!(rows.iter().any(|r| r.label == "EFI" && r.hidden));
        let stick = rows.iter().find(|r| r.label == "STICK").unwrap();
        assert_eq!(about(stick).0, "4.0 GB · Not opened yet");
    }
}
