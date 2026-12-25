//! Everything around the text: tabs, menus, the find bar, notes and status.

use super::app::{self, Editor, Locked, Msg, Sheet};
use super::chooser::{self, Chooser};
use super::engine::Paint;
use super::look::Look;
use super::surface::Surface;
use iced::widget::{Space, column, container, mouse_area, row, text};
use iced::{Alignment, Color, Element, Length, Padding};
use nexus_app::{Cx, search as search_field};
use nexus_edit::diff::Mark;
use nexus_edit::file::Unfit;
use nexus_edit::syntax;
use nexus_ui::{Kind, Ui, glyph};

fn small<'a>(ui: Ui, words: impl Into<String>, message: Msg) -> Element<'a, Msg> {
    ui.tile_button(
        container(text(words.into()).size(12).color(ui.mute()))
            .center_y(Length::Fill)
            .padding([0, 8]),
        Some(message),
        false,
        false,
    )
    .height(24)
    .into()
}

impl Editor {
    pub fn tab_strip<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        // What the icon, the plus button, the window buttons and a grip take.
        let room = (cx.size.width - 36.0 - 38.0 - 3.0 * 38.0 - 56.0).max(80.0);
        let width = (room / self.tabs.len().max(1) as f32 - 2.0).clamp(34.0, 180.0);
        let mut line = row![].spacing(2).align_y(Alignment::Center);
        for (i, t) in self.tabs.iter().enumerate() {
            let on = i == self.active;
            let ink = if on { ui.ink() } else { ui.mute() };
            let name = if t.unsaved() {
                format!("• {}", t.name())
            } else {
                t.name()
            };
            let mut inside = row![
                container(
                    text(name)
                        .size(13)
                        .color(ink)
                        .wrapping(text::Wrapping::None)
                )
                .width(Length::Fill)
                .clip(true)
            ]
            .align_y(Alignment::Center);
            if width > 70.0 {
                inside = inside.push(
                    ui.icon_button(
                        glyph::line(glyph::CLOSE, 12.0, ink),
                        Some(Msg::Close(i)),
                        false,
                        false,
                    )
                    .width(22)
                    .height(22),
                );
            }
            let fill = if on { ui.line() } else { Color::TRANSPARENT };
            let pill = container(inside)
                .width(width)
                .height(30)
                .padding(Padding::ZERO.left(10).right(4))
                .align_y(Alignment::Center)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: iced::border::rounded(8),
                    ..container::Style::default()
                });
            line = line.push(
                mouse_area(pill)
                    .on_press(Msg::TabPress(i))
                    .on_enter(Msg::TabEnter(i))
                    .on_release(Msg::TabRelease)
                    .on_middle_press(Msg::Close(i)),
            );
        }
        let plus = ui.icon_button(
            glyph::line("M12 6v12M6 12h12", 16.0, ui.ink()),
            Some(Msg::NewTab),
            false,
            false,
        );
        line = line.push(ui.tooltip(plus, "New tab"));
        line.into()
    }

    fn menu_row<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let button = |label: &'static str, message: Msg| {
            ui.tile_button(
                container(text(label).size(13))
                    .center_y(Length::Fill)
                    .padding([0, 10]),
                Some(message),
                false,
                false,
            )
            .height(28)
        };
        container(
            row![
                button("File", Msg::FileMenu),
                button("Edit", Msg::EditMenu),
                button("View", Msg::ViewMenu),
            ]
            .spacing(2),
        )
        .padding([3, 8])
        .width(Length::Fill)
        .into()
    }

    fn find_bar<'a>(&'a self, ui: Ui) -> Option<Element<'a, Msg>> {
        let f = self.find.as_ref()?;
        let words = match (&f.error, f.query.text.is_empty(), f.found.count) {
            (Some(_), ..) => "Not a pattern".to_owned(),
            (None, true, _) => String::new(),
            (None, false, 1) => "1 match".into(),
            (None, false, n) => format!("{n} matches"),
        };
        let option = |label: &'static str, hint: &'static str, on: bool, n: u8| {
            let b = ui
                .tile_button(
                    container(text(label).size(12)).center(Length::Fill),
                    Some(Msg::FindOption(n)),
                    on,
                    false,
                )
                .width(30)
                .height(28);
            ui.tooltip(b, hint)
        };
        let icon = |path: &'static str, hint: &'static str, message: Msg| {
            let b = ui
                .icon_button(
                    glyph::line(path, 16.0, ui.ink()),
                    Some(message),
                    false,
                    false,
                )
                .width(28)
                .height(28);
            ui.tooltip(b, hint)
        };
        let field = |input: iced::widget::text_input::TextInput<'a, Msg>| {
            input.padding([5, 10]).size(13).width(Length::Fill)
        };
        let mut lines = column![
            row![
                field(search_field(
                    ui,
                    app::FIND_ID,
                    "Find",
                    &f.query.text,
                    Msg::FindText
                )),
                text(words).size(12).color(ui.mute()).width(86),
                option("Aa", "Match case", f.query.case, 0),
                option("W", "Whole words", f.query.word, 1),
                option(".*", "Regular expression", f.query.regex, 2),
                icon("M6 15l6-6 6 6", "Previous", Msg::FindPrevious),
                icon("M6 9l6 6 6-6", "Next", Msg::FindNext),
                icon(glyph::CLOSE, "Close", Msg::CloseFind),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
        ]
        .spacing(4);
        if f.with_replace {
            lines = lines.push(
                row![
                    field(search_field(
                        ui,
                        app::REPLACE_ID,
                        "Replace with",
                        &f.replace,
                        Msg::ReplaceText
                    )),
                    ui.button("Replace", Kind::Plain, Some(Msg::ReplaceOne), false),
                    ui.button("Replace all", Kind::Plain, Some(Msg::ReplaceAll), false),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        Some(
            container(lines)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(ui.panel_fill().into()),
                    ..container::Style::default()
                })
                .into(),
        )
    }

    /// A line that says why the text cannot be changed.
    fn note<'a>(&'a self, ui: Ui) -> Option<Element<'a, Msg>> {
        let (words, action) = match self.tab().locked {
            Some(Locked::Loading) => ("Opening…", None),
            Some(Locked::Unfit(Unfit::Bytes)) => (
                "Some bytes are no letters here, so it is read only.",
                Some(("Pick encoding", Msg::PickEncoding)),
            ),
            Some(Locked::Unfit(Unfit::Binary)) => ("Not a text file. Read only.", None),
            Some(Locked::Root) => (
                "The administrator's file. Read only.",
                Some(("Edit as administrator", Msg::Unlock)),
            ),
            Some(Locked::ReadOnly) => (
                "You may not change this file.",
                Some(("Save a copy", Msg::SaveAs)),
            ),
            None if self.tab().root => ("Saving will ask for the password.", None),
            None => return None,
        };
        let mut line = row![text(words).size(13).width(Length::Fill)]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some((label, message)) = action {
            line = line.push(ui.button(label, Kind::Plain, Some(message), false));
        }
        Some(
            container(line)
                .padding([4, 12])
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(ui.panel_fill().into()),
                    ..container::Style::default()
                })
                .into(),
        )
    }

    fn status<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let t = self.tab();
        let head = t.buf.primary().head;
        let (line, column) = t.buf.line_col(head);
        let mut left = row![small(
            ui,
            format!("Line {}, column {}", line + 1, column + 1),
            Msg::GotoAsk
        )]
        .align_y(Alignment::Center);
        let selected = t.buf.selected();
        if selected > 0 {
            left = left.push(
                container(
                    text(format!("{selected} selected"))
                        .size(12)
                        .color(ui.mute()),
                )
                .padding([0, 8]),
            );
        }
        if t.buf.sels.len() > 1 {
            left = left.push(
                text(format!("{} cursors", t.buf.sels.len()))
                    .size(12)
                    .color(ui.mute()),
            );
        }
        let mut right = row![].align_y(Alignment::Center);
        if self.zoom != 0 {
            let part = (self.metrics.size / 14.0 * 100.0).round();
            right = right.push(small(ui, format!("{part}%"), Msg::Zoom(0)));
        }
        let language = t.lang.map_or("Plain text", |i| syntax::LANGS[i].name);
        right = right
            .push(small(ui, language, Msg::LanguageMenu))
            .push(small(ui, t.encoding.name(), Msg::EncodingMenu))
            .push(small(ui, t.eol.name(), Msg::EolMenu))
            .push(small(
                ui,
                if t.buf.spaces {
                    format!("Spaces: {}", t.buf.tab)
                } else {
                    format!("Tabs: {}", t.buf.tab)
                },
                Msg::SpacesMenu,
            ));
        container(row![left, Space::new().width(Length::Fill), right].align_y(Alignment::Center))
            .padding([2, 8])
            .width(Length::Fill)
            .into()
    }

    pub fn page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        if self.tabs.is_empty() {
            return Space::new().into();
        }
        let look = Look::new(ui);
        let t = self.tab();
        let coloured = self.colours && t.colours();
        let paint = move |line: usize, column: usize, source: &str| {
            let mut out: Paint = Vec::new();
            let Some(lang) = t.lang.filter(|_| coloured).map(|i| &syntax::LANGS[i]) else {
                return out;
            };
            // Pieces of a long line have no colours.
            if column > 0 {
                return out;
            }
            let mut chars = (0, 0);
            syntax::line(lang, source, t.state_at(line), |range, kind| {
                if range.start < chars.0 {
                    return;
                }
                let a = chars.1 + source[chars.0..range.start].chars().count();
                let b = a + source[range.clone()].chars().count();
                chars = (range.end, b);
                out.push((a..b, look.of(kind)));
            });
            out
        };
        let found = self.find.as_ref().map_or(&[][..], |f| &f.found.places[..]);
        let surface = Surface {
            seen: self.seen(paint),
            top: t.top,
            left: t.left,
            gutter: self.gutter(),
            look,
            typing: cx.focused && self.sheet.is_none() && !self.in_field,
            found,
            on: Box::new(Msg::Text),
        };
        // Three lines to a notch of the wheel, as the text counts them.
        let notch = surface.seen.frame.metrics.line * 3.0;
        let rule = || ui.rule();
        let mut page = column![self.menu_row(ui), rule()];
        if let Some(bar) = self.find_bar(ui) {
            page = page.push(bar);
        }
        if let Some(note) = self.note(ui) {
            page = page.push(note);
        }
        page = page
            .push(
                container(nexus_ui::wheel_step(notch, surface))
                    .padding([4, 0])
                    .height(Length::Fill),
            )
            .push(rule())
            .push(self.status(ui));
        mouse_area(page)
            .on_move(Msg::Pointer)
            .on_release(Msg::TabRelease)
            .into()
    }

    pub fn sheet_view<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<Element<'a, Msg>> {
        let ui = cx.ui;
        match self.sheet.as_ref()? {
            Sheet::Goto(value) => {
                let field = search_field(
                    ui,
                    app::LINE_ID,
                    "Line, or line:column",
                    value,
                    Msg::GotoText,
                )
                .on_submit(Msg::Goto)
                .padding([6, 12])
                .size(14);
                Some(
                    ui.panel(
                        column![text("Go to line").size(15).font(nexus_ui::bold()), field]
                            .spacing(10),
                        14.0,
                    )
                    .padding(16)
                    .width(280)
                    .into(),
                )
            }
            Sheet::Choose(c) => Some(self.choose_view(ui, c, cx)),
            Sheet::Diff(id, lines) => {
                let mut list = column![];
                for (mark, words) in lines {
                    let (sign, color) = match mark {
                        Mark::Same => (" ", ui.mute()),
                        Mark::Mine => ("+", ui.states().charge),
                        Mark::Theirs => ("−", ui.states().low),
                        Mark::Skipped => (" ", ui.mute()),
                    };
                    list = list.push(
                        text(format!("{sign} {words}"))
                            .size(12)
                            .font(nexus_ui::mono())
                            .color(color)
                            .wrapping(text::Wrapping::None),
                    );
                }
                let w = (cx.size.width - 32.0).min(640.0);
                let h = (cx.size.height - 80.0).min(440.0);
                let body = column![
                    text("+ your text, − the file now").size(13),
                    container(ui.scroll(list)).height(Length::Fill).clip(true),
                    row![
                        Space::new().width(Length::Fill),
                        ui.button(
                            "Load the file",
                            Kind::Plain,
                            Some(Msg::TakeTheirs(*id)),
                            false
                        ),
                        ui.button("Keep my text", Kind::Solid, Some(Msg::KeepMine(*id)), false),
                    ]
                    .spacing(8),
                ]
                .spacing(10);
                Some(ui.panel(body, 14.0).padding(16).width(w).height(h).into())
            }
        }
    }

    fn choose_view<'a>(&'a self, ui: Ui, c: &'a Chooser, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        use chooser::Msg as C;
        let w = (cx.size.width - 32.0).min(520.0);
        let h = (cx.size.height - 56.0).min(440.0);
        let up = ui.icon_button(
            glyph::line("M12 19V5M6 11l6-6 6 6", 16.0, ui.ink()),
            Some(Msg::Chooser(C::Parent)),
            false,
            false,
        );
        let folder = c.dir.to_string_lossy().into_owned();
        let mut list = column![].spacing(2);
        for (i, (name, is_dir)) in c.rows().into_iter().enumerate() {
            let shape = if is_dir {
                "M3 7h6l2 2h10v10H3z"
            } else {
                "M6 3h8l4 4v14H6zM14 3v4h4"
            };
            let on = c.selected == Some(i);
            let ink = if on { ui.on_accent() } else { ui.ink() };
            list = list.push(
                ui.row_button(
                    row![
                        glyph::line(shape, 15.0, ink),
                        text(name.to_owned())
                            .size(13)
                            .wrapping(text::Wrapping::None)
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    Some(Msg::Chooser(C::Pick(i))),
                    on,
                    false,
                )
                .height(28),
            );
        }
        let field = search_field(ui, chooser::NAME_ID, "Name", &c.name, |n| {
            Msg::Chooser(C::Name(n))
        })
        .padding([6, 12])
        .size(13);
        let mut body = column![
            row![
                ui.tooltip(up, "Folder above"),
                container(
                    text(folder)
                        .size(12)
                        .color(ui.mute())
                        .wrapping(text::Wrapping::None)
                )
                .width(Length::Fill)
                .clip(true),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            container(ui.scroll(list).id(Chooser::list_id()))
                .height(Length::Fill)
                .clip(true),
            field,
        ]
        .spacing(10);
        if let Some(note) = &c.note {
            body = body.push(text(note.clone()).size(12).color(ui.states().low));
        }
        body = body.push(
            row![
                Space::new().width(Length::Fill),
                ui.button("Cancel", Kind::Plain, Some(Msg::Chooser(C::Cancel)), false),
                ui.button(
                    if c.save { "Save" } else { "Open" },
                    Kind::Solid,
                    Some(Msg::Chooser(C::Accept)),
                    false
                ),
            ]
            .spacing(8),
        );
        ui.panel(body, 14.0).padding(14).width(w).height(h).into()
    }
}
