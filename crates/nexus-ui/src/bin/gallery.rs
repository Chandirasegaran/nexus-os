//! Every control of nexus-ui, to look at. `--dark` for the dark theme,
//! `--icons` for the moving icons (at rest, and 0.15 s after their start).

use iced::{
    Element, Length, Task,
    widget::{Space, column, container, row},
};
use nexus_config::Appearance;
use nexus_ui::{
    Kind, MenuItem, Ui,
    anim_icon::{self, Icon, Motion},
    glyph,
    icons::Picture,
    tabs,
};
use shell_core::icons::IconId;

#[derive(Debug, Clone)]
enum Message {
    Nothing,
    Toggle,
    Slide(u32),
    Type(String),
    Pick(usize),
    Window(tabs::Event),
}

struct Gallery {
    ui: Ui,
    on: bool,
    level: u32,
    text: String,
    pick: usize,
    tab: usize,
    icons: bool,
}

fn update(g: &mut Gallery, m: Message) -> Task<Message> {
    match m {
        Message::Toggle => g.on = !g.on,
        Message::Slide(v) => g.level = v,
        Message::Type(t) => g.text = t,
        Message::Pick(i) => g.pick = i,
        Message::Window(tabs::Event::Select(i)) => g.tab = i,
        Message::Window(e) => {
            return iced::window::latest().and_then(move |id| tabs::window_task::<Message>(e, id));
        }
        Message::Nothing => {}
    }
    Task::none()
}

fn view(g: &Gallery) -> Element<'_, Message> {
    if g.icons {
        return icon_sheet(g);
    }
    let ui = g.ui;
    let some = Some(Message::Nothing);
    let buttons = row![
        ui.button("Button", Kind::Plain, some.clone(), false),
        ui.button("Solid", Kind::Solid, some.clone(), false),
        ui.button("Focused", Kind::Plain, some.clone(), true),
        ui.button("Disabled", Kind::Plain, None::<Message>, false),
        ui.icon_button(
            glyph::line(glyph::SEARCH, 20.0, ui.ink()),
            some.clone(),
            false,
            false
        ),
        ui.icon_button(
            glyph::line(glyph::PIN, 20.0, ui.ink()),
            some.clone(),
            true,
            false
        ),
        ui.toggle(g.on, Some(Message::Toggle), false),
        ui.toggle(!g.on, Some(Message::Toggle), true),
    ]
    .spacing(8);
    let fields = row![
        ui.text_field("Text field", &g.text).on_input(Message::Type),
        ui.search_field("Search", &g.text).on_input(Message::Type),
    ]
    .spacing(8);
    let choose = row![
        ui.segmented(&["Day", "Week", "Month"], g.pick, Message::Pick, None),
        ui.slider(0..=100, g.level, Message::Slide).width(220),
        ui.tooltip(
            ui.button("Tooltip", Kind::Plain, some.clone(), false),
            "A short explanation"
        ),
    ]
    .spacing(16);
    let rows = column![
        ui.row_button(ui.text("A list row"), some.clone(), false, false),
        ui.row_button("Selected row", some.clone(), true, false),
        ui.row_button(ui.text("Focused row"), some.clone(), false, true),
    ]
    .width(260);
    let menu = ui.menu(
        &[
            MenuItem::new("Open", Message::Nothing),
            MenuItem::new("Pin to task bar", Message::Nothing),
            MenuItem::new("Close window", Message::Nothing),
        ],
        Some(1),
        220.0,
    );
    let dialog = ui.dialog(
        "Restart now?",
        "Unsaved work in open apps may be lost.",
        vec![("Cancel", Message::Nothing), ("Restart", Message::Nothing)],
        1,
    );
    let icons = row([
        IconId::Start,
        IconId::Files,
        IconId::Terminal,
        IconId::Settings,
        IconId::Photos,
        IconId::Music,
        IconId::Calendar,
    ]
    .map(|i| Picture::themed(i, g.ui.dark).view(40.0, 1.0)))
    .spacing(12);
    let rail = container(
        row![
            ui.rail_button(
                Picture::of(IconId::Start).view(34.0, 1.0),
                12.0,
                some.clone(),
                false,
                false
            )
            .width(48)
            .height(46),
            ui.rail_button(
                Picture::of(IconId::Files).view(34.0, 1.0),
                12.0,
                some.clone(),
                true,
                false
            )
            .width(48)
            .height(46),
            ui.rail_button(
                Picture::of(IconId::Music).view(34.0, 1.0),
                12.0,
                some,
                false,
                true
            )
            .width(48)
            .height(46),
        ]
        .spacing(4),
    )
    .padding(7)
    .width(Length::Fill)
    .style(move |_| container::Style {
        background: Some(ui.rail().into()),
        ..container::Style::default()
    });
    let body = column![
        ui.heading("Controls"),
        buttons,
        fields,
        choose,
        row![rows, menu, dialog].spacing(16),
        icons,
        ui.scroll(column(
            (1..12).map(|i| ui.text(format!("Scrolling line {i}")).into())
        ))
        .height(Length::Fill)
        .width(Length::Fill),
    ]
    .spacing(16)
    .padding(20);
    let page = column![
        tabs::strip(ui, &["Home", "Documents"], g.tab, Message::Window),
        body,
        Space::new(),
        rail,
    ];
    let page = container(page)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(ui.surface().into()),
            text_color: Some(ui.ink()),
            ..container::Style::default()
        });
    tabs::resize_edges(page, Message::Window)
}

/// Every icon at rest, then the same 0.15 s after `play`.
fn icon_sheet(g: &Gallery) -> Element<'_, Message> {
    let ui = g.ui;
    let now = std::time::Instant::now();
    let mut moving = Motion::default();
    moving.play(now);
    moving.tick(now + std::time::Duration::from_millis(150));
    let sheet = |motion: Motion| {
        column(Icon::ALL.chunks(10).map(|line| {
            row(line.iter().map(|&i| {
                column![
                    anim_icon::view(i, 64.0, &ui, &motion),
                    ui.text(format!("{i:?}"))
                ]
                .align_x(iced::Center)
                .width(84)
                .into()
            }))
            .spacing(6)
            .into()
        }))
        .spacing(10)
    };
    container(column![sheet(Motion::default()), sheet(moving)].spacing(28))
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(ui.surface().into()),
            text_color: Some(ui.ink()),
            ..container::Style::default()
        })
        .into()
}

fn main() -> iced::Result {
    let dark = std::env::args().any(|a| a == "--dark");
    let icons = std::env::args().any(|a| a == "--icons");
    iced::application(
        move || Gallery {
            ui: Ui::new(&Appearance {
                dark,
                ..Appearance::default()
            }),
            on: true,
            level: 62,
            text: String::new(),
            pick: 1,
            tab: 0,
            icons,
        },
        update,
        view,
    )
    .title("nexus-ui gallery")
    // `settings` replaces everything set before it, so it comes first.
    .settings(iced::Settings {
        default_text_size: 14.into(),
        antialiasing: true,
        ..iced::Settings::default()
    })
    .font(nexus_ui::FONT_UI)
    .font(nexus_ui::FONT_MONO)
    .default_font(nexus_ui::ui_font())
    .window(iced::window::Settings {
        size: iced::Size::new(980.0, 720.0),
        decorations: false,
        ..iced::window::Settings::default()
    })
    .run()
}
