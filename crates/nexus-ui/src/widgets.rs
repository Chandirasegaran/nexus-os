use crate::{Ui, bold, glyph};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Vector,
    widget::{
        Button, Space, TextInput, button, column, container, row, scrollable, slider, text,
        text_input, tooltip,
    },
};

/// How loud a [`Ui::button`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Solid,
    /// For a button on a card, which has the colour of a plain one.
    Raised,
}

/// One line of a [`Ui::menu`].
#[derive(Debug, Clone)]
pub struct MenuItem<M> {
    pub label: String,
    pub message: M,
}

impl<M> MenuItem<M> {
    pub fn new(label: impl Into<String>, message: M) -> Self {
        Self {
            label: label.into(),
            message,
        }
    }
}

fn mix(over: Color, under: Color) -> Color {
    let a = over.a + under.a * (1.0 - over.a);
    if a == 0.0 {
        return Color::TRANSPARENT;
    }
    let c = |o: f32, u: f32| (o * over.a + u * under.a * (1.0 - over.a)) / a;
    Color {
        r: c(over.r, under.r),
        g: c(over.g, under.g),
        b: c(over.b, under.b),
        a,
    }
}

impl Ui {
    pub(crate) fn border(&self, radius: f32, focused: bool, ring: Color) -> Border {
        Border {
            radius: radius.into(),
            width: if focused { 2.0 } else { 0.0 },
            color: if focused { ring } else { Color::TRANSPARENT },
        }
    }

    /// `--shadow`.
    pub fn shadow(&self) -> Shadow {
        let k = if self.dark { 1.5 } else { 1.0 };
        Shadow {
            color: Color {
                r: 0.047,
                g: 0.125,
                b: 0.098,
                a: (0.36 * k * self.alpha).min(1.0),
            },
            offset: Vector::new(0.0, 8.0),
            blur_radius: 28.0,
        }
    }

    /// A button with one fill, a veil on hover, and the focus ring.
    #[allow(clippy::too_many_arguments)]
    fn styled<'a, M: Clone + 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        fill: Color,
        over: Color,
        ink: Color,
        radius: f32,
        focused: bool,
        message: Option<M>,
    ) -> Button<'a, M> {
        let ring = ink;
        let border = self.border(radius, focused, ring);
        // So that a menu opened by key appears here.
        let content = if focused {
            crate::marks::focus(content)
        } else {
            content.into()
        };
        button(content)
            .padding(0)
            .on_press_maybe(message)
            .style(move |_, status| {
                let (fill, ink) = match status {
                    button::Status::Hovered => (mix(over, fill), ink),
                    button::Status::Pressed => (mix(over.scale_alpha(1.6), fill), ink),
                    button::Status::Disabled => (fill.scale_alpha(0.4), ink.scale_alpha(0.4)),
                    button::Status::Active => (fill, ink),
                };
                button::Style {
                    background: Some(Background::Color(fill)),
                    text_color: ink,
                    border,
                    ..button::Style::default()
                }
            })
    }

    pub fn text<'a>(&self, content: impl text::IntoFragment<'a>) -> iced::widget::Text<'a> {
        text(content).color(self.ink())
    }

    pub fn muted<'a>(&self, content: impl text::IntoFragment<'a>) -> iced::widget::Text<'a> {
        text(content).color(self.mute())
    }

    pub fn heading<'a>(&self, content: impl text::IntoFragment<'a>) -> iced::widget::Text<'a> {
        text(content).size(15).font(bold()).color(self.ink())
    }

    /// `.b`: 36 px tall.
    pub fn button<'a, M: Clone + 'a>(
        &self,
        label: impl text::IntoFragment<'a>,
        kind: Kind,
        message: Option<M>,
        focused: bool,
    ) -> Button<'a, M> {
        let (fill, ink) = match kind {
            Kind::Plain => (self.panel_fill(), self.ink()),
            Kind::Solid => (self.accent(), self.on_accent()),
            Kind::Raised => (self.line(), self.ink()),
        };
        let label = container(text(label).font(crate::weight(iced::font::Weight::Medium)))
            .center_y(Length::Fill)
            .padding([0, 14]);
        self.styled(label, fill, self.hover(), ink, 8.0, focused, message)
            .height(36)
    }

    /// `.i`: a square 36 px button around a glyph.
    pub fn icon_button<'a, M: Clone + 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        message: Option<M>,
        on: bool,
        focused: bool,
    ) -> Button<'a, M> {
        let fill = if on { self.line() } else { Color::TRANSPARENT };
        self.styled(
            container(content).center(Length::Fill),
            fill,
            self.hover(),
            self.ink(),
            8.0,
            focused,
            message,
        )
        .width(36)
        .height(36)
    }

    /// `.r`: a list row. `selected` is the accent fill of `.r.on`.
    pub fn row_button<'a, M: Clone + 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        message: Option<M>,
        selected: bool,
        focused: bool,
    ) -> Button<'a, M> {
        let (fill, over, ink) = if selected {
            (self.accent(), Color::TRANSPARENT, self.on_accent())
        } else {
            (Color::TRANSPARENT, self.hover(), self.ink())
        };
        let content = container(content).center_y(Length::Fill).padding([0, 12]);
        self.styled(content, fill, over, ink, 8.0, focused, message)
            .width(Length::Fill)
            .height(40)
    }

    /// A button on the dark rail (`.ra`, `.tbn`): clear until hovered.
    pub fn rail_button<'a, M: Clone + 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        radius: f32,
        message: Option<M>,
        on: bool,
        focused: bool,
    ) -> Button<'a, M> {
        let veil = self.rail_ink().scale_alpha(0.16);
        let fill = if on { veil } else { Color::TRANSPARENT };
        self.styled(
            container(content)
                .center(Length::Shrink)
                .height(Length::Fill),
            fill,
            veil,
            self.rail_ink(),
            radius,
            focused,
            message,
        )
    }

    /// A plain area that reacts to hover, for tiles and cards.
    pub fn tile_button<'a, M: Clone + 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        message: Option<M>,
        on: bool,
        focused: bool,
    ) -> Button<'a, M> {
        let fill = if on {
            self.accent()
        } else {
            Color::TRANSPARENT
        };
        let ink = if on { self.on_accent() } else { self.ink() };
        self.styled(content, fill, self.hover(), ink, 12.0, focused, message)
    }

    /// `.t`: 46 by 28.
    pub fn toggle<'a, M: Clone + 'a>(
        &self,
        on: bool,
        message: Option<M>,
        focused: bool,
    ) -> Button<'a, M> {
        let (track, knob) = if on {
            (self.accent(), self.on_accent())
        } else {
            (self.line(), self.surface())
        };
        let edge = if on { Color::TRANSPARENT } else { self.mute() };
        let dot = container(Space::new().width(20).height(20)).style(move |_| container::Style {
            background: Some(Background::Color(knob)),
            border: Border {
                radius: 10.0.into(),
                width: 1.5,
                color: edge,
            },
            ..container::Style::default()
        });
        let ink = self.ink();
        let border = self.border(14.0, focused, ink);
        let knob = container(dot)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([0, 4])
            .align_x(if on { Alignment::End } else { Alignment::Start })
            .align_y(Alignment::Center);
        button(if focused {
            crate::marks::focus(knob)
        } else {
            knob.into()
        })
        .padding(0)
        .width(46)
        .height(28)
        .on_press_maybe(message)
        .style(move |_, _| button::Style {
            background: Some(Background::Color(track)),
            border,
            ..button::Style::default()
        })
    }

    /// `.s`.
    pub fn slider<'a, M: Clone + 'a>(
        &self,
        range: std::ops::RangeInclusive<u32>,
        value: u32,
        change: impl Fn(u32) -> M + 'a,
    ) -> iced::widget::Slider<'a, u32, M> {
        let (accent, line, ink) = (self.accent(), self.line(), self.ink());
        slider(range, value, change)
            .height(28)
            .style(move |_, _| slider::Style {
                rail: slider::Rail {
                    backgrounds: (accent.into(), line.into()),
                    width: 6.0,
                    border: Border {
                        radius: 3.0.into(),
                        ..Border::default()
                    },
                },
                handle: slider::Handle {
                    shape: slider::HandleShape::Circle { radius: 10.0 },
                    background: accent.into(),
                    border_width: 2.0,
                    border_color: ink,
                },
            })
    }

    pub fn field_style(
        &self,
        radius: f32,
        clear: bool,
    ) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style + use<> {
        let (panel, ink, mute, accent) =
            (self.panel_fill(), self.ink(), self.mute(), self.accent());
        move |_, status| {
            let focused = matches!(status, text_input::Status::Focused { .. });
            text_input::Style {
                background: if clear { Color::TRANSPARENT } else { panel }.into(),
                border: Border {
                    radius: radius.into(),
                    width: if focused && !clear { 2.0 } else { 0.0 },
                    color: accent,
                },
                icon: mute,
                placeholder: mute,
                value: ink,
                selection: accent.scale_alpha(0.45),
            }
        }
    }

    /// `.f`.
    pub fn text_field<'a, M: Clone + 'a>(&self, hint: &str, value: &str) -> TextInput<'a, M> {
        text_input(hint, value)
            .padding(Padding::from([8, 12]))
            .size(14)
            .style(self.field_style(8.0, false))
    }

    /// The rounded search field at the top of Start.
    pub fn search_field<'a, M: Clone + 'a>(&self, hint: &str, value: &str) -> TextInput<'a, M> {
        text_input(hint, value)
            .padding(Padding::from([11, 16]))
            .size(16)
            .style(self.field_style(22.0, false))
    }

    /// The large bare field of the centred search (`.spot`).
    pub fn spot_field<'a, M: Clone + 'a>(&self, hint: &str, value: &str) -> TextInput<'a, M> {
        text_input(hint, value)
            .padding(0)
            .size(24)
            .style(self.field_style(0.0, true))
    }

    /// Two or more choices side by side.
    pub fn segmented<'a, M: Clone + 'a>(
        &self,
        options: &[&'a str],
        selected: usize,
        pick: impl Fn(usize) -> M,
        focused: Option<usize>,
    ) -> Element<'a, M> {
        let mut bar = row![].spacing(2);
        for (i, label) in options.iter().enumerate() {
            let (fill, ink) = if i == selected {
                (self.accent(), self.on_accent())
            } else {
                (Color::TRANSPARENT, self.ink())
            };
            bar = bar.push(
                self.styled(
                    container(text(*label).size(13))
                        .center_y(Length::Fill)
                        .padding([0, 12]),
                    fill,
                    self.hover(),
                    ink,
                    6.0,
                    focused == Some(i),
                    Some(pick(i)),
                )
                .height(30),
            );
        }
        self.well(bar, 8.0).padding(3).into()
    }

    /// A panel-coloured backdrop.
    pub fn well<'a, M: 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        radius: f32,
    ) -> container::Container<'a, M> {
        let fill = self.panel_fill();
        container(content).style(move |_| container::Style {
            background: Some(fill.into()),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
    }

    /// `.pop`: the raised surface of menus and flyouts.
    pub fn panel<'a, M: 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        radius: f32,
    ) -> container::Container<'a, M> {
        let (fill, ink, shadow) = (self.surface(), self.ink(), self.shadow());
        let edge = if self.dark {
            self.ink().scale_alpha(0.09)
        } else {
            self.line().scale_alpha(0.6)
        };
        container(content)
            .clip(true)
            .style(move |_| container::Style {
                background: Some(fill.into()),
                text_color: Some(ink),
                border: Border {
                    radius: radius.into(),
                    width: 1.0,
                    color: edge,
                },
                shadow,
                ..container::Style::default()
            })
    }

    /// A column of menu rows; `focus` is the one with the keyboard.
    pub fn menu<'a, M: Clone + 'a>(
        &self,
        items: &[MenuItem<M>],
        focus: Option<usize>,
        width: f32,
    ) -> Element<'a, M> {
        let mut list = column![];
        for (i, item) in items.iter().enumerate() {
            list = list.push(
                self.row_button(
                    text(item.label.clone()),
                    Some(item.message.clone()),
                    focus == Some(i),
                    false,
                )
                .height(36),
            );
        }
        self.panel(list.padding(6), 12.0).width(width).into()
    }

    pub fn tooltip<'a, M: 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        label: impl text::IntoFragment<'a>,
    ) -> Element<'a, M> {
        let bubble = self.panel(self.text(label).size(13), 8.0).padding([4, 10]);
        tooltip(content, bubble, tooltip::Position::Top)
            .gap(6)
            .into()
    }

    /// A question with its answers, the last one the default.
    pub fn dialog<'a, M: Clone + 'a>(
        &self,
        title: impl text::IntoFragment<'a>,
        body: impl text::IntoFragment<'a>,
        actions: Vec<(&'a str, M)>,
        focus: usize,
    ) -> Element<'a, M> {
        let count = actions.len();
        let mut buttons = row![Space::new().width(Length::Fill)].spacing(8);
        for (i, (label, message)) in actions.into_iter().enumerate() {
            let kind = if i + 1 == count {
                Kind::Solid
            } else {
                Kind::Plain
            };
            buttons = buttons.push(self.button(label, kind, Some(message), focus == i));
        }
        let content = column![
            text(title).size(20).font(bold()).color(self.ink()),
            self.muted(body),
            buttons,
        ]
        .spacing(14);
        self.panel(content.padding(20), 16.0).width(380).into()
    }

    /// `.scroll`: a thin bar in the line colour.
    pub fn scroll<'a, M: 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
    ) -> scrollable::Scrollable<'a, M> {
        let line = self.line();
        scrollable(content)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(6).scroller_width(6),
            ))
            .style(move |theme, status| {
                let mut style = scrollable::default(theme, status);
                for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
                    rail.background = None;
                    rail.scroller.background = line.into();
                    rail.scroller.border = Border {
                        radius: 3.0.into(),
                        ..Border::default()
                    };
                }
                style.container = container::Style::default();
                style
            })
    }

    /// A rule across a panel.
    pub fn rule<'a, M: 'a>(&self) -> Element<'a, M> {
        let line = self.line();
        container(Space::new().width(Length::Fill).height(1))
            .style(move |_| container::Style {
                background: Some(line.into()),
                ..container::Style::default()
            })
            .into()
    }

    /// A line symbol in the text colour.
    pub fn symbol<'a, M: 'a>(&self, path: &'static str, size: f32) -> Element<'a, M> {
        glyph::line(path, size, self.ink()).into()
    }
}
