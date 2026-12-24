//! The title line, menus, dialogs and toasts.

use crate::moves;
use crate::{BarButton, Info, Item, Tabs, Ui};
use iced::{
    Alignment, Color, Element, Length, Padding, Size,
    widget::{Space, container, mouse_area, opaque, row, stack, text},
};
use nexus_ui::{glyph, icons::Picture, tabs};

pub const BAR: f32 = 40.0;
pub const MENU_WIDTH: f32 = 260.0;
const ROW: f32 = 32.0;
pub const SEARCH_ID: &str = "nexus-app-picker";

#[derive(Debug, Clone)]
pub enum Act<M> {
    Window(tabs::Event),
    App(M),
    TabMenu,
    WindowMenu,
}

/// Whether the tabs have room beside the buttons.
fn fits<M>(tabs: &Tabs<M>, buttons: usize, width: f32) -> bool {
    let tabs: f32 = tabs
        .labels
        .iter()
        .map(|(l, _)| l.chars().count() as f32 * 7.6 + 24.0)
        .sum();
    // Icon and padding, a little room to drag by, and the buttons.
    tabs + 44.0 + 30.0 + (buttons + 3) as f32 * 38.0 <= width
}

#[allow(clippy::too_many_arguments)]
pub fn title_line<'a, M: Clone + 'a>(
    ui: Ui,
    info: &Info,
    title: String,
    own: Option<Element<'a, Act<M>>>,
    tab_list: Option<Tabs<M>>,
    buttons: Vec<BarButton<M>>,
    width: f32,
) -> Element<'a, Act<M>> {
    let mut bar = row![].spacing(2).align_y(Alignment::Center);
    if let Some(icon) = info.icon {
        bar = bar.push(
            container(Picture::themed(icon, ui.dark).view(20.0, 1.0))
                .padding(Padding::ZERO.left(6).right(8)),
        );
    }
    let pill = |label: String, on: bool, message: Act<M>| -> Element<'a, Act<M>> {
        let b = ui
            .tile_button(
                container(
                    text(label)
                        .size(13)
                        .color(if on { ui.ink() } else { ui.mute() }),
                )
                .center_y(Length::Fill)
                .padding([0, 10]),
                Some(message),
                false,
                false,
            )
            .height(30);
        if on { ui.well(b, 8.0).into() } else { b.into() }
    };
    match tab_list {
        _ if own.is_some() => bar = bar.push(own.unwrap_or_else(|| Space::new().into())),
        Some(t) if fits(&t, buttons.len(), width) => {
            for (i, (label, message)) in t.labels.into_iter().enumerate() {
                bar = bar.push(pill(label, i == t.selected, Act::App(message)));
            }
        }
        Some(t) => {
            let label = t.labels.get(t.selected).map_or(title, |l| l.0.clone());
            bar = bar.push(pill(format!("{label}  \u{25be}"), true, Act::TabMenu));
        }
        None => bar = bar.push(container(text(title).size(13).color(ui.ink())).padding([0, 6])),
    }
    bar = bar.push(
        mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(Act::Window(tabs::Event::Drag))
            .on_double_click(Act::Window(tabs::Event::ToggleMaximize))
            .on_right_press(Act::WindowMenu),
    );
    let button = |path, on, message| {
        ui.icon_button(glyph::line(path, 18.0, ui.ink()), Some(message), on, false)
    };
    for b in buttons {
        let drawn = button(b.glyph, b.on, Act::App(b.message));
        bar = bar.push(ui.tooltip(drawn, b.label));
    }
    for (path, event) in [
        (glyph::MINIMIZE, tabs::Event::Minimize),
        (glyph::MAXIMIZE, tabs::Event::ToggleMaximize),
        (glyph::CLOSE, tabs::Event::CloseWindow),
    ] {
        bar = bar.push(button(path, false, Act::Window(event)));
    }
    container(bar.padding([0, 6]).height(BAR))
        .width(Length::Fill)
        .into()
}

/// The menu rows that match what was typed.
pub fn matching<'m, M>(items: &'m [Item<M>], query: &str) -> Vec<&'m Item<M>> {
    let q = query.to_lowercase();
    items
        .iter()
        .filter(|i| {
            q.is_empty()
                || i.label.to_lowercase().contains(&q)
                || i.detail.to_lowercase().contains(&q)
        })
        .collect()
}

fn height_of(rows: usize, search: bool, room: f32) -> f32 {
    let extra = if search { 48.0 } else { 0.0 };
    (rows as f32 * ROW + 12.0 + extra).min(room)
}

/// The search field of a picker: what is in it and what typing sends.
pub type Typed<'a, O> = (&'a str, Box<dyn Fn(String) -> O + 'a>);

#[allow(clippy::too_many_arguments)]
pub fn menu<'a, M: Clone + 'a, O: Clone + 'a>(
    ui: Ui,
    items: &[&Item<M>],
    search: Option<Typed<'a, O>>,
    focus: Option<usize>,
    at: iced::Point,
    window: Size,
    progress: f32,
    pick: impl Fn(usize) -> O,
    dismiss: O,
) -> Element<'a, O> {
    let mut list = iced::widget::column![];
    for (i, item) in items.iter().enumerate() {
        let tick: Element<'a, O> = if item.checked {
            glyph::line(
                glyph::CHECK,
                14.0,
                if focus == Some(i) {
                    ui.on_accent()
                } else {
                    ui.ink()
                },
            )
            .into()
        } else {
            Space::new().width(14).into()
        };
        let line = row![
            tick,
            text(item.label.clone()).size(13).width(Length::Fill),
            text(item.detail.clone())
                .size(12)
                .color(if focus == Some(i) {
                    ui.on_accent()
                } else {
                    ui.mute()
                }),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        list = list.push(
            ui.row_button(line, Some(pick(i)), focus == Some(i), false)
                .height(ROW),
        );
    }
    let searching = search.is_some();
    let width = MENU_WIDTH.min(window.width - 8.0);
    let height = height_of(items.len().max(1), searching, window.height - 16.0);
    let mut content = iced::widget::column![];
    if let Some((value, typed)) = search {
        content = content.push(
            container(
                crate::widgets::search(ui, SEARCH_ID, "Search", value, typed)
                    .padding([6, 12])
                    .size(13),
            )
            .padding(Padding::ZERO.bottom(6)),
        );
    }
    if items.is_empty() {
        content = content.push(container(ui.muted("Nothing found").size(13)).padding([6, 12]));
    } else {
        content = content.push(ui.scroll(list));
    }
    let x = at.x.min(window.width - width - 4.0).max(4.0);
    let y = at.y.min(window.height - height - 8.0).max(4.0);
    let panel = ui
        .panel(content.padding(6), 12.0)
        .width(width)
        .max_height(height + 4.0);
    let panel = arriving(ui, panel, progress, moves::MENU.rise as f32, 12.0);
    stack![
        mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(dismiss.clone())
            .on_right_press(dismiss),
        container(opaque(panel)).padding(Padding::ZERO.left(x).top(y)),
    ]
    .into()
}

pub fn dialog<'a, O: Clone + 'a>(
    ui: Ui,
    title: &str,
    body: &str,
    actions: Vec<(&'static str, O)>,
    focus: usize,
    progress: f32,
    dismiss: O,
) -> Element<'a, O> {
    let veil = container(Space::new())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(
                Color {
                    a: 0.45 * progress,
                    ..Color::BLACK
                }
                .into(),
            ),
            ..container::Style::default()
        });
    let card = ui.dialog(title.to_owned(), body.to_owned(), actions, focus);
    let card = arriving(ui, card, progress, moves::SHEET.rise as f32, 16.0);
    stack![
        opaque(mouse_area(veil).on_press(dismiss)),
        container(opaque(card)).center(Length::Fill).padding(8),
    ]
    .into()
}

/// An app's own sheet, centred over a veil.
pub fn sheet<'a, O: Clone + 'a>(
    ui: Ui,
    card: Element<'a, O>,
    progress: f32,
    dismiss: O,
) -> Element<'a, O> {
    let card = arriving(ui, card, progress, moves::SHEET.rise as f32, 16.0);
    let veil = container(Space::new())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(
                Color {
                    a: 0.45 * progress,
                    ..Color::BLACK
                }
                .into(),
            ),
            ..container::Style::default()
        });
    stack![
        opaque(mouse_area(veil).on_press(dismiss)),
        container(opaque(card)).center(Length::Fill).padding(8),
    ]
    .into()
}

/// A panel of the framework's on its way in.
fn arriving<'a, O: 'a>(
    ui: Ui,
    panel: impl Into<Element<'a, O>>,
    progress: f32,
    rise: f32,
    radius: f32,
) -> Element<'a, O> {
    nexus_ui::motion::arrive(panel, progress, rise, ui.panel_fill(), radius)
}

pub fn toast<'a, O: 'a>(ui: Ui, words: &str, progress: f32) -> Element<'a, O> {
    let pill = ui
        .panel(ui.text(words.to_owned()).size(13), 16.0)
        .padding([7, 14]);
    let pill = arriving(ui, pill, progress, moves::TOAST.rise as f32, 16.0);
    container(pill)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(16)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_fold_when_narrow_and_menus_filter() {
        let t = Tabs {
            labels: ["Standard", "Scientific", "Programmer"]
                .map(|l| (l.to_owned(), ()))
                .into(),
            selected: 0,
        };
        assert!(fits(&t, 1, 640.0));
        assert!(!fits(&t, 1, 380.0));
        let items = [
            Item::new("Metre", ()).detail("m"),
            Item::new("Mile", ()).detail("mi"),
        ];
        assert_eq!(matching(&items, "MI").len(), 1);
        assert_eq!(matching(&items, "").len(), 2);
    }
}
