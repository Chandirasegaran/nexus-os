//! The top bar: the focused app's menu, the workspaces, status and the clock.

use crate::{
    app::{Data, Message},
    effect::Effect,
    flyouts::{Kind, snap},
    surfaces::TOP_BAR,
};
use iced::{
    Alignment, Element, Length, Padding,
    widget::{Space, container, mouse_area, row, stack, text},
};
use nexus_ipc::{OutputInfo, Request, WindowInfo};
use nexus_ui::{MenuItem, Ui, glyph, motion::Appear};

/// Size of a workspace map and the space between two.
pub const MAP: (f32, f32) = (46.0, 28.0);
const MAP_GAP: f32 = 8.0;

/// Why the workspace maps are showing when they are not set to stay.
#[derive(Debug, Default)]
pub struct Maps {
    /// The output that just changed workspace, and the timer's number.
    pub flash: Option<(String, u64)>,
    /// The map under the pointer.
    pub hover: Option<(String, usize)>,
    pub appear: Option<Appear>,
}

impl Maps {
    pub fn shown(&self, output: &str) -> bool {
        self.flash.as_ref().is_some_and(|f| f.0 == output)
            || self.hover.as_ref().is_some_and(|h| h.0 == output)
    }
}

/// The left edge of map `index` in a top bar; the row is centred.
pub fn map_x(output: &OutputInfo, index: usize) -> f32 {
    let n = output.workspaces as f32;
    let total = n * MAP.0 + (n - 1.0).max(0.0) * MAP_GAP;
    ((output.rect.w as f32 - total) / 2.0).floor() + index as f32 * (MAP.0 + MAP_GAP)
}

/// The window the app menu acts on.
fn current<'a>(data: &'a Data, output: &str) -> Option<&'a WindowInfo> {
    let id = data.last_focused?;
    data.windows
        .iter()
        .find(|w| w.id == id && w.output == output && !w.minimized)
}

fn app_menu(data: &Data, output: &OutputInfo) -> Kind {
    let mut items = Vec::new();
    if let Some(w) = current(data, &output.name) {
        let id = w.id;
        let maximized = w.state == "maximized";
        items.push(MenuItem::new(
            "Minimize",
            Effect::Ipc(Request::Minimize { id }),
        ));
        items.push(MenuItem::new(
            if maximized { "Restore" } else { "Maximize" },
            Effect::Ipc(Request::Maximize { id, on: !maximized }),
        ));
        for (name, zone) in [
            ("Snap to left half", (0, 0, 6, 12)),
            ("Snap to right half", (6, 0, 6, 12)),
        ] {
            items.push(MenuItem::new(
                name,
                Effect::Ipc(Request::Move {
                    id,
                    rect: snap::zone_rect(output.work_area, zone),
                }),
            ));
        }
        for index in 0..output.workspaces {
            if index != w.workspace {
                items.push(MenuItem::new(
                    format!("Move to workspace {}", index + 1),
                    Effect::Ipc(Request::MoveToWorkspace { id, index }),
                ));
            }
        }
        items.push(MenuItem::new(
            "Close window",
            Effect::Ipc(Request::Close { id }),
        ));
    } else {
        if crate::apps::in_path("nexus-settings") {
            items.push(MenuItem::new(
                "About this system",
                Effect::Exec(["nexus-settings", "--page", "about"].map(String::from).to_vec()),
            ));
        }
        items.push(MenuItem::new(
            "Open Overview",
            Effect::Action("overview".into()),
        ));
        items.push(MenuItem::new(
            "Show desktop",
            Effect::Action("show-desktop".into()),
        ));
    }
    Kind::Menu {
        items,
        x: 8.0,
        y: Some(6.0),
    }
}

/// A miniature of one workspace: where its windows are.
pub fn miniature<'a>(
    data: &Data,
    ui: Ui,
    output: &OutputInfo,
    index: usize,
    size: (f32, f32),
) -> Element<'a, Message> {
    let (w, h) = size;
    let current = output.active_workspace == index;
    let ground = ui.rail_ink().scale_alpha(0.14);
    let ring = ui.accent();
    let mut layers = vec![Element::from(
        container(Space::new().width(w).height(h)).style(move |_| container::Style {
            background: Some(ground.into()),
            border: iced::Border {
                color: ring,
                width: if current { 2.0 } else { 0.0 },
                radius: 6.0.into(),
            },
            ..container::Style::default()
        }),
    )];
    let k = w / output.rect.w.max(1) as f32;
    let ky = h / output.rect.h.max(1) as f32;
    for win in data
        .windows
        .iter()
        .filter(|win| win.output == output.name && win.workspace == index && !win.minimized)
    {
        let x = ((win.rect.x - output.rect.x) as f32 * k).clamp(0.0, w - 3.0);
        let y = ((win.rect.y - output.rect.y) as f32 * ky).clamp(0.0, h - 3.0);
        let width = (win.rect.w as f32 * k).clamp(3.0, w - x);
        let height = (win.rect.h as f32 * ky).clamp(3.0, h - y);
        let fill = if win.focused {
            ui.accent()
        } else {
            ui.color(shell_core::theme::Color::rgb(0x9DBBAE).with_hue_of(ui.tokens.rail_ink))
        };
        layers.push(
            container(
                container(Space::new().width(width).height(height)).style(move |_| {
                    container::Style {
                        background: Some(fill.into()),
                        border: iced::border::rounded(1.5),
                        ..container::Style::default()
                    }
                }),
            )
            .padding(Padding {
                top: y,
                left: x,
                ..Padding::ZERO
            })
            .into(),
        );
    }
    stack(layers).width(w).height(h).into()
}

pub fn view<'a>(
    data: &'a Data,
    output: &'a OutputInfo,
    focus: Option<usize>,
) -> Element<'a, Message> {
    let ui = data.ui;
    let ink = ui.rail_ink();
    // The tray's places come first.
    let own = focus.and_then(|f| f.checked_sub(data.tray.stops(&data.settings)));
    let open = |kind: Kind| Some(Message::Open(output.name.clone(), kind));
    let name = current(data, &output.name)
        .map_or_else(|| "NexusOS".to_owned(), |w| data.apps.name_of(&w.app_id));
    let app = ui
        .rail_button(
            container(
                row![
                    text(name).font(nexus_ui::bold()),
                    glyph::line(glyph::CHEVRON_DOWN, 14.0, ink)
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([0, 12]),
            8.0,
            open(app_menu(data, output)),
            false,
            false,
        )
        .height(30);

    let mut maps = row![].spacing(MAP_GAP);
    let stays = data.settings.top_bar.workspaces;
    let mut drop_down = 0.0;
    if stays || data.maps.shown(&output.name) {
        // Coming in: they slide down into place.
        if !stays && let Some(appear) = data.maps.appear {
            drop_down = appear.rise().min(8.0);
        }
        for i in 0..output.workspaces {
            maps = maps.push(
                mouse_area(miniature(data, ui, output, i, MAP))
                    .on_press(Message::Do(Effect::Ipc(Request::SwitchWorkspace {
                        index: i,
                    })))
                    .on_enter(Message::Map(Some((output.name.clone(), i))))
                    .on_exit(Message::Map(None))
                    .interaction(iced::mouse::Interaction::Pointer),
            );
        }
    }
    // The bar is too low for a tooltip, so the name goes beside the maps.
    let named: Element<'a, Message> = match &data.maps.hover {
        Some((name, i)) if *name == output.name => {
            container(text(format!("Workspace {}", i + 1)).size(13))
                .padding(Padding {
                    left: map_x(output, output.workspaces) + 4.0,
                    ..Padding::ZERO
                })
                .center_y(Length::Fill)
                .into()
        }
        _ => Space::new().into(),
    };

    let small = |content: Element<'a, Message>, message, on, focused| {
        ui.rail_button(
            container(content).padding([0, 9]),
            8.0,
            message,
            on,
            focused,
        )
        .height(30)
    };
    let overview = small(
        glyph::line(glyph::OVERVIEW, 18.0, ink).into(),
        Some(Message::Do(Effect::Action("overview".into()))),
        false,
        own == Some(0),
    );
    let mut status = row![].spacing(8).align_y(Alignment::Center);
    for icon in data.status.view(ui, ink, data.settings.battery.percent) {
        status = status.push(icon);
    }
    if data.status.is_empty() {
        status = status.push(glyph::line(glyph::SLIDERS, 18.0, ink));
    }
    let focusing = data.settings.wellbeing.focus_left(chrono::Local::now().timestamp());
    let minutes = chrono::Timelike::hour(&data.now) * 60 + chrono::Timelike::minute(&data.now);
    let evening = data.settings.wellbeing.evening_at(minutes);
    if data.settings.notifications.do_not_disturb || evening || focusing.is_some() {
        status = status.push(glyph::bell_off(19.0, ink));
    }
    if let Some(left) = focusing {
        status = status.push(text(format!("Focus {} min", left.div_ceil(60))).size(13));
    }
    let quick = small(status.into(), open(Kind::Quick), false, own == Some(1));

    let mut clock = row![].spacing(8).align_y(Alignment::Center);
    if data.notes.unread() > 0 {
        let accent = ui.accent();
        clock = clock.push(container(Space::new().width(7).height(7)).style(move |_| {
            container::Style {
                background: Some(accent.into()),
                border: iced::border::rounded(4),
                ..container::Style::default()
            }
        }));
    }
    if data.settings.clock.show_date {
        clock = clock.push(text(data.now.format("%a %-d %b").to_string()));
    }
    clock = clock.push(text(data.time()).font(nexus_ui::bold()));
    let clock = small(clock.into(), open(Kind::Calendar), false, own == Some(2));

    let rail = ui.rail();
    let slot = Element::new(crate::marks::Slot {
        output: output.name.clone(),
        output_width: output.rect.w as f32,
        width: data.marks.slot_width(),
    });
    let stops = data.tray.stops(&data.settings);
    let sides = row![
        app,
        Space::new().width(Length::Fill),
        data.tray
            .view(data, &output.name, focus.filter(|f| *f < stops), true),
        slot,
        overview,
        quick,
        clock
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let bar = container(stack![
        container(sides).center_y(Length::Fill).padding([0, 8]),
        container(maps).center(Length::Fill).padding(Padding {
            bottom: drop_down * 2.0,
            ..Padding::ZERO
        }),
        named,
    ])
    .height(TOP_BAR)
    .style(move |_| container::Style {
        background: Some(rail.into()),
        text_color: Some(ink),
        ..container::Style::default()
    });
    // Its own buttons take only the left one.
    let name = output.name.clone();
    mouse_area(bar)
        .on_right_release(Message::TopBarMenu(name))
        .into()
}
