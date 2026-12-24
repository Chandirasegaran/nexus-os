//! The screens: a thin line of steps at the top, one question a page, Back and
//! Next at fixed places. The look of `prototypes/settings/index.html`.

use crate::byhand::{self, FILE_SYSTEMS, USES};
use crate::model::{self, KEYBOARDS, Look, Segment};
use crate::{At, Lang, Message, Outcome, Row, Screen, Setup, art};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, gradient, widget,
    widget::{Space, button as press, column, container, image, row, stack, text},
};
use nexus_installer::answers::{Mode, Use};
use nexus_installer::plan::hand;
use nexus_ui::anim_icon::{self, Icon};
use nexus_ui::{Kind, Ui};

type El<'a> = Element<'a, Message>;

/// Space left and right of a page.
const SIDE: f32 = 56.0;
pub const PAGE: &str = "page";

fn low(ui: Ui) -> Color {
    if ui.dark {
        Color::from_rgb8(0xff, 0x7a, 0x66)
    } else {
        Color::from_rgb8(0xc9, 0x3a, 0x28)
    }
}

fn fine(ui: Ui) -> Color {
    if ui.dark {
        Color::from_rgb8(0x4c, 0xd0, 0x7d)
    } else {
        Color::from_rgb8(0x1b, 0x7f, 0x43)
    }
}

pub fn page(s: &Setup, ui: Ui) -> El<'_> {
    match s.screen {
        Screen::Welcome => return welcome(s, ui),
        Screen::Installing => return installing(s, ui),
        Screen::Done => return done(s, ui),
        _ => {}
    }
    let body = match s.screen {
        Screen::Keyboard => keyboard(s, ui),
        Screen::Network => network(s, ui),
        Screen::Where => whereto(s, ui),
        Screen::Hand => by_hand(s, ui),
        Screen::You => you(s, ui),
        Screen::Extras => extras(s, ui),
        _ => check(s, ui),
    };
    column![
        steps(s, ui),
        ui.scroll(
            container(body)
                .padding(Padding::from([14.0, SIDE]).bottom(12))
                .width(Length::Fill)
        )
        .id(PAGE)
        .height(Length::Fill),
        footer(s, ui),
    ]
    .height(Length::Fill)
    .into()
}

fn steps(s: &Setup, ui: Ui) -> El<'_> {
    let names = [
        (Screen::Keyboard, s.t("Keyboard", "விசைப்பலகை")),
        (Screen::Network, s.t("Internet", "இணையம்")),
        (Screen::Where, s.t("Where", "இடம்")),
        (Screen::You, s.t("You", "நீங்கள்")),
        (Screen::Extras, s.t("Extras", "கூடுதல்")),
        (Screen::Check, s.t("Check", "சரிபார்")),
        (Screen::Installing, s.t("Install", "நிறுவல்")),
    ];
    let here = match s.screen {
        Screen::Hand => Screen::Where,
        other => other,
    };
    let mut line = row![].spacing(6);
    for (screen, name) in names {
        let fill = if screen < here {
            ui.accent()
        } else {
            ui.line()
        };
        let label = if screen == here {
            text(name).font(nexus_ui::bold()).color(ui.ink())
        } else {
            ui.muted(name)
        };
        line = line.push(
            column![
                container(Space::new())
                    .width(Length::Fill)
                    .height(4)
                    .style(block(fill, 2.0)),
                label.size(13)
            ]
            .spacing(5)
            .width(Length::FillPortion(1)),
        );
    }
    container(line)
        .padding(Padding::from([2.0, SIDE]).bottom(8))
        .into()
}

fn title<'a>(ui: Ui, words: impl Into<String>, under: impl Into<String>) -> El<'a> {
    let under = under.into();
    let mut top = column![
        text(words.into())
            .size(30)
            .font(nexus_ui::bold())
            .color(ui.ink())
    ]
    .spacing(6);
    if !under.is_empty() {
        top = top.push(ui.muted(under).size(15));
    }
    top.into()
}

fn button<'a>(s: &Setup, ui: Ui, label: impl Into<String>, at: At, kind: Kind, on: bool) -> El<'a> {
    ui.button(
        label.into(),
        kind,
        on.then_some(Message::Go(at)),
        s.focus == at,
    )
    .into()
}

pub fn install_button(s: &Setup) -> String {
    let Some(Ok(plan)) = &s.plan else {
        return s.t("Install", "நிறுவு").into();
    };
    let disk = s.chosen_disk().map_or("", model::short_name);
    model::install_label(plan.answers.mode, disk, &plan.keeps)
}

fn footer(s: &Setup, ui: Ui) -> El<'_> {
    let why = match s.screen {
        Screen::Check => String::new(),
        _ => s.missing().unwrap_or_default(),
    };
    let hint = if !why.is_empty() {
        why
    } else if matches!(s.screen, Screen::Where | Screen::Hand) {
        s.t("Nothing is changed yet.", "இன்னும் எதுவும் மாற்றப்படவில்லை.")
            .into()
    } else {
        String::new()
    };
    let next: El<'_> = match s.screen {
        Screen::Check => button(
            s,
            ui,
            install_button(s),
            At::Next,
            Kind::Solid,
            s.missing().is_none(),
        ),
        Screen::Network
            if !s
                .net
                .networks
                .iter()
                .any(|n| n.link == nexus_system::network::Link::Connected) =>
        {
            button(s, ui, s.t("Skip", "தவிர்"), At::Next, Kind::Solid, true)
        }
        _ => button(
            s,
            ui,
            s.t("Next", "அடுத்து"),
            At::Next,
            Kind::Solid,
            s.missing().is_none(),
        ),
    };
    let back = button(s, ui, s.t("Back", "பின்"), At::Back, Kind::Plain, true);
    row![
        back,
        container(ui.muted(hint).size(13)).width(Length::Fill),
        next
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .padding(Padding::from([10.0, SIDE]).bottom(14))
    .into()
}

fn block(fill: Color, radius: f32) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

fn outline(ui: Ui) -> impl Fn(&iced::Theme) -> container::Style {
    let color = ui.line();
    move |_| container::Style {
        border: Border {
            color,
            width: 1.0,
            radius: 9.0.into(),
        },
        ..container::Style::default()
    }
}

fn panel<'a>(ui: Ui, content: impl Into<El<'a>>) -> El<'a> {
    container(content)
        .padding([14, 18])
        .width(Length::Fill)
        .style(block(ui.panel_fill(), 12.0))
        .into()
}

/// A large choice with a picture. The chosen one has a ring in the accent, the
/// focused one a second ring around it.
#[allow(clippy::too_many_arguments)]
fn card<'a>(
    s: &Setup,
    ui: Ui,
    icon: Icon,
    name: String,
    note: String,
    at: At,
    chosen: bool,
    possible: bool,
) -> El<'a> {
    let mut inside = column![
        anim_icon::view(icon, 40.0, &ui, &s.motion),
        text(name)
            .size(15)
            .font(nexus_ui::bold())
            .color(if possible { ui.ink() } else { ui.mute() })
    ]
    .spacing(6);
    if !note.is_empty() {
        inside = inside.push(ui.muted(note).size(13));
    }
    let (fill, hover, accent) = (ui.panel_fill(), ui.hover(), ui.accent());
    let inner = press(container(inside).padding([12, 14]).width(Length::Fill))
        .padding(0)
        .width(Length::Fill)
        .on_press_maybe(possible.then_some(Message::Go(at)))
        .style(move |_, status| press::Style {
            background: Some(Background::Color(if status == press::Status::Hovered {
                mix(hover, fill)
            } else {
                fill
            })),
            border: Border {
                radius: 14.0.into(),
                width: 2.0,
                color: if chosen { accent } else { Color::TRANSPARENT },
            },
            ..press::Style::default()
        });
    let ring = if s.focus == at {
        ui.ink()
    } else {
        Color::TRANSPARENT
    };
    container(inner)
        .padding(2)
        .width(Length::FillPortion(1))
        .style(move |_| container::Style {
            border: Border {
                radius: 16.0.into(),
                width: 2.0,
                color: ring,
            },
            ..container::Style::default()
        })
        .into()
}

fn mix(top: Color, under: Color) -> Color {
    let part = |t: f32, u: f32| u + (t - u) * top.a;
    Color::from_rgba(
        part(top.r, under.r),
        part(top.g, under.g),
        part(top.b, under.b),
        1.0,
    )
}

/// Cards side by side, at most `per` in a line.
fn grid<'a>(cards: Vec<El<'a>>, per: usize) -> El<'a> {
    let mut all = column![].spacing(6);
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let mut line = row![].spacing(6);
        let mut n = 0;
        for c in cards.by_ref().take(per) {
            line = line.push(c);
            n += 1;
        }
        for _ in n..per {
            line = line.push(Space::new().width(Length::FillPortion(1)));
        }
        all = all.push(line);
    }
    all.into()
}

fn field<'a>(ui: Ui, label: &'a str, at: At, value: &str, secure: bool, submit: At) -> El<'a> {
    let input = ui
        .text_field("", value)
        .id(at.id())
        .secure(secure)
        .on_input(move |v| Message::Typed(at, v))
        .on_submit(Message::Go(submit));
    column![ui.muted(label).size(13), input].spacing(4).into()
}

fn switch<'a>(s: &Setup, ui: Ui, label: &'a str, on: bool, at: At) -> El<'a> {
    row![
        ui.toggle(on, Some(Message::Go(at)), s.focus == at),
        ui.text(label).size(14)
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}

// --- welcome ------------------------------------------------------------------

fn welcome(s: &Setup, ui: Ui) -> El<'_> {
    let white = Color::WHITE;
    let lang = |i: usize, name: &'static str| -> El<'_> {
        let on = (s.lang == Lang::English) == (i == 0);
        button(
            s,
            ui,
            name,
            At::Lang(i),
            if on { Kind::Solid } else { Kind::Plain },
            true,
        )
    };
    let words = column![
        art::logo(96.0),
        text(s.t("Welcome to NexusOS", "NexusOS-க்கு வரவேற்கிறோம்"))
            .size(44)
            .font(nexus_ui::bold())
            .color(white),
        container(
            text(s.t(
                "Look around first, or install it on this computer. Nothing on your disks changes until the last question.",
                "முதலில் பயன்படுத்திப் பார்க்கலாம், அல்லது இந்தக் கணினியில் நிறுவலாம். கடைசிக் கேள்வி வரை வட்டில் எதுவும் மாறாது.",
            ))
            .size(16)
            .color(white)
        )
        .max_width(560),
        row![
            button(s, ui, s.t("Install NexusOS", "NexusOS-ஐ நிறுவு"), At::Start, Kind::Solid, true),
            button(s, ui, s.t("Try NexusOS", "பயன்படுத்திப் பார்"), At::Try, Kind::Plain, true),
            Space::new().width(12),
            lang(0, "English"),
            lang(1, "தமிழ்"),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .spacing(14);
    let shade = gradient::Linear::new(iced::Radians(std::f32::consts::PI))
        .add_stop(0.2, Color::from_rgba8(0x0b, 0x19, 0x15, 0.0))
        .add_stop(0.78, Color::from_rgba8(0x0b, 0x19, 0x15, 0.85));
    let front = container(words)
        .padding(Padding::from([40.0, SIDE]))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Alignment::End)
        .style(move |_| container::Style {
            background: Some(shade.into()),
            ..container::Style::default()
        });
    let back: El<'_> = match &s.wall {
        Some(handle) => image(handle.clone())
            // Not Cover: the software renderer does not clip what reaches past
            // the box, and the picture then hides the title line's buttons.
            .content_fit(iced::ContentFit::Fill)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        None => Space::new().into(),
    };
    let opened = s.opening();
    let mut layers = stack![back].width(Length::Fill).height(Length::Fill);
    if opened < 1.0 {
        layers = layers.push(widget::responsive(move |size| {
            art::opening(ui, size.width, size.height, opened).into()
        }));
    }
    layers.push(front).into()
}

// --- keyboard and network ------------------------------------------------------

fn keyboard(s: &Setup, ui: Ui) -> El<'_> {
    let notes = ["QWERTY", "₹", "£", "Tamil99"];
    let cards = (0..4)
        .map(|i| {
            card(
                s,
                ui,
                Icon::Keys,
                KEYBOARDS[i].0.to_string(),
                notes[i].to_string(),
                At::Layout(i),
                s.layout == i,
                true,
            )
        })
        .collect();
    let mut rest = column![].spacing(4);
    for four in (4..KEYBOARDS.len()).collect::<Vec<_>>().chunks(4) {
        let mut line = row![].spacing(8);
        for &i in four {
            line = line.push(
                ui.row_button(
                    text(KEYBOARDS[i].0).size(14),
                    Some(Message::Go(At::Layout(i))),
                    s.layout == i,
                    s.focus == At::Layout(i),
                )
                .height(34)
                .width(Length::FillPortion(1)),
            );
        }
        rest = rest.push(line);
    }
    column![
        title(
            ui,
            s.t("Which keyboard?", "எந்த விசைப்பலகை?"),
            s.t("You can add more later.", "மேலும் பின்னர் சேர்க்கலாம்.")
        ),
        grid(cards, 4),
        rest,
        container(field(
            ui,
            s.t("Type here to try it", "இங்கு தட்டச்சு செய்து பாருங்கள்"),
            At::TryField,
            &s.try_text,
            false,
            At::Next
        ))
        .max_width(460),
    ]
    .spacing(14)
    .into()
}

fn network(s: &Setup, ui: Ui) -> El<'_> {
    let mut list = column![].spacing(6).max_width(620);
    if !s.net.has_wifi {
        list = list.push(ui.text(s.t("No Wi-Fi adapter was found.", "Wi-Fi கருவி எதுவும் இல்லை.")));
    } else if s.net.networks.is_empty() {
        list = list.push(ui.text(s.t("Looking for networks…", "இணையங்களைத் தேடுகிறது…")));
    }
    for (i, n) in s.net.networks.iter().take(6).enumerate() {
        let connected = n.link == nexus_system::network::Link::Connected;
        let note = if connected {
            s.t("Connected", "இணைந்துள்ளது").to_string()
        } else {
            format!("{} %", n.strength)
        };
        list = list.push(
            ui.row_button(
                row![
                    anim_icon::view(Icon::Network, 26.0, &ui, &s.motion),
                    text(n.ssid.clone()).size(14).width(Length::Fill),
                    text(note).size(12)
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                Some(Message::Go(At::Net(i))),
                s.net_pick.as_ref() == Some(&n.ssid),
                s.focus == At::Net(i),
            )
            .height(44),
        );
    }
    if s.net_pick.is_some() {
        list = list.push(
            row![
                container(field(
                    ui,
                    s.t("Password", "கடவுச்சொல்"),
                    At::NetPassword,
                    &s.net_password,
                    true,
                    At::NetConnect
                ))
                .width(Length::Fill),
                button(
                    s,
                    ui,
                    s.t("Connect", "இணை"),
                    At::NetConnect,
                    Kind::Solid,
                    true
                ),
            ]
            .spacing(8)
            .align_y(Alignment::End),
        );
    }
    if !s.net_note.is_empty() {
        list = list.push(ui.text(s.net_note.clone()).size(13));
    }
    if s.net.has_wifi {
        list = list.push(button(
            s,
            ui,
            s.t("Search again", "மீண்டும் தேடு"),
            At::NetScan,
            Kind::Plain,
            true,
        ));
    }
    column![
        title(
            ui,
            s.t("Connect to Wi-Fi", "Wi-Fi இணைப்பு"),
            s.t(
                "Not needed: everything to install is on the stick.",
                "தேவையில்லை: நிறுவத் தேவையான அனைத்தும் இதிலேயே உள்ளன.",
            )
        ),
        list
    ]
    .spacing(14)
    .into()
}

// --- the disk -----------------------------------------------------------------

/// The colours of the parts of a disk, and of the words on them.
fn colours(ui: Ui, look: Look) -> (Color, Color) {
    let white = Color::WHITE;
    match look {
        Look::Windows => (Color::from_rgb8(0x1d, 0x63, 0xc4), white),
        Look::Linux => (Color::from_rgb8(0x0b, 0x7a, 0x87), white),
        Look::Unknown => (Color::from_rgb8(0x7a, 0x5c, 0xb8), white),
        Look::Home => (Color::from_rgb8(0x8a, 0x4b, 0x9c), white),
        Look::Data => (Color::from_rgb8(0x5b, 0x6b, 0x64), white),
        Look::Free => (ui.line(), ui.ink()),
        Look::Ours => (ui.accent(), ui.on_accent()),
    }
}

/// A part gets at least this much of the bar, so that it can be read.
const LEAST_SHARE: f32 = 100.0;

pub fn shares(segments: &[Segment]) -> Vec<f32> {
    let total: u64 = segments.iter().map(|x| x.bytes).sum::<u64>().max(1);
    segments
        .iter()
        .map(|x| (x.bytes as f64 * 1000.0 / total as f64).max(f64::from(LEAST_SHARE)) as f32)
        .collect()
}

fn words<'a>(name: String, size: String, ink: Color) -> El<'a> {
    let line = |t: String, bold: bool| {
        let t = text(t).size(13).color(ink).wrapping(text::Wrapping::None);
        if bold { t.font(nexus_ui::bold()) } else { t }
    };
    column![line(name, true), line(size, false)].into()
}

/// A virtual or unnamed disk has no model to show.
fn disk_name<'a>(s: &Setup, model: &'a str) -> &'a str {
    if model.is_empty() {
        s.t("Disk", "வட்டு")
    } else {
        model
    }
}

fn part_name(s: &Setup, x: &Segment) -> String {
    match x.name.as_str() {
        "Free" => s.t("Free", "காலி").into(),
        _ => x.name.clone(),
    }
}

/// A tiny part's block has no room for "no file system"; the list says it.
fn block_name(s: &Setup, name: &str) -> String {
    match name {
        "no file system" => s.t("Other", "மற்றவை").into(),
        _ => name.into(),
    }
}

/// The disk as a bar; `shares` sets the widths while they move.
fn bar<'a>(s: &Setup, ui: Ui, label: &'a str, segments: &[Segment], shares: &[f32]) -> El<'a> {
    let mut parts = row![].spacing(3).height(52);
    for (x, share) in segments.iter().zip(shares) {
        if *share < 1.0 {
            continue;
        }
        let (fill, ink) = colours(ui, x.look);
        parts = parts.push(
            container(words(part_name(s, x), model::size(x.bytes), ink))
                .padding([7, 7])
                .clip(true)
                .width(Length::FillPortion(*share as u16))
                .height(Length::Fill)
                .style(block(fill, 7.0)),
        );
    }
    column![ui.muted(label).size(13), parts].spacing(4).into()
}

fn whereto(s: &Setup, ui: Ui) -> El<'_> {
    let probe = match &s.probe {
        None => {
            return ui
                .text(s.t("Reading the disks…", "வட்டுகளைப் படிக்கிறது…"))
                .into();
        }
        Some(Err(e)) => return ui.text(e.clone()).into(),
        Some(Ok(p)) => p,
    };
    let disks = s.disks();
    let Some(disk) = s.chosen_disk() else {
        return ui.text(probe.blockers.join(" ")).into();
    };
    let systems: Vec<String> = disk.systems.iter().map(|x| x.name.clone()).collect();
    let on_it = if systems.is_empty() {
        format!("{}, {}.", disk_name(s, &disk.model), model::size(disk.bytes))
    } else {
        match s.lang {
            Lang::English => format!(
                "{}, {}. {} {} on it.",
                disk_name(s, &disk.model),
                model::size(disk.bytes),
                model::and_list(&systems),
                if systems.len() == 1 { "is" } else { "are" }
            ),
            Lang::Tamil => format!(
                "{}, {}. இதில் உள்ளவை: {}.",
                disk_name(s, &disk.model),
                model::size(disk.bytes),
                systems.join(", ")
            ),
        }
    };
    let mut page = column![title(
        ui,
        s.t("Where should NexusOS go?", "NexusOS எங்கு நிறுவப்பட வேண்டும்?"),
        on_it
    )]
    .spacing(10);
    if disks.len() > 1 {
        let mut line = row![].spacing(8);
        for (i, d) in disks.iter().enumerate() {
            let name = format!(
                "{} {} ({})",
                disk_name(s, &d.model),
                model::size(d.bytes),
                model::short_name(d)
            );
            let kind = if i == s.disk {
                Kind::Solid
            } else {
                Kind::Plain
            };
            line = line.push(button(s, ui, name, At::Disk(i), kind, true));
        }
        page = page.push(line.wrap());
    }
    let cards: Vec<El<'_>> = s
        .rows()
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let (icon, name, note) = choice_words(s, r, &systems);
            let refused = r
                .refusal()
                .map(|w| byhand::why(&w.code, &w.message, s.lang));
            let possible = refused.is_none();
            card(
                s,
                ui,
                icon,
                name,
                refused.unwrap_or(note),
                At::Row(i),
                s.row == Some(i),
                possible,
            )
        })
        .collect();
    let per = cards.len().clamp(3, 5);
    page = page.push(grid(cards, per));
    let now = model::before(disk);
    page = page.push(bar(s, ui, s.t("Now", "இப்போது"), &now, &shares(&now)));
    let (after, widths) = s.after_shown();
    if !after.is_empty() {
        page = page.push(bar(s, ui, s.t("After", "பிறகு"), &after, &widths));
    }
    if let Some(r) = s.chosen_row() {
        page = page.push(details(s, ui, &r));
    }
    if s.row.is_some() {
        page = page.push(switch(
            s,
            ui,
            s.t("Encrypt NexusOS", "NexusOS-ஐ குறியாக்கு"),
            s.encrypt,
            At::Encrypt,
        ));
        if s.encrypt {
            page = page.push(
                column![
                    ui.muted(s.t(
                        "Asked at every start. If it is forgotten, nobody can read your files again.",
                        "ஒவ்வொரு தொடக்கத்திலும் கேட்கப்படும். மறந்துவிட்டால் கோப்புகளை யாராலும் படிக்க முடியாது.",
                    ))
                    .size(12),
                    row![
                        field(ui, s.t("Passphrase", "கடவுச்சொற்றொடர்"), At::Passphrase, &s.passphrase, true, At::Passphrase2),
                        field(ui, s.t("Again", "மீண்டும்"), At::Passphrase2, &s.passphrase2, true, At::Next),
                    ]
                    .spacing(8),
                ]
                .spacing(6)
                .max_width(640),
            );
        }
    }
    page.into()
}

fn choice_words(s: &Setup, r: &Row, systems: &[String]) -> (Icon, String, String) {
    let name = match r {
        Row::Choice(c) => c.name.clone(),
        Row::Manual => String::new(),
    };
    match r.mode() {
        Mode::AlongsideWindows | Mode::AlongsideLinux => {
            let title = match s.lang {
                Lang::English => format!("Beside {name}"),
                Lang::Tamil => format!("{name} உடன்"),
            };
            let note = match s.lang {
                Lang::English => format!("Takes some room from {name}. Your files stay."),
                Lang::Tamil => format!("{name}-இலிருந்து சிறிது இடம் எடுக்கும். கோப்புகள் இருக்கும்."),
            };
            (Icon::Beside, title, note)
        }
        Mode::UseFreeSpace => (
            Icon::Free,
            s.t("In the free space", "காலி இடத்தில்").into(),
            s.t(
                "Uses room nobody uses. Nothing else changes.",
                "யாரும் பயன்படுத்தாத இடம். வேறு எதுவும் மாறாது.",
            )
            .into(),
        ),
        Mode::EraseDisk => {
            let note = if systems.is_empty() {
                s.t(
                    "Removes everything on the disk.",
                    "வட்டிலுள்ள அனைத்தையும் நீக்கும்.",
                )
                .into()
            } else {
                match s.lang {
                    Lang::English => format!("{} will be lost.", model::and_list(systems)),
                    Lang::Tamil => format!("{} அழிந்துவிடும்.", systems.join(", ")),
                }
            };
            (
                Icon::Erase,
                s.t("Erase this disk", "இந்த வட்டை அழி").into(),
                note,
            )
        }
        Mode::Manual => (
            Icon::Hand,
            s.t("By hand", "கைமுறை").into(),
            s.t(
                "Make, shrink, format or delete partitions yourself.",
                "பகிர்வுகளை நீங்களே உருவாக்கி, சிறிதாக்கி, வடிவமைத்து, நீக்கலாம்.",
            )
            .into(),
        ),
    }
}

/// What the chosen way needs: a size, or the disk's name.
fn details<'a>(s: &'a Setup, ui: Ui, r: &Row) -> El<'a> {
    let Some(disk) = s.chosen_disk() else {
        return Space::new().into();
    };
    if let Some((min, max)) = s.slider() {
        let mut lines = column![
            row![
                ui.text(s.t("Room for NexusOS", "NexusOS-க்கான இடம்")).size(14),
                ui.slider(min as u32..=max as u32, s.size as u32, Message::SizeTo),
                ui.text(format!("{} GB", s.size)).size(14),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
            ui.muted(format!("{min} – {max} GB")).size(12),
        ]
        .spacing(2);
        if r.mode() == Mode::AlongsideWindows {
            lines = lines.push(
                ui.muted(s.t(
                    "Safest: make the room in Windows itself (Disk Management, Shrink volume), then come back and choose the free space.",
                    "மிகப் பாதுகாப்பானது: Windows-இலேயே இடம் ஒதுக்கி (Disk Management, Shrink volume), பின் இங்கு காலி இடத்தைத் தேர்ந்தெடுக்கவும்.",
                ))
                .size(12),
            );
        }
        return lines.into();
    }
    if r.mode() == Mode::EraseDisk {
        let name = model::short_name(disk);
        let label = match s.lang {
            Lang::English => format!(
                "Everything on this disk will be lost. To go on, type the disk's name: {name}"
            ),
            Lang::Tamil => {
                format!("இந்த வட்டிலுள்ள அனைத்தும் அழியும். தொடர, வட்டின் பெயரைத் தட்டச்சு செய்யவும்: {name}")
            }
        };
        let input = ui
            .text_field("", &s.erase_word)
            .id(At::EraseWord.id())
            .on_input(|v| Message::Typed(At::EraseWord, v))
            .on_submit(Message::Go(At::Next));
        return column![text(label).size(14).color(low(ui)), input]
            .spacing(6)
            .max_width(560)
            .into();
    }
    Space::new().into()
}

// --- partitions by hand ---------------------------------------------------------

fn by_hand(s: &Setup, ui: Ui) -> El<'_> {
    let Some(g) = s.ground() else {
        return Space::new().into();
    };
    let found = s.hand.preview(g);
    let Some(chosen) = s.hand.chosen(&found) else {
        return Space::new().into();
    };
    let shown = byhand::shown(&found, g.disk);
    let look = |i: &hand::Item| match (i.free, i.new, i.mount) {
        (true, ..) => Look::Free,
        (_, true, Some(Use::Root)) => Look::Ours,
        (_, true, Some(_)) => Look::Home,
        _ => match g.part(i) {
            Some(p) if p.windows || p.bitlocker => Look::Windows,
            Some(p) if p.linux.is_some() => Look::Linux,
            _ => Look::Data,
        },
    };
    let sizes: Vec<Segment> = shown
        .iter()
        .map(|i| Segment {
            look: look(i),
            name: byhand::piece_name(g, i, s.lang),
            bytes: i.sectors * g.disk.sector,
            free: None,
        })
        .collect();
    let mut picture = row![].spacing(3).height(64);
    let mut list = column![].spacing(0);
    for (n, ((i, x), share)) in shown.iter().zip(&sizes).zip(shares(&sizes)).enumerate() {
        let (fill, ink) = colours(ui, x.look);
        let at = At::Part(n);
        let on = i.start == chosen.start;
        let (ring, width) = if s.focus == at {
            (ui.accent(), 3.0)
        } else if on {
            (ui.ink(), 3.0)
        } else {
            (Color::TRANSPARENT, 3.0)
        };
        picture = picture.push(
            press(
                container(words(block_name(s, &x.name), model::size(x.bytes), ink))
                    .padding([8, 9])
                    .clip(true)
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .padding(0)
            .width(Length::FillPortion(share as u16))
            .height(Length::Fill)
            .on_press(Message::Go(at))
            .style(move |_, _| press::Style {
                background: Some(Background::Color(fill)),
                text_color: ink,
                border: Border {
                    radius: 8.0.into(),
                    width,
                    color: ring,
                },
                ..press::Style::default()
            }),
        );
        let device = if i.free {
            String::new()
        } else if i.new {
            s.t("new", "புதியது").into()
        } else {
            hand::short(&i.path).to_string()
        };
        let file_system = match (i.format, g.part(i)) {
            (Some(_), _) if i.mount == Some(Use::Swap) => "swap".into(),
            (Some(f), _) => f.name().into(),
            (None, Some(p)) => p.fstype.clone(),
            _ => String::new(),
        };
        let used = i.mount.map_or(String::new(), |m| m.path().to_string());
        let cell = |t: String, w: u16| text(t).size(12).width(Length::FillPortion(w));
        list = list.push(
            ui.row_button(
                row![
                    cell(device, 3),
                    cell(x.name.clone(), 5),
                    cell(model::size(x.bytes), 2),
                    cell(file_system, 2),
                    cell(used, 2),
                ]
                .spacing(8),
                Some(Message::Go(at)),
                on,
                s.focus == at,
            )
            .height(24)
            .width(Length::Fill),
        );
    }
    let problems: Vec<String> = found
        .missing
        .iter()
        .map(|r| byhand::why(r.code, &r.message, s.lang))
        .collect();
    let status = if let Some((code, message)) = &s.hand.note {
        text(byhand::why(code, message, s.lang)).color(low(ui))
    } else if !problems.is_empty() {
        text(problems.join(" ")).color(low(ui))
    } else {
        let swap = found.layout.swap_mib > 0;
        text(match (swap, s.lang) {
            (true, Lang::English) => "Ready. A swap file is made in the system partition.",
            (false, Lang::English) => "Ready.",
            (true, Lang::Tamil) => "தயார். அமைப்புப் பகிர்வில் swap கோப்பு உருவாகும்.",
            (false, Lang::Tamil) => "தயார்.",
        })
        .color(fine(ui))
    };
    let under = match s.lang {
        Lang::English => format!(
            "{}, {} ({}). Choose a part of the disk to change it. Nothing is written until the last question.",
            disk_name(s, &g.disk.model),
            model::size(g.disk.bytes),
            model::short_name(g.disk)
        ),
        Lang::Tamil => format!(
            "{}, {} ({}). மாற்ற, வட்டின் ஒரு பகுதியைத் தேர்ந்தெடுக்கவும். கடைசிக் கேள்வி வரை எதுவும் எழுதப்படாது.",
            disk_name(s, &g.disk.model),
            model::size(g.disk.bytes),
            model::short_name(g.disk)
        ),
    };
    column![
        title(ui, s.t("Partitions by hand", "கைமுறைப் பகிர்வு"), under),
        picture,
        list,
        row![
            container(panel(ui, editor(s, ui, g, chosen))).width(Length::FillPortion(27)),
            container(panel(ui, changes(s, ui, &found))).width(Length::FillPortion(20)),
        ]
        .spacing(10),
        status.size(13),
    ]
    .spacing(8)
    .into()
}

fn editor<'a>(s: &'a Setup, ui: Ui, g: byhand::Ground<'a>, item: &hand::Item) -> El<'a> {
    let mut page = column![].spacing(8);
    let heading = if item.free {
        format!(
            "{} {}",
            model::size(item.sectors * g.disk.sector),
            s.t("free", "காலி")
        )
    } else if item.new {
        format!(
            "{}, {}",
            s.t("New partition", "புதிய பகிர்வு"),
            byhand::piece_name(g, item, s.lang)
        )
    } else {
        format!(
            "{}, {}",
            hand::short(&item.path),
            byhand::piece_name(g, item, s.lang)
        )
    };
    page = page.push(ui.heading(heading));
    let part = g.part(item);
    if let Some(p) = part
        && let Some(r) = hand::protected(g.disk, p)
    {
        let words = if p.esp.is_some() {
            s.t(
                "NexusOS adds its boot files here, beside those of the other systems. It is never formatted or deleted.",
                "NexusOS தன் தொடக்கக் கோப்புகளை மற்ற அமைப்புகளுடையவற்றுக்கு அருகில் சேர்க்கும். இது வடிவமைக்கப்படவோ நீக்கப்படவோ மாட்டாது.",
            )
            .to_string()
        } else {
            byhand::why(r.code, &r.message, s.lang)
        };
        return page.push(ui.muted(words).size(13)).into();
    }
    if item.auto.is_some() {
        return page
            .push(
                ui.muted(s.t(
                    "Made by the installer, because starting needs it.",
                    "தொடங்குவதற்குத் தேவை என்பதால் நிறுவி உருவாக்குகிறது.",
                ))
                .size(13),
            )
            .into();
    }
    let size_label = match part.map(|p| hand::smallest(g.disk, p)) {
        Some(Ok(least)) => Some(format!(
            "{} ({} {})",
            s.t("Size, GB", "அளவு, GB"),
            least.div_ceil(1 << 30),
            s.t("at least", "குறைந்தது")
        )),
        Some(Err(_)) => None,
        None => item.free.then(|| s.t("Size, GB", "அளவு, GB").to_string()),
    };
    if let Some(label) = size_label {
        let input = ui
            .text_field("", &s.hand.size)
            .id(At::HandSize.id())
            .on_input(|v| Message::Typed(At::HandSize, v))
            .on_submit(Message::Go(if item.free {
                At::HandCreate
            } else {
                At::HandApply
            }));
        page = page.push(
            row![
                ui.muted(label).size(13),
                // The field's fill is the panel's: without a line it is not seen.
                container(input).width(112).padding(1).style(outline(ui))
            ]
                .spacing(10)
                .align_y(Alignment::Center),
        );
    }
    let choose = |label: String, at: At, on: bool| {
        let kind = if on { Kind::Solid } else { Kind::Plain };
        button(s, ui, label, at, kind, true)
    };
    let mut uses = row![].spacing(6);
    if part.is_some() {
        uses = uses.push(choose(
            byhand::use_name(None, s.lang).into(),
            At::HandUse(0),
            s.hand.mount.is_none(),
        ));
    }
    for (i, u) in USES.into_iter().enumerate() {
        uses = uses.push(choose(
            byhand::use_name(Some(u), s.lang).into(),
            At::HandUse(i + 1),
            s.hand.mount == Some(u),
        ));
    }
    page = page
        .push(ui.muted(s.t("Use as", "பயன்பாடு")).size(13))
        .push(uses.wrap().vertical_spacing(6));
    let formats = s.formats(g, item);
    if formats {
        let mut systems = row![].spacing(6);
        for (i, f) in FILE_SYSTEMS.into_iter().enumerate() {
            if s.offered(f) {
                systems = systems.push(choose(f.name().into(), At::HandFs(i), s.hand.fs == f));
            }
        }
        page = page.push(
            row![ui.muted(s.t("File system", "கோப்பு முறை")).size(13), systems]
                .spacing(10)
                .align_y(Alignment::Center),
        );
    }
    let typed = |label: String| {
        let input = ui
            .text_field("", &s.hand.typed)
            .id(At::HandTyped.id())
            .on_input(|v| Message::Typed(At::HandTyped, v))
            .on_submit(Message::Go(if s.hand.asking {
                At::HandDelete
            } else {
                At::HandApply
            }));
        column![text(label).size(13).color(low(ui)), input].spacing(4)
    };
    if let Some(p) = part
        && s.asks_name(g, item)
    {
        let name = hand::short(&p.path);
        let what = byhand::piece_name(g, item, s.lang);
        page = page.push(typed(match (s.hand.asking, s.lang) {
            (true, Lang::English) => {
                format!("This deletes {what} and its files. Type {name} to go on.")
            }
            (false, Lang::English) => {
                format!("Everything on {name} will be lost. Type {name} to go on.")
            }
            (true, Lang::Tamil) => {
                format!("{what} மற்றும் அதன் கோப்புகள் நீங்கும். தொடர {name} எனத் தட்டச்சு செய்யவும்.")
            }
            (false, Lang::Tamil) => {
                format!("{name} இலுள்ள அனைத்தும் அழியும். தொடர {name} எனத் தட்டச்சு செய்யவும்.")
            }
        }));
    } else if item.mount == Some(Use::Home) && item.format.is_none() {
        page = page.push(
            ui.muted(s.t("The files on it are kept.", "அதிலுள்ள கோப்புகள் இருக்கும்."))
                .size(13),
        );
    }
    let mut actions = row![].spacing(8);
    if item.free {
        actions = actions.push(button(
            s,
            ui,
            s.t("Create partition", "பகிர்வை உருவாக்கு"),
            At::HandCreate,
            Kind::Solid,
            true,
        ));
    } else {
        actions = actions.push(button(
            s,
            ui,
            s.t("Apply", "பொருத்து"),
            At::HandApply,
            Kind::Solid,
            true,
        ));
        if part.is_some_and(|p| !byhand::must_format(s.hand.mount, p)) {
            let label = if s.hand.format {
                s.t("Do not format", "வடிவமைக்காதே")
            } else {
                s.t("Format it", "வடிவமை")
            };
            actions = actions.push(button(s, ui, label, At::HandFormat, Kind::Plain, true));
        }
        actions = actions.push(button(
            s,
            ui,
            s.t("Delete partition", "பகிர்வை நீக்கு"),
            At::HandDelete,
            Kind::Plain,
            true,
        ));
    }
    page.push(actions.wrap().vertical_spacing(6)).into()
}

fn changes<'a>(s: &'a Setup, ui: Ui, found: &hand::Preview) -> El<'a> {
    let mut list = column![ui.heading(s.t("What will change", "என்ன மாறும்"))].spacing(4);
    let lines: Vec<_> = found
        .lines
        .iter()
        .filter(|l| !matches!(l, hand::What::Esp { .. }))
        .map(|l| byhand::line(l, s.lang))
        .collect();
    if lines.is_empty() {
        list = list.push(ui.muted(s.t("Nothing yet.", "இன்னும் எதுவும் இல்லை.")).size(13));
    }
    for (lost, words) in lines {
        let colour = if lost { low(ui) } else { ui.ink() };
        list = list.push(text(words).size(12).color(colour));
    }
    list.push(Space::new().height(4))
        .push(
            row![
                button(
                    s,
                    ui,
                    s.t("Undo", "மீட்டு"),
                    At::Undo,
                    Kind::Plain,
                    s.hand.can_undo()
                ),
                button(
                    s,
                    ui,
                    s.t("Start again", "முதலிலிருந்து"),
                    At::Reset,
                    Kind::Plain,
                    !s.hand.changes.is_empty()
                ),
                button(
                    s,
                    ui,
                    s.t("Suggest for me", "எனக்குப் பரிந்துரை"),
                    At::Suggest,
                    Kind::Plain,
                    true
                ),
            ]
            .spacing(6)
            .wrap()
            .vertical_spacing(6),
        )
        .into()
}

// --- you, extras, check ---------------------------------------------------------

fn you(s: &Setup, ui: Ui) -> El<'_> {
    let strength = model::strength(&s.password);
    let mut bars = row![].spacing(4);
    for i in 0..4 {
        let fill = if i < strength { ui.accent() } else { ui.line() };
        bars = bars.push(
            container(Space::new())
                .width(28)
                .height(5)
                .style(block(fill, 2.0)),
        );
    }
    let word = match strength {
        0 => "",
        1 => s.t("Weak", "பலவீனம்"),
        2 => s.t("Fair", "பரவாயில்லை"),
        3 => s.t("Good", "நன்று"),
        _ => s.t("Strong", "வலிமை"),
    };
    let mut zones = row![].spacing(4);
    for (i, z) in s.found_zones().into_iter().enumerate() {
        let kind = if *z == s.zone {
            Kind::Solid
        } else {
            Kind::Plain
        };
        zones = zones.push(button(s, ui, z.clone(), At::Zone(i), kind, true));
    }
    let hour = |i: usize, label: &'static str| {
        let kind = if s.h12 == (i == 1) {
            Kind::Solid
        } else {
            Kind::Plain
        };
        button(s, ui, label, At::Hour(i), kind, true)
    };
    let form = column![
        field(
            ui,
            s.t("Your name", "உங்கள் பெயர்"),
            At::Name,
            &s.full_name,
            false,
            At::User
        ),
        row![
            field(
                ui,
                s.t("Account name", "கணக்குப் பெயர்"),
                At::User,
                &s.username,
                false,
                At::Host
            ),
            field(
                ui,
                s.t("Computer name", "கணினிப் பெயர்"),
                At::Host,
                &s.hostname,
                false,
                At::Password
            ),
        ]
        .spacing(10),
        row![
            field(
                ui,
                s.t("Password", "கடவுச்சொல்"),
                At::Password,
                &s.password,
                true,
                At::Password2
            ),
            field(
                ui,
                s.t("Password again", "மீண்டும் கடவுச்சொல்"),
                At::Password2,
                &s.password2,
                true,
                At::Next
            ),
        ]
        .spacing(10),
        row![bars, ui.muted(word).size(12)]
            .spacing(8)
            .align_y(Alignment::Center),
        field(
            ui,
            s.t(
                "Time zone: type a city to search",
                "நேர மண்டலம்: ஊர் பெயரைத் தட்டச்சு செய்யவும்"
            ),
            At::ZoneSearch,
            &s.zone_search,
            false,
            At::Zone(0)
        ),
        zones.wrap(),
        row![
            ui.muted(s.t("Clock", "கடிகாரம்")).size(13),
            hour(0, "24 h"),
            hour(1, "12 h")
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(9)
    .max_width(640);
    column![
        title(
            ui,
            s.t(
                "Who will use this computer?",
                "இந்தக் கணினியை யார் பயன்படுத்துவார்?"
            ),
            ""
        ),
        form
    ]
    .spacing(12)
    .into()
}

fn extras(s: &Setup, ui: Ui) -> El<'_> {
    let fonts = column![
        switch(
            s,
            ui,
            s.t(
                "Microsoft core fonts (Arial, Times New Roman…)",
                "Microsoft எழுத்துருக்கள் (Arial, Times New Roman…)"
            ),
            s.fonts,
            At::Fonts
        ),
        ui.muted(
            "Turning this on accepts Microsoft's licence for the TrueType core fonts for the Web: \
             they may be installed and used, but not sold or changed. They are downloaded from the \
             internet while installing; without a connection they are left out."
        )
        .size(12),
    ]
    .spacing(8);
    let mut page = column![
        title(
            ui,
            s.t("Extras", "கூடுதல்"),
            s.t("Both can be added later too.", "இரண்டையும் பின்னரும் சேர்க்கலாம்.")
        ),
        panel(ui, fonts)
    ]
    .spacing(12)
    .max_width(720);
    if s.has_nvidia() {
        page = page.push(panel(
            ui,
            column![
                switch(
                    s,
                    ui,
                    s.t("NVIDIA's own graphics driver", "NVIDIA-வின் சொந்த இயக்கி"),
                    s.nvidia,
                    At::Nvidia,
                ),
                ui.muted(s.t(
                    "Downloaded while installing; needs internet. Without it the open driver is used.",
                    "நிறுவும்போது பதிவிறக்கப்படும்; இணையம் தேவை.",
                ))
                .size(12),
            ]
            .spacing(8),
        ));
    }
    page.into()
}

fn check(s: &Setup, ui: Ui) -> El<'_> {
    let mut page = column![title(
        ui,
        s.t("Check before installing", "நிறுவும் முன் சரிபார்க்கவும்"),
        s.t(
            "This is the last question. After it, the disk is changed.",
            "இதுவே கடைசிக் கேள்வி. இதன்பின் வட்டு மாற்றப்படும்."
        )
    )]
    .spacing(10);
    let plan = match &s.plan {
        None => {
            return page
                .push(ui.text(s.t("Working out the changes…", "மாற்றங்களைக் கணக்கிடுகிறது…")))
                .into();
        }
        Some(Err(why)) => {
            return page
                .push(
                    text(byhand::why(&why.code, &why.message, s.lang))
                        .size(15)
                        .color(low(ui)),
                )
                .into();
        }
        Some(Ok(p)) => p,
    };
    if let Some(disk) = s.chosen_disk() {
        let now = model::before(disk);
        let after = s.after_of(plan);
        page = page
            .push(bar(
                s,
                ui,
                s.t("The disk now", "இப்போதைய வட்டு"),
                &now,
                &shares(&now),
            ))
            .push(bar(
                s,
                ui,
                s.t("The disk afterwards", "நிறுவிய பின் வட்டு"),
                &after,
                &shares(&after),
            ));
    }
    let mut will = column![ui.heading(s.t("What will change", "என்ன மாறும்"))].spacing(5);
    for change in &plan.changes {
        let colour = if plan.losing.contains(change) {
            low(ui)
        } else {
            ui.ink()
        };
        will = will.push(text(change.clone()).size(12).color(colour));
    }
    let mut stays = column![].spacing(5);
    if !plan.erases.is_empty() {
        stays = stays.push(
            text(s.t("Will be lost", "அழியும்"))
                .size(15)
                .font(nexus_ui::bold())
                .color(low(ui)),
        );
        for name in &plan.erases {
            stays = stays.push(text(name.clone()).size(13).color(low(ui)));
        }
    }
    stays = stays.push(
        text(s.t("Stays untouched", "மாறாமல் இருக்கும்"))
            .size(15)
            .font(nexus_ui::bold())
            .color(fine(ui)),
    );
    if plan.keeps.is_empty() {
        stays = stays.push(ui.muted(s.t("Nothing", "எதுவும் இல்லை")).size(13));
    }
    for name in &plan.keeps {
        stays = stays.push(ui.text(name.clone()).size(13));
    }
    page = page.push(
        row![
            container(panel(ui, will)).width(Length::FillPortion(3)),
            container(panel(ui, stays)).width(Length::FillPortion(2)),
        ]
        .spacing(12),
    );
    for warning in &plan.warnings {
        page = page.push(
            row![
                ui.text("!").font(nexus_ui::bold()).color(ui.accent()),
                ui.text(warning.clone()).size(13)
            ]
            .spacing(8),
        );
    }
    page.into()
}

// --- installing and the end -----------------------------------------------------

fn log_view(s: &Setup, ui: Ui) -> El<'_> {
    if !s.show_log {
        return Space::new().into();
    }
    ui.well(
        ui.scroll(
            text(s.log.clone())
                .size(11)
                .font(nexus_ui::mono())
                .color(ui.ink()),
        )
        .anchor_bottom()
        .height(130)
        .width(Length::Fill),
        10.0,
    )
    .padding(10)
    .max_width(640)
    .into()
}

fn log_button(s: &Setup, ui: Ui) -> El<'_> {
    let label = if s.show_log {
        s.t("Hide the log", "பதிவை மறை")
    } else {
        s.t("Show the log", "பதிவைக் காட்டு")
    };
    button(s, ui, label, At::Log, Kind::Plain, true)
}

const TIPS: [[&str; 4]; 4] = [
    [
        "Find anything with Alt + Space",
        "Apps, files, settings and sums, from one box.",
        "Alt + Space-ஆல் எதையும் தேடுங்கள்",
        "செயலிகள், கோப்புகள், அமைப்புகள், கணக்குகள், ஒரே பெட்டியில்.",
    ],
    [
        "Snip with Win + Shift + S",
        "A part, a window or the whole screen. Draw on it at once.",
        "Win + Shift + S-ஆல் திரைப்பிடிப்பு",
        "ஒரு பகுதி, சாளரம் அல்லது முழுத்திரை. உடனே வரையலாம்.",
    ],
    [
        "Swipe up with three fingers",
        "See every window and workspace.",
        "மூன்று விரல்களால் மேலே தேயுங்கள்",
        "எல்லாச் சாளரங்களையும் பணியிடங்களையும் காணலாம்.",
    ],
    [
        "Your other systems are safe",
        "Choose one of them each time the computer starts.",
        "உங்கள் மற்ற அமைப்புகள் பாதுகாப்பாக உள்ளன",
        "கணினி தொடங்கும்போதெல்லாம் ஒன்றைத் தேர்ந்தெடுக்கலாம்.",
    ],
];

fn installing(s: &Setup, ui: Ui) -> El<'_> {
    let mut at = usize::from(s.percent / 25).min(TIPS.len() - 1);
    // Nothing is said about other systems where there are none.
    if at == 3 && !s.keeps_others() {
        at = 0;
    }
    let [en, en_more, ta, ta_more] = TIPS[at];
    let middle = column![
        art::ring(ui, s.percent, false, 150.0),
        text(format!("{} %", s.percent))
            .size(30)
            .font(nexus_ui::bold())
            .color(ui.ink()),
        ui.muted(s.now.clone()).size(15),
        Space::new().height(10),
        ui.heading(s.t(en, ta)),
        ui.muted(s.t(en_more, ta_more)).size(14),
        log_view(s, ui),
    ]
    .spacing(8)
    .align_x(Alignment::Center);
    column![
        steps(s, ui),
        container(middle)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .padding([0.0, SIDE]),
        row![
            container(
                ui.muted(s.t(
                    "Keep the charger plugged in. The computer will not sleep or lock until this ends.",
                    "மின்னூட்டியை இணைத்தே வைக்கவும். முடியும் வரை கணினி உறங்காது, பூட்டாது.",
                ))
                .size(13)
            )
            .width(Length::Fill),
            log_button(s, ui),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .padding(Padding::from([10.0, SIDE]).bottom(14)),
    ]
    .into()
}

fn done(s: &Setup, ui: Ui) -> El<'_> {
    let mut page: widget::Column<'_, Message> = column![].spacing(10).align_x(Alignment::Center);
    let heading = |t: &str| {
        text(t.to_string())
            .size(32)
            .font(nexus_ui::bold())
            .color(ui.ink())
    };
    let mut actions = row![].spacing(10);
    match &s.outcome {
        Some(Outcome::Installed { warnings, others }) => {
            page = page
                .push(art::ring(ui, 100, true, 140.0))
                .push(heading(s.t("NexusOS is installed", "NexusOS நிறுவப்பட்டது")))
                .push(
                    ui.muted(s.t(
                        "Restart, and take out the USB stick when the screen turns black.",
                        "மறுதொடக்கம் செய்து, திரை கருப்பானதும் USB-ஐ எடுக்கவும்.",
                    ))
                    .size(15),
                );
            if others.iter().any(|o| !o.starts_with("Windows")) {
                page = page.push(
                    ui.muted(s.t(
                        "NexusOS keeps the clock in local time, as Windows does. If another Linux now shows a wrong time, run this there:  timedatectl set-local-rtc 1",
                        "NexusOS, Windows போல உள்ளூர் நேரத்தை வைக்கிறது. மற்ற Linux தவறான நேரம் காட்டினால் அங்கு இயக்கவும்:  timedatectl set-local-rtc 1",
                    ))
                    .size(13),
                );
            }
            for w in warnings {
                page = page.push(ui.muted(w.clone()).size(12));
            }
            actions = actions
                .push(button(
                    s,
                    ui,
                    s.t("Restart now", "இப்போதே மறுதொடக்கம்"),
                    At::Restart,
                    Kind::Solid,
                    true,
                ))
                .push(button(
                    s,
                    ui,
                    s.t("Keep trying it", "தொடர்ந்து பயன்படுத்து"),
                    At::Try,
                    Kind::Plain,
                    true,
                ));
        }
        Some(Outcome::Failed {
            message,
            disk_state,
        }) => {
            page = page
                .push(heading(
                    s.t("The installation failed", "நிறுவல் தோல்வியடைந்தது"),
                ))
                .push(ui.text(message.clone()).size(15))
                .push(ui.heading(disk_state.clone()));
        }
        None => {}
    }
    actions = actions.push(log_button(s, ui)).push(button(
        s,
        ui,
        s.t("Save the log", "பதிவைச் சேமி"),
        At::SaveLog,
        Kind::Plain,
        true,
    ));
    page = page.push(actions).push(log_view(s, ui));
    if let Some(saved) = &s.saved {
        page = page.push(ui.muted(saved.clone()).size(12));
    }
    ui.scroll(container(page).center_x(Length::Fill).padding([30.0, SIDE]))
        .id(PAGE)
        .height(Length::Fill)
        .into()
}
