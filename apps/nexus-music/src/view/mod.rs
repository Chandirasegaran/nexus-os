//! Shared layout tokens, text fitting, player bar and mini-player.

pub mod library;
pub mod now_playing;
pub mod panels;

use crate::app::{MusicApp, Msg, Screen, SidePanel};
use crate::worker::LoadedCover;
use iced::advanced::text::{self, Paragraph as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::{Space, column, container, image, mouse_area, row, stack, text};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Event, Length, Rectangle, Size, Vector, mouse, window};
use nexus_app::Cx;
use nexus_music::model;
use nexus_music::player::Cmd;
use nexus_music::queue::Repeat;
use nexus_ui::{Kind, Ui, bold, glyph, mono, ui_font};

pub const S4: f32 = 4.0;
pub const S8: f32 = 8.0;
pub const S12: f32 = 12.0;
pub const S16: f32 = 16.0;
pub const S24: f32 = 24.0;
pub const S32: f32 = 32.0;

pub const T_SMALL: f32 = 12.0;
pub const T_BODY: f32 = 14.0;
pub const T_SUB: f32 = 16.0;
pub const T_TITLE: f32 = 24.0;

pub const ROW_H: f32 = 44.0;
pub const CARD_ROW_H: f32 = 56.0;
pub const QUEUE_ROW_H: f32 = 52.0;
pub const PLAYER_H: f32 = 76.0;
pub const SIDEBAR_W: f32 = 192.0;
pub const PANEL_W: f32 = 288.0;

pub const HEART: &str = "M12 20C5 15 3 12 3 8.500A4.500 4.500 0 0 1 12 7a4.500 4.500 0 0 1 9 1.500C21 12 19 15 12 20z";
pub const MORE: &str = "M5.500 12h1M12 12h1M18.500 12h1";
pub const STOP: &str = "M6 6h12v12H6z";
pub const QUEUE: &str = "M4 7h16M4 12h16M4 17h9";
pub const DISC: &str = "M12 3a9 9 0 1 0 .01 0zM12 10a2 2 0 1 0 .01 0z";
pub const ARTIST: &str = "M12 4a4 4 0 1 0 .01 0zM5 20a7 7 0 0 1 14 0";
pub const PLAYLIST: &str = "M4 7h11M4 12h11M4 17h7M18 17V8l3 1M18 17a2 2 0 1 1-4 0 2 2 0 0 1 4 0z";
pub const RECENT: &str = "M12 3a9 9 0 1 0 .01 0zM12 7v5l3.500 2";
pub const GENRE: &str = "M4 9h16M4 15h16M10 4L8 20M16 4l-2 16";

pub fn shaping(s: &str) -> text::Shaping {
    if s.is_ascii() {
        text::Shaping::Basic
    } else {
        text::Shaping::Advanced
    }
}

pub fn measure_text(words: &str, size: f32, font: iced::Font) -> f32 {
    type Shaped = <iced::Renderer as text::Renderer>::Paragraph;
    Shaped::with_text(text::Text {
        content: words,
        bounds: Size::INFINITE,
        size: size.into(),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: shaping(words),
        wrapping: text::Wrapping::None,
    })
    .min_bounds()
    .width
}

/// Fit text into `max_width`, appending `…` if needed without splitting combining marks.
pub fn ellipsize(words: &str, size: f32, font: iced::Font, max_width: f32) -> String {
    if max_width <= 8.0 {
        return String::new();
    }
    if measure_text(words, size, font) <= max_width {
        return words.to_owned();
    }
    let offsets: Vec<usize> = words.char_indices().map(|(i, _)| i).collect();
    let (mut lo, mut hi, mut best) = (0usize, offsets.len(), 0usize);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let end = offsets.get(mid).copied().unwrap_or(words.len());
        let candidate = format!("{}…", words[..end].trim_end());
        if measure_text(&candidate, size, font) <= max_width {
            best = end;
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    let mut slice = words[..best].trim_end();
    // Avoid leaving a trailing Tamil vowel sign or virama before the ellipsis.
    while let Some(last) = slice.chars().next_back() {
        if ('\u{0BBE}'..='\u{0BCD}').contains(&last) || last == '\u{0B82}' {
            slice = &slice[..slice.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    format!("{slice}…")
}

pub fn cover_box<'a>(
    ui: Ui,
    cov: Option<&LoadedCover>,
    side: f32,
    radius: f32,
) -> Element<'a, Msg> {
    if let Some(c) = cov {
        let pic = image(c.handle.clone())
            .content_fit(ContentFit::Cover)
            .width(side)
            .height(side);
        return container(pic)
            .width(side)
            .height(side)
            .clip(true)
            .style(move |_| container::Style {
                border: Border {
                    radius: radius.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
            .into();
    }
    let icon_side = (side * 0.42).clamp(16.0, 48.0);
    ui.well(
        container(glyph::line(glyph::AUDIO, icon_side, ui.mute())).center(Length::Fill),
        radius,
    )
    .width(side)
    .height(side)
    .into()
}

pub fn empty_state<'a>(
    ui: Ui,
    message: &'a str,
    action_label: &'a str,
    action: Msg,
) -> Element<'a, Msg> {
    container(
        column![
            ui.muted(message).size(T_BODY).shaping(shaping(message)),
            ui.button(action_label, Kind::Plain, Some(action), false),
        ]
        .spacing(S12)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .padding(S24)
    .into()
}

pub fn root<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    if app.mini {
        return mini_player(app, cx);
    }
    let narrow = cx.size.width < 700.0;
    let body: Element<'a, Msg> = match app.screen {
        Screen::Library => library::page(app, cx, narrow),
        Screen::NowPlaying => now_playing::page(app, cx),
    };
    let page: Element<'a, Msg> = if let Some(side) = app.side {
        if cx.size.width < 760.0 {
            panels::side_panel(app, ui, side, Length::Fill)
        } else {
            row![
                container(body).width(Length::Fill).height(Length::Fill),
                vertical_rule(ui),
                panels::side_panel(app, ui, side, Length::Fixed(PANEL_W)),
            ]
            .height(Length::Fill)
            .into()
        }
    } else {
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };
    let animated = wrap_appear(page, app);
    column![
        container(animated).width(Length::Fill).height(Length::Fill),
        ui.rule(),
        player_bar(app, cx),
    ]
    .into()
}

pub fn vertical_rule<'a>(ui: Ui) -> Element<'a, Msg> {
    let line = ui.line();
    container(Space::new().width(1).height(Length::Fill))
        .style(move |_| container::Style {
            background: Some(line.into()),
            ..container::Style::default()
        })
        .into()
}

fn player_bar<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let narrow = cx.size.width < 720.0;
    let left_w = if narrow { 172.0 } else { 240.0 };
    let left = player_left(app, ui, left_w);
    let center = player_center(app, ui, narrow);
    let right = player_right(app, ui, narrow);
    container(
        row![left, center, right]
            .spacing(S12)
            .align_y(Alignment::Center),
    )
    .height(PLAYER_H)
    .padding([0, S16])
    .width(Length::Fill)
    .into()
}

fn player_left<'a>(app: &'a MusicApp, ui: Ui, width: f32) -> Element<'a, Msg> {
    let cov = cover_box(ui, app.current_cover(), 48.0, S8);
    let text_w = (width - 48.0 - S12 - S8).max(40.0);
    let (title, artist) = match &app.now.track {
        Some(t) => (
            ellipsize(&t.title, T_BODY, bold(), text_w),
            ellipsize(t.artist_name(), T_SMALL, ui_font(), text_w),
        ),
        None => ("Not playing".to_owned(), String::new()),
    };
    let info = column![
        text(title.clone())
            .size(T_BODY)
            .font(bold())
            .color(ui.ink())
            .shaping(shaping(&title))
            .wrapping(text::Wrapping::None),
        text(artist.clone())
            .size(T_SMALL)
            .color(ui.mute())
            .shaping(shaping(&artist))
            .wrapping(text::Wrapping::None),
    ]
    .spacing(S4);
    let trigger = mouse_area(
        row![cov, info]
            .spacing(S12)
            .align_y(Alignment::Center)
            .width(width),
    )
    .on_press(Msg::Screen(Screen::NowPlaying))
    .interaction(mouse::Interaction::Pointer);
    trigger.into()
}

fn player_center<'a>(app: &'a MusicApp, ui: Ui, narrow: bool) -> Element<'a, Msg> {
    let shuf = app.now.queue.shuffle;
    let rep = app.now.queue.repeat;
    let rep_badge = match rep {
        nexus_music::queue::Repeat::One => "1",
        _ => "",
    };
    let play_icon = if app.now.playing {
        glyph::PAUSE
    } else {
        glyph::PLAY
    };
    let play_btn = play_circle(ui, play_icon, 36.0, Some(Msg::Toggle));
    let mut controls = row![
        ui.icon_button(
            glyph::line(glyph::SHUFFLE, 18.0, ui.ink()),
            Some(Msg::ToggleShuffle),
            shuf,
            false,
        ),
        ui.icon_button(
            glyph::line(glyph::PREVIOUS, 18.0, ui.ink()),
            Some(Msg::Prev),
            false,
            false,
        ),
        play_btn,
        ui.icon_button(
            glyph::line(glyph::NEXT, 18.0, ui.ink()),
            Some(Msg::Next),
            false,
            false,
        ),
        ui.icon_button(
            row![
                glyph::line(glyph::REPEAT, 18.0, ui.ink()),
                text(rep_badge).size(T_SMALL).color(ui.ink()),
            ]
            .align_y(Alignment::Center),
            Some(Msg::CycleRepeat),
            rep != Repeat::Off,
            false,
        ),
    ]
    .spacing(S4)
    .align_y(Alignment::Center);
    if !narrow && (app.now.playing || app.now.track.is_some()) {
        controls = controls.push(ui.tooltip(
            ui.icon_button(
                glyph::line(STOP, 16.0, ui.ink()),
                Some(Msg::Stop),
                false,
                false,
            ),
            "Stop playing",
        ));
    }
    let pos = app.seek_drag.unwrap_or(app.now.position_ms);
    let len = app.now.length_ms.max(1);
    let seek = row![
        text(model::format_ms(pos))
            .size(T_SMALL)
            .font(mono())
            .color(ui.mute()),
        ui.slider(0..=len, pos.min(len), Msg::SeekPreview)
            .on_release(Msg::SeekCommit)
            .width(Length::Fill),
        text(model::format_ms(app.now.length_ms))
            .size(T_SMALL)
            .font(mono())
            .color(ui.mute()),
    ]
    .spacing(S8)
    .align_y(Alignment::Center);
    column![controls, seek]
        .spacing(S4)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .into()
}

fn player_right<'a>(app: &'a MusicApp, ui: Ui, narrow: bool) -> Element<'a, Msg> {
    let mut r = row![
        ui.icon_button(
            glyph::line(glyph::SLIDERS, 18.0, ui.ink()),
            Some(Msg::ToggleSide(SidePanel::Sound)),
            app.side == Some(SidePanel::Sound),
            false,
        ),
        ui.icon_button(
            glyph::line(QUEUE, 18.0, ui.ink()),
            Some(Msg::ToggleSide(SidePanel::Queue)),
            app.side == Some(SidePanel::Queue),
            false,
        ),
    ]
    .spacing(S4)
    .align_y(Alignment::Center);
    if !narrow {
        r = r
            .push(glyph::line(glyph::SPEAKER, 18.0, ui.mute()))
            .push(ui.slider(0..=100, app.now.volume.min(100), Msg::Volume).width(88));
    }
    container(r)
        .align_x(Alignment::End)
        .align_y(Alignment::Center)
        .into()
}

pub fn play_circle<'a>(
    ui: Ui,
    icon: &'static str,
    side: f32,
    msg: Option<Msg>,
) -> Element<'a, Msg> {
    let (accent, on_accent, hover) = (ui.accent(), ui.on_accent(), ui.hover());
    iced::widget::button(
        container(glyph::line(icon, 18.0, on_accent)).center(Length::Fill),
    )
    .padding(0)
    .width(side)
    .height(side)
    .on_press_maybe(msg)
    .style(move |_, status| {
        let fill = match status {
            iced::widget::button::Status::Hovered => mix(hover, accent),
            iced::widget::button::Status::Pressed => mix(hover.scale_alpha(1.5), accent),
            iced::widget::button::Status::Disabled => accent.scale_alpha(0.4),
            iced::widget::button::Status::Active => accent,
        };
        iced::widget::button::Style {
            background: Some(Background::Color(fill)),
            text_color: on_accent,
            border: Border {
                radius: (side / 2.0).into(),
                ..Border::default()
            },
            ..iced::widget::button::Style::default()
        }
    })
    .into()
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

fn mini_player<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let cov = cover_box(ui, app.current_cover(), 76.0, S8);
    let room = (cx.size.width - 76.0 - S12 * 3.0 - 44.0).max(80.0);
    let (title, artist) = match &app.now.track {
        Some(t) => (
            ellipsize(&t.title, T_SUB, bold(), room),
            ellipsize(t.artist_name(), T_SMALL, ui_font(), room),
        ),
        None => ("Not playing".to_owned(), "Open Library to pick a song".to_owned()),
    };
    let fav = app
        .now
        .track
        .as_ref()
        .is_some_and(|t| app.favourites.contains(&t.path));
    let head = row![
        cov,
        column![
            text(title.clone())
                .size(T_SUB)
                .font(bold())
                .color(ui.ink())
                .shaping(shaping(&title))
                .wrapping(text::Wrapping::None),
            text(artist.clone())
                .size(T_SMALL)
                .color(ui.mute())
                .shaping(shaping(&artist))
                .wrapping(text::Wrapping::None),
        ]
        .spacing(S4)
        .width(Length::Fill),
        ui.icon_button(
            glyph::line(HEART, 16.0, if fav { ui.accent() } else { ui.mute() }),
            app.now.track.as_ref().map(|_| Msg::ToggleFavouriteCurrent),
            fav,
            false,
        ),
    ]
    .spacing(S12)
    .align_y(Alignment::Center);

    let play_icon = if app.now.playing {
        glyph::PAUSE
    } else {
        glyph::PLAY
    };
    let pos = app.seek_drag.unwrap_or(app.now.position_ms);
    let len = app.now.length_ms.max(1);
    let controls = row![
        ui.icon_button(
            glyph::line(glyph::PREVIOUS, 18.0, ui.ink()),
            Some(Msg::Prev),
            false,
            false,
        ),
        play_circle(ui, play_icon, 36.0, Some(Msg::Toggle)),
        ui.icon_button(
            glyph::line(glyph::NEXT, 18.0, ui.ink()),
            Some(Msg::Next),
            false,
            false,
        ),
        ui.icon_button(
            glyph::line(STOP, 16.0, ui.ink()),
            app.now.track.as_ref().map(|_| Msg::Stop),
            false,
            false,
        ),
        text(model::format_ms(pos))
            .size(T_SMALL)
            .font(mono())
            .color(ui.mute()),
        ui.slider(0..=len, pos.min(len), Msg::SeekPreview)
            .on_release(Msg::SeekCommit)
            .width(Length::Fill),
        text(model::format_ms(app.now.length_ms))
            .size(T_SMALL)
            .font(mono())
            .color(ui.mute()),
    ]
    .spacing(S4)
    .align_y(Alignment::Center);

    let bg = now_playing::tinted_surface(ui, app.current_cover());
    container(column![head, controls].spacing(S12))
        .padding(S12)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(bg.into()),
            ..container::Style::default()
        })
        .into()
}

fn wrap_appear<'a>(content: Element<'a, Msg>, app: &MusicApp) -> Element<'a, Msg> {
    let Some(appear) = app.appear else {
        return content;
    };
    if appear.done() {
        return content;
    }
    Element::new(AppearTick {
        inner: content,
        done: appear.done(),
    })
}

struct AppearTick<'a> {
    inner: Element<'a, Msg>,
    done: bool,
}

impl Widget<Msg, iced::Theme, iced::Renderer> for AppearTick<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.inner)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.inner));
    }

    fn size(&self) -> Size<Length> {
        self.inner.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.inner
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        if matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            if self.done {
                shell.publish(Msg::Tick);
            } else {
                shell.request_redraw();
            }
        }
        self.inner.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.inner.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.inner.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.inner.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
