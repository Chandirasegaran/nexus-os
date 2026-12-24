//! The screens: steps at the side, one question, Back and Next at fixed places.

use crate::model::{self, KEYBOARDS, Look, Segment};
use crate::{At, Lang, Message, Outcome, Row, Screen, Setup};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding,
    widget::{Space, column, container, row, text},
};
use nexus_installer::answers::Mode;
use nexus_ui::{Kind, Ui};

type El<'a> = Element<'a, Message>;

const SIDE: f32 = 184.0;

pub fn page(s: &Setup, ui: Ui) -> El<'_> {
    let body = match s.screen {
        Screen::Welcome => welcome(s, ui),
        Screen::Keyboard => keyboard(s, ui),
        Screen::Network => network(s, ui),
        Screen::Where => whereto(s, ui),
        Screen::You => you(s, ui),
        Screen::Extras => extras(s, ui),
        Screen::Check => check(s, ui),
        Screen::Installing => installing(s, ui),
        Screen::Done => done(s, ui),
    };
    let title = text(heading(s))
        .size(24)
        .font(nexus_ui::bold())
        .color(ui.ink());
    let mut main = column![
        container(title).padding(Padding::from([20, 32]).bottom(12)),
        ui.scroll(
            container(body)
                .padding(Padding::from([4, 32]).bottom(16))
                .width(Length::Fill)
        )
        .height(Length::Fill),
    ];
    if !matches!(
        s.screen,
        Screen::Welcome | Screen::Installing | Screen::Done
    ) {
        main = main.push(footer(s, ui));
    }
    row![side(s, ui), main.width(Length::Fill)]
        .height(Length::Fill)
        .into()
}

fn heading(s: &Setup) -> &str {
    match s.screen {
        Screen::Welcome => s.t("Welcome to NexusOS", "NexusOS-க்கு வரவேற்கிறோம்"),
        Screen::Keyboard => s.t("Which keyboard?", "எந்த விசைப்பலகை?"),
        Screen::Network => s.t("Connect to Wi-Fi", "Wi-Fi இணைப்பு"),
        Screen::Where => s.t("Where should NexusOS go?", "NexusOS எங்கு நிறுவப்பட வேண்டும்?"),
        Screen::You => s.t("About you", "உங்களைப் பற்றி"),
        Screen::Extras => s.t("Extras", "கூடுதல்"),
        Screen::Check => s.t("Check before installing", "நிறுவும் முன் சரிபார்க்கவும்"),
        Screen::Installing => s.t("Installing NexusOS", "NexusOS நிறுவப்படுகிறது"),
        Screen::Done => match s.outcome {
            Some(Outcome::Installed { .. }) => s.t("NexusOS is installed", "NexusOS நிறுவப்பட்டது"),
            _ => s.t("The installation failed", "நிறுவல் தோல்வியடைந்தது"),
        },
    }
}

fn side(s: &Setup, ui: Ui) -> El<'_> {
    let steps = [
        (Screen::Welcome, s.t("Welcome", "வரவேற்பு")),
        (Screen::Keyboard, s.t("Keyboard", "விசைப்பலகை")),
        (Screen::Network, s.t("Network", "இணையம்")),
        (Screen::Where, s.t("Where", "இடம்")),
        (Screen::You, s.t("You", "நீங்கள்")),
        (Screen::Extras, s.t("Extras", "கூடுதல்")),
        (Screen::Check, s.t("Check", "சரிபார்")),
        (Screen::Installing, s.t("Install", "நிறுவல்")),
    ];
    let mut list = column![].spacing(4);
    for (screen, name) in steps {
        let here = screen == s.screen || (s.screen == Screen::Done && screen == Screen::Installing);
        let color = if here {
            ui.on_accent()
        } else if screen < s.screen {
            ui.ink()
        } else {
            ui.mute()
        };
        let fill = if here {
            ui.accent()
        } else {
            Color::TRANSPARENT
        };
        list = list.push(
            container(text(name).size(14).color(color))
                .padding([7, 12])
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: Border {
                        radius: 8.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
        );
    }
    let fill = ui.panel_fill();
    container(list.padding([20, 12]))
        .width(SIDE)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(fill.into()),
            ..container::Style::default()
        })
        .into()
}

fn button<'a>(s: &Setup, ui: Ui, label: &'a str, at: At, kind: Kind, on: bool) -> El<'a> {
    ui.button(label, kind, on.then_some(Message::Go(at)), s.focus == at)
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
        Screen::Check => "",
        _ => s.missing().unwrap_or(""),
    };
    let next: El<'_> = match s.screen {
        Screen::Check => ui
            .button(
                install_button(s),
                Kind::Solid,
                s.missing().is_none().then_some(Message::Go(At::Next)),
                s.focus == At::Next,
            )
            .into(),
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
    column![
        ui.rule(),
        row![
            back,
            container(ui.muted(why).size(12))
                .width(Length::Fill)
                .align_x(Alignment::End),
            next
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .padding([12, 32]),
    ]
    .into()
}

/// A choice that may be long: a title, more below, and the accent when chosen.
fn choice<'a>(
    s: &Setup,
    ui: Ui,
    title: String,
    note: String,
    at: At,
    on: bool,
    possible: bool,
) -> El<'a> {
    let (ink, faint) = if on {
        (ui.on_accent(), ui.on_accent())
    } else if possible {
        (ui.ink(), ui.mute())
    } else {
        (ui.mute(), ui.mute())
    };
    let mut lines = column![text(title).size(14).color(ink)].spacing(3);
    if !note.is_empty() {
        lines = lines.push(text(note).size(12).color(faint));
    }
    ui.tile_button(
        container(lines).padding([8, 12]).width(Length::Fill),
        possible.then_some(Message::Go(at)),
        on,
        s.focus == at,
    )
    .width(Length::Fill)
    .into()
}

fn field<'a>(ui: Ui, label: &'a str, at: At, value: &str, secure: bool, submit: At) -> El<'a> {
    let input = ui
        .text_field("", value)
        .id(at.id())
        .secure(secure)
        .on_input(move |v| Message::Typed(at, v))
        .on_submit(Message::Go(submit));
    column![ui.muted(label).size(12), input].spacing(4).into()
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

fn welcome(s: &Setup, ui: Ui) -> El<'_> {
    let lang = |i: usize, name: &'static str| -> El<'_> {
        let on = (s.lang == Lang::English) == (i == 0);
        ui.button(
            name,
            if on { Kind::Solid } else { Kind::Plain },
            Some(Message::Go(At::Lang(i))),
            s.focus == At::Lang(i),
        )
        .into()
    };
    column![
        ui.muted(s.t("Language", "மொழி")).size(12),
        row![lang(0, "English"), lang(1, "தமிழ்")].spacing(8),
        Space::new().height(16),
        ui.text(s.t(
            "You can look around first, or install NexusOS on this computer. Nothing on the disks changes until the last question.",
            "முதலில் பயன்படுத்திப் பார்க்கலாம், அல்லது இந்தக் கணினியில் நிறுவலாம். கடைசிக் கேள்வி வரை வட்டில் எதுவும் மாறாது.",
        ))
        .size(15),
        Space::new().height(16),
        row![
            button(s, ui, s.t("Try NexusOS", "பயன்படுத்திப் பார்"), At::Try, Kind::Plain, true),
            button(s, ui, s.t("Install NexusOS", "NexusOS-ஐ நிறுவு"), At::Start, Kind::Solid, true),
        ]
        .spacing(12),
    ]
    .spacing(8)
    .max_width(560)
    .into()
}

fn keyboard(s: &Setup, ui: Ui) -> El<'_> {
    let mut grid = column![].spacing(4);
    for pair in (0..KEYBOARDS.len()).collect::<Vec<_>>().chunks(2) {
        let mut line = row![].spacing(8);
        for &i in pair {
            line = line.push(
                ui.row_button(
                    text(KEYBOARDS[i].0).size(14),
                    Some(Message::Go(At::Layout(i))),
                    s.layout == i,
                    s.focus == At::Layout(i),
                )
                .height(36),
            );
        }
        grid = grid.push(line);
    }
    column![
        grid,
        field(
            ui,
            s.t("Type here to try it", "இங்கு தட்டச்சு செய்து பாருங்கள்"),
            At::TryField,
            &s.try_text,
            false,
            At::Next
        ),
    ]
    .spacing(16)
    .max_width(640)
    .into()
}

fn network(s: &Setup, ui: Ui) -> El<'_> {
    let mut list = column![
        ui.muted(s.t(
            "Not needed: everything to install is on the stick.",
            "தேவையில்லை: நிறுவத் தேவையான அனைத்தும் இதிலேயே உள்ளன.",
        ))
        .size(13)
    ]
    .spacing(4)
    .max_width(560);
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
                    text(n.ssid.clone()).size(14).width(Length::Fill),
                    text(note).size(12)
                ],
                Some(Message::Go(At::Net(i))),
                s.net_pick.as_ref() == Some(&n.ssid),
                s.focus == At::Net(i),
            )
            .height(36),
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
    list.into()
}

fn color(ui: Ui, look: Look) -> Color {
    match look {
        Look::Windows => Color::from_rgb8(0x3b, 0x82, 0xf6),
        Look::Linux => Color::from_rgb8(0xe8, 0x78, 0x5a),
        Look::Unknown => Color::from_rgb8(0x9b, 0x7e, 0xd9),
        Look::Data => ui.mute().scale_alpha(0.55),
        Look::Free => ui.line(),
        Look::Ours => ui.accent(),
    }
}

fn block(fill: Color) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// The disk as a bar, and what each part of it is.
fn picture<'a>(s: &Setup, ui: Ui, segments: &[Segment]) -> El<'a> {
    let total: u64 = segments.iter().map(|x| x.bytes).sum::<u64>().max(1);
    let mut bar = row![].spacing(2).height(28);
    let mut legend = row![].spacing(16);
    for x in segments {
        // Small parts stay visible.
        let share = (x.bytes.saturating_mul(1000) / total).max(12) as u16;
        bar = bar.push(
            container(Space::new())
                .width(Length::FillPortion(share))
                .height(Length::Fill)
                .style(block(color(ui, x.look))),
        );
        // Boot files and the like are too small to matter to a person.
        if x.bytes < 2 << 30 && matches!(x.look, Look::Data | Look::Free) {
            continue;
        }
        let mut words = format!("{} · {}", x.name, model::size(x.bytes));
        if let Some(free) = x.free {
            words += &format!(" · {} {}", model::size(free), s.t("free", "காலி"));
        }
        legend = legend.push(
            row![
                container(Space::new())
                    .width(10)
                    .height(10)
                    .style(block(color(ui, x.look))),
                ui.text(words).size(12)
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    column![bar, legend.wrap().vertical_spacing(4)]
        .spacing(8)
        .into()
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
    let mut page = column![].spacing(10);
    if disks.len() > 1 {
        let mut line = row![].spacing(8);
        for (i, d) in disks.iter().enumerate() {
            let name = format!(
                "{} {} ({})",
                d.model,
                model::size(d.bytes),
                model::short_name(d)
            );
            line = line.push(ui.button(
                name,
                if i == s.disk {
                    Kind::Solid
                } else {
                    Kind::Plain
                },
                Some(Message::Go(At::Disk(i))),
                s.focus == At::Disk(i),
            ));
        }
        page = page.push(line.wrap());
    }
    page = page.push(picture(s, ui, &model::before(disk)));
    for (i, r) in s.rows().iter().enumerate() {
        let title = match r.mode() {
            Mode::AlongsideWindows | Mode::AlongsideLinux => {
                let name = match r {
                    Row::Choice(c) => c.name.clone(),
                    Row::Manual => String::new(),
                };
                match s.lang {
                    Lang::English => format!("Beside what is here: take room from {name}"),
                    Lang::Tamil => format!("இருப்பவற்றுடன்: {name}-இலிருந்து இடம் எடு"),
                }
            }
            Mode::UseFreeSpace => s.t("In the free space", "காலி இடத்தில்").into(),
            Mode::EraseDisk => s.t("Erase this disk", "இந்த வட்டை அழித்து நிறுவு").into(),
            Mode::Manual => s
                .t("By hand: choose partitions", "கைமுறை: பகிர்வுகளைத் தேர்ந்தெடு")
                .into(),
        };
        let mut note = r.refusal().map(|w| w.message.clone()).unwrap_or_default();
        if r.mode() == Mode::EraseDisk && note.is_empty() {
            let lost: Vec<String> = disk.systems.iter().map(|x| x.name.clone()).collect();
            if !lost.is_empty() {
                note = match s.lang {
                    Lang::English => format!("{} will be lost.", model::and_list(&lost)),
                    Lang::Tamil => format!("{} அழிந்துவிடும்.", lost.join(", ")),
                };
            }
        }
        if r.mode() == Mode::AlongsideWindows && note.is_empty() {
            note = s
                .t(
                    "Safest: make the room in Windows itself (Disk Management, Shrink volume), then come back and choose the free space.",
                    "மிகப் பாதுகாப்பானது: Windows-இலேயே இடம் ஒதுக்கி (Disk Management, Shrink volume), பின் இங்கு காலி இடத்தைத் தேர்ந்தெடுக்கவும்.",
                )
                .into();
        }
        let on = s.row == Some(i);
        page = page.push(choice(
            s,
            ui,
            title,
            note,
            At::Row(i),
            on,
            r.refusal().is_none(),
        ));
        if on {
            page = page.push(container(details(s, ui, r)).padding(Padding::ZERO.left(12)));
        }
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
                .spacing(6),
            );
        }
    }
    page.max_width(680).into()
}

/// What the chosen way needs: a size, the disk's name, or partitions.
fn details<'a>(s: &'a Setup, ui: Ui, r: &Row) -> El<'a> {
    let Some(disk) = s.chosen_disk() else {
        return Space::new().into();
    };
    if let Some((min, max)) = s.slider() {
        return column![
            ui.text(format!(
                "{} {} GB",
                s.t("Room for NexusOS:", "NexusOS-க்கான இடம்:"),
                s.size
            ))
            .size(13),
            ui.slider(min as u32..=max as u32, s.size as u32, Message::SizeTo),
            row![
                ui.muted(format!("{min} GB")).size(11).width(Length::Fill),
                ui.muted(format!("{max} GB")).size(11)
            ],
        ]
        .spacing(2)
        .into();
    }
    match r.mode() {
        Mode::EraseDisk => {
            let name = model::short_name(disk);
            let label = match s.lang {
                Lang::English => format!("To erase it, type the disk's name: {name}"),
                Lang::Tamil => format!("அழிக்க, வட்டின் பெயரைத் தட்டச்சு செய்யவும்: {name}"),
            };
            let input = ui
                .text_field("", &s.erase_word)
                .id(At::EraseWord.id())
                .on_input(|v| Message::Typed(At::EraseWord, v))
                .on_submit(Message::Go(At::Next));
            column![ui.muted(label).size(12), input].spacing(4).into()
        }
        Mode::Manual => {
            let pick = |label: &'a str, chosen: Option<usize>, at: fn(usize) -> At| -> El<'a> {
                let mut line = row![ui.muted(label).size(12).width(130)].spacing(4);
                for (i, p) in disk.partitions.iter().enumerate() {
                    let name = format!(
                        "{} {}",
                        p.path.rsplit('/').next().unwrap_or(""),
                        model::size(p.sectors * disk.sector)
                    );
                    line = line.push(ui.button(
                        name,
                        if chosen == Some(i) {
                            Kind::Solid
                        } else {
                            Kind::Plain
                        },
                        Some(Message::Go(at(i))),
                        s.focus == at(i),
                    ));
                }
                line.align_y(Alignment::Center).wrap().into()
            };
            let mut lines = column![
                pick(
                    s.t("NexusOS (formatted)", "NexusOS (அழிக்கப்படும்)"),
                    s.root,
                    At::Root
                ),
                pick(s.t("EFI (kept)", "EFI (அப்படியே)"), s.esp, At::Esp),
            ]
            .spacing(6);
            if s.encrypt {
                lines = lines.push(pick(
                    s.t("/boot (formatted)", "/boot (அழிக்கப்படும்)"),
                    s.boot,
                    At::Boot,
                ));
            }
            lines.into()
        }
        _ => Space::new().into(),
    }
}

fn you(s: &Setup, ui: Ui) -> El<'_> {
    let strength = model::strength(&s.password);
    let mut bars = row![].spacing(4);
    for i in 0..4 {
        let fill = if i < strength { ui.accent() } else { ui.line() };
        bars = bars.push(
            container(Space::new())
                .width(28)
                .height(5)
                .style(block(fill)),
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
        zones = zones.push(ui.button(
            z.clone(),
            if *z == s.zone {
                Kind::Solid
            } else {
                Kind::Plain
            },
            Some(Message::Go(At::Zone(i))),
            s.focus == At::Zone(i),
        ));
    }
    let hour = |i: usize, label: &'static str| {
        ui.button(
            label,
            if s.h12 == (i == 1) {
                Kind::Solid
            } else {
                Kind::Plain
            },
            Some(Message::Go(At::Hour(i))),
            s.focus == At::Hour(i),
        )
    };
    column![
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
            ui.muted(s.t("Clock", "கடிகாரம்")).size(12),
            hour(0, "24 h"),
            hour(1, "12 h")
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10)
    .max_width(640)
    .into()
}

fn extras(s: &Setup, ui: Ui) -> El<'_> {
    let mut page = column![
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
    .spacing(10)
    .max_width(600);
    if s.has_nvidia() {
        page = page
            .push(switch(
                s,
                ui,
                s.t("NVIDIA's own graphics driver", "NVIDIA-வின் சொந்த இயக்கி"),
                s.nvidia,
                At::Nvidia,
            ))
            .push(
                ui.muted(s.t(
                    "Downloaded while installing; needs internet. Without it the open driver is used.",
                    "நிறுவும்போது பதிவிறக்கப்படும்; இணையம் தேவை.",
                ))
                .size(12),
            );
    }
    page.into()
}

fn check(s: &Setup, ui: Ui) -> El<'_> {
    let plan = match &s.plan {
        None => {
            return ui
                .text(s.t("Working out the changes…", "மாற்றங்களைக் கணக்கிடுகிறது…"))
                .into();
        }
        Some(Err(why)) => return ui.text(why.message.clone()).size(15).into(),
        Some(Ok(p)) => p,
    };
    let mut page = column![].spacing(8).max_width(680);
    if let Some(disk) = s.chosen_disk() {
        page = page
            .push(ui.muted(s.t("Now", "இப்போது")).size(12))
            .push(picture(s, ui, &model::before(disk)))
            .push(ui.muted(s.t("After", "பிறகு")).size(12))
            .push(picture(s, ui, &model::after(disk, &plan.layout)));
    }
    if !plan.erases.is_empty() {
        page = page.push(ui.heading(format!(
            "{} {}",
            s.t("Will be lost:", "அழியும்:"),
            plan.erases.join(", ")
        )));
    }
    if !plan.keeps.is_empty() {
        page = page.push(ui.heading(format!(
            "{} {}",
            s.t("Stays untouched:", "மாறாமல் இருக்கும்:"),
            plan.keeps.join(", ")
        )));
    }
    for change in &plan.changes {
        page = page.push(row![ui.muted("•"), ui.text(change.clone()).size(13)].spacing(8));
    }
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

fn log_view(s: &Setup, ui: Ui) -> El<'_> {
    let toggle = button(
        s,
        ui,
        if s.show_log {
            s.t("Hide the log", "பதிவை மறை")
        } else {
            s.t("Show the log", "பதிவைக் காட்டு")
        },
        At::Log,
        Kind::Plain,
        true,
    );
    let mut page = column![toggle].spacing(8);
    if s.show_log {
        page = page.push(
            ui.well(
                ui.scroll(
                    text(s.log.clone())
                        .size(11)
                        .font(nexus_ui::mono())
                        .color(ui.ink()),
                )
                .anchor_bottom()
                .height(220)
                .width(Length::Fill),
                8.0,
            )
            .padding(10),
        );
    }
    page.into()
}

fn installing(s: &Setup, ui: Ui) -> El<'_> {
    let done = u16::from(s.percent.min(100));
    let part = |share: u16, fill: Color| {
        container(Space::new())
            .width(Length::FillPortion(share))
            .height(Length::Fill)
            .style(block(fill))
    };
    let mut bar = row![].height(10);
    if done > 0 {
        bar = bar.push(part(done, ui.accent()));
    }
    if done < 100 {
        bar = bar.push(part(100 - done, ui.line()));
    }
    column![
        ui.text(s.now.clone()).size(15),
        bar,
        ui.muted(format!("{done} %")).size(12),
        ui.muted(s.t(
            "Keep the charger plugged in. The computer will not sleep or lock until this ends.",
            "மின்னூட்டியை இணைத்தே வைக்கவும். முடியும் வரை கணினி உறங்காது, பூட்டாது.",
        ))
        .size(13),
        log_view(s, ui),
    ]
    .spacing(12)
    .max_width(640)
    .into()
}

fn done(s: &Setup, ui: Ui) -> El<'_> {
    let mut page = column![].spacing(10).max_width(640);
    match &s.outcome {
        Some(Outcome::Installed { warnings, others }) => {
            page = page.push(
                ui.text(s.t(
                    "Restart the computer and take out the USB stick when the screen turns black.",
                    "கணினியை மறுதொடக்கம் செய்து, திரை கருப்பானதும் USB-ஐ எடுக்கவும்.",
                ))
                .size(15),
            );
            if others.iter().any(|o| !o.starts_with("Windows")) {
                page = page.push(
                    ui.text(s.t(
                        "NexusOS keeps the clock in local time, as Windows does. If another Linux now shows a wrong time, run this there:  timedatectl set-local-rtc 1",
                        "NexusOS, Windows போல உள்ளூர் நேரத்தை வைக்கிறது. மற்ற Linux தவறான நேரம் காட்டினால் அங்கு இயக்கவும்:  timedatectl set-local-rtc 1",
                    ))
                    .size(13),
                );
            }
            for w in warnings {
                page = page.push(ui.muted(w.clone()).size(12));
            }
            page = page.push(button(
                s,
                ui,
                s.t("Restart now", "இப்போதே மறுதொடக்கம்"),
                At::Restart,
                Kind::Solid,
                true,
            ));
        }
        Some(Outcome::Failed {
            message,
            disk_state,
        }) => {
            page = page
                .push(ui.text(message.clone()).size(15))
                .push(ui.heading(disk_state.clone()));
        }
        None => {}
    }
    page = page.push(log_view(s, ui)).push(button(
        s,
        ui,
        s.t("Save the log", "பதிவைச் சேமி"),
        At::SaveLog,
        Kind::Plain,
        true,
    ));
    if let Some(saved) = &s.saved {
        page = page.push(ui.muted(saved.clone()).size(12));
    }
    page.into()
}
