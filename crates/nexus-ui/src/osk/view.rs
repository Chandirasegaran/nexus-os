//! Shared on-screen keyboard drawing and multi-touch key widget.

use super::layout::{GAP, Key, Osk, PAD, ShiftState};
use crate::{Ui, glyph};
use iced::{
    Alignment, Background, Border, Color, Element, Event, Length, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Operation, Tree, tree},
    },
    touch,
    widget::{column, container, row, text},
    window,
};

const ARROW_LEFT: &str = "M15 12H5M10 7l-5 5 5 5";
const ARROW_UP: &str = "M12 19V5M7 10l5-5 5 5";
const ARROW_DOWN: &str = "M12 5v14M7 14l5 5 5-5";
const ARROW_RIGHT: &str = "M5 12h14M14 7l5 5-5 5";

/// Distinguishes mouse clicks from individual touch fingers so two fingers on
/// two keys always register as two separate key presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputId {
    Mouse,
    Finger(touch::Finger),
}

#[derive(Debug, Clone, Copy)]
pub struct KeyStyle {
    pub ink: Color,
    pub on_ink: Color,
    pub face: Color,
    pub control: Color,
    pub hover: Color,
    pub pressed: Color,
    pub on: Color,
    pub border: Color,
    pub surface: Color,
    pub quiet: bool,
    pub radius: f32,
}

fn blend(over: Color, under: Color) -> Color {
    let a = over.a + under.a * (1.0 - over.a);
    if a == 0.0 {
        return Color::TRANSPARENT;
    }
    let mix = |o: f32, u: f32| (o * over.a + u * under.a * (1.0 - over.a)) / a;
    Color {
        r: mix(over.r, under.r),
        g: mix(over.g, under.g),
        b: mix(over.b, under.b),
        a,
    }
}

impl KeyStyle {
    pub fn from_ui(ui: Ui) -> Self {
        let face = ui.panel_fill();
        let surface = ui.surface();
        Self {
            ink: ui.ink(),
            on_ink: ui.on_accent(),
            face,
            control: surface,
            hover: blend(ui.hover(), face),
            pressed: blend(ui.accent().scale_alpha(0.35), face),
            on: ui.accent(),
            border: ui.line(),
            surface,
            quiet: false,
            radius: 8.0,
        }
    }
}

#[derive(Default)]
struct CapState {
    hovered: bool,
    mouse_down: bool,
    fingers: Vec<touch::Finger>,
}

struct KeyCap<'a, M> {
    content: Element<'a, M>,
    width: Length,
    height: f32,
    style: KeyStyle,
    control: bool,
    active: bool,
    locked: bool,
    on_down: Box<dyn Fn(InputId) -> M + 'a>,
    on_up: Option<Box<dyn Fn(InputId) -> M + 'a>>,
}

impl<'a, M> KeyCap<'a, M> {
    fn release_all(&self, state: &mut CapState, shell: &mut Shell<'_, M>) -> bool {
        let mut changed = false;
        if std::mem::take(&mut state.mouse_down) {
            changed = true;
            if let Some(on_up) = &self.on_up {
                shell.publish(on_up(InputId::Mouse));
            }
        }
        for finger in state.fingers.drain(..) {
            changed = true;
            if let Some(on_up) = &self.on_up {
                shell.publish(on_up(InputId::Finger(finger)));
            }
        }
        changed
    }

    fn handle_mouse(
        &self,
        state: &mut CapState,
        event: &mouse::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, M>,
    ) {
        match event {
            mouse::Event::ButtonPressed(mouse::Button::Left)
                if cursor.is_over(bounds) && !state.mouse_down =>
            {
                state.mouse_down = true;
                shell.publish((self.on_down)(InputId::Mouse));
                shell.capture_event();
                shell.request_redraw();
            }
            mouse::Event::ButtonReleased(mouse::Button::Left)
                if std::mem::take(&mut state.mouse_down) =>
            {
                if let Some(on_up) = &self.on_up {
                    shell.publish(on_up(InputId::Mouse));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            mouse::Event::CursorMoved { .. } => {
                let over = cursor.is_over(bounds);
                if over != state.hovered {
                    state.hovered = over;
                    if !over && std::mem::take(&mut state.mouse_down)
                        && let Some(on_up) = &self.on_up
                    {
                        shell.publish(on_up(InputId::Mouse));
                    }
                    shell.request_redraw();
                }
            }
            mouse::Event::CursorLeft => {
                let had_hover = std::mem::take(&mut state.hovered);
                let had_press = std::mem::take(&mut state.mouse_down);
                if had_press && let Some(on_up) = &self.on_up {
                    shell.publish(on_up(InputId::Mouse));
                }
                if had_hover || had_press {
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn handle_touch(
        &self,
        state: &mut CapState,
        event: &touch::Event,
        bounds: Rectangle,
        shell: &mut Shell<'_, M>,
    ) {
        match event {
            touch::Event::FingerPressed { id, position }
                if bounds.contains(*position) && !state.fingers.contains(id) =>
            {
                state.fingers.push(*id);
                shell.publish((self.on_down)(InputId::Finger(*id)));
                shell.capture_event();
                shell.request_redraw();
            }
            touch::Event::FingerMoved { id, position }
                if !bounds.contains(*position) && state.fingers.contains(id) =>
            {
                state.fingers.retain(|f| f != id);
                if let Some(on_up) = &self.on_up {
                    shell.publish(on_up(InputId::Finger(*id)));
                }
                shell.request_redraw();
            }
            touch::Event::FingerLifted { id, .. } | touch::Event::FingerLost { id, .. }
                if state.fingers.contains(id) =>
            {
                state.fingers.retain(|f| f != id);
                if let Some(on_up) = &self.on_up {
                    shell.publish(on_up(InputId::Finger(*id)));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            _ => {}
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for KeyCap<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<CapState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(CapState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Fixed(self.height))
    }

    fn size_hint(&self) -> Size<Length> {
        self.size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.resolve(self.width, self.height, Size::ZERO);
        let child_limits = layout::Limits::new(Size::ZERO, size);
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &child_limits);
        layout::Node::with_children(size, vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], child, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<CapState>();
        match event {
            Event::Mouse(ev) => self.handle_mouse(state, ev, bounds, cursor, shell),
            Event::Touch(ev) => self.handle_touch(state, ev, bounds, shell),
            Event::Window(window::Event::Unfocused) => {
                state.hovered = false;
                if self.release_all(state, shell) {
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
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
        let state = tree.state.downcast_ref::<CapState>();
        let down = !self.style.quiet && (state.mouse_down || !state.fingers.is_empty());
        let hover = !self.style.quiet && state.hovered;
        let base = if self.control {
            self.style.control
        } else {
            self.style.face
        };
        let fill = if down {
            self.style.pressed
        } else if self.active {
            self.style.on
        } else if hover {
            self.style.hover
        } else {
            base
        };
        let border = Border {
            color: if self.locked {
                self.style.on_ink
            } else {
                self.style.border
            },
            width: if self.locked { 2.0 } else { 1.0 },
            radius: self.style.radius.into(),
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: layout.bounds(),
                border,
                ..renderer::Quad::default()
            },
            Background::Color(fill),
        );
        if let Some(child) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        let child = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child,
            renderer,
            viewport,
            translation,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn text_cap<'a, M: 'a>(
    label: String,
    size: f32,
    width: Length,
    height: f32,
    style: KeyStyle,
    control: bool,
    active: bool,
    locked: bool,
    on_down: impl Fn(InputId) -> M + 'a,
    on_up: Option<Box<dyn Fn(InputId) -> M + 'a>>,
) -> Element<'a, M> {
    let color = if active { style.on_ink } else { style.ink };
    let content = text(label)
        .size(size)
        .color(color)
        .shaping(text::Shaping::Advanced)
        .wrapping(text::Wrapping::None);
    Element::new(KeyCap {
        content: container(content).center(Length::Fill).clip(true).into(),
        width,
        height,
        style,
        control,
        active,
        locked,
        on_down: Box::new(on_down),
        on_up,
    })
}

fn glyph_cap<'a, M: 'a>(
    path: &'static str,
    icon_size: f32,
    width: Length,
    height: f32,
    style: KeyStyle,
    on_down: impl Fn(InputId) -> M + 'a,
    on_up: impl Fn(InputId) -> M + 'a,
) -> Element<'a, M> {
    let icon = glyph::line(path, icon_size, style.ink);
    Element::new(KeyCap {
        content: container(icon).center(Length::Fill).into(),
        width,
        height,
        style,
        control: true,
        active: false,
        locked: false,
        on_down: Box::new(on_down),
        on_up: Some(Box::new(on_up)),
    })
}

/// The lock, login and password-window keyboard.
pub fn lock_view<'a, M: Clone + 'a>(
    osk: &Osk,
    style: KeyStyle,
    width: f32,
    high: f32,
    on_key: impl Fn(Key) -> M + Copy + 'a,
) -> Element<'a, M> {
    let cap = |label: String, key: Key, w: Length, on: bool| {
        let size = if label.chars().count() > 1 { 14.0 } else { 18.0 };
        text_cap(label, size, w, high, style, key.is_control(), on, false, move |_| on_key(key), None)
    };
    let mut all = column![].spacing(GAP);
    for (r, caps) in osk.rows().iter().enumerate() {
        let mut line = row![].spacing(GAP);
        if r == 3 {
            line = line.push(cap("Shift".into(), Key::Shift, Length::FillPortion(3), osk.shifted()));
        }
        for (i, (low, up)) in caps.iter().enumerate() {
            let label = if osk.shifted() { up } else { low };
            line = line.push(cap(label.clone(), Key::Char(r, i), Length::FillPortion(2), false));
        }
        if r == 3 {
            line = line.push(cap("Back".into(), Key::Back, Length::FillPortion(3), false));
        }
        all = all.push(line);
    }
    let symbols = if osk.symbols { "Letters" } else { "?123" };
    let last = row![
        cap("Hide".into(), Key::Hide, Length::FillPortion(3), false),
        cap(symbols.into(), Key::Symbols, Length::FillPortion(3), false),
        cap("Space".into(), Key::Space, Length::FillPortion(10), false),
        cap("Enter".into(), Key::Enter, Length::FillPortion(4), false),
    ]
    .spacing(GAP)
    .align_y(Alignment::Center);
    all = all.push(last);
    let card = style.surface;
    container(all)
        .padding(PAD)
        .width(width)
        .style(move |_| container::background(card).border(Border::default().rounded(14)))
        .into()
}

/// Narrowest key width (in logical pixels) for the full desktop layout.
pub fn min_key_width(screen_width: f32) -> f32 {
    let row_min = |keys: f32, portions: f32, small: f32| {
        let avail = (screen_width - 2.0 * PAD - (keys - 1.0) * GAP).max(0.0);
        avail * small / portions
    };
    [
        row_min(14.0, 29.0, 2.0),
        row_min(13.0, 27.0, 2.0),
        row_min(13.0, 28.0, 2.0),
        row_min(13.0, 29.0, 2.0),
        row_min(10.0, 58.0, 4.0),
    ]
    .into_iter()
    .fold(f32::INFINITY, f32::min)
}

pub fn is_narrow(screen_width: f32) -> bool {
    min_key_width(screen_width) < super::layout::MIN_KEY_HEIGHT
}

fn row_range(row: usize, len: usize, symbols: bool, narrow: bool) -> std::ops::Range<usize> {
    if !narrow {
        return 0..len;
    }
    match row {
        0 | 1 => 0..10.min(len),
        2 => 0..9.min(len),
        3 if symbols => 0..9.min(len),
        3 => 1.min(len)..8.min(len),
        _ => 0..len,
    }
}

#[allow(clippy::too_many_arguments)]
fn desktop_char_rows<'a, M: 'a>(
    osk: &Osk,
    style: KeyStyle,
    key_height: f32,
    char_size: f32,
    word_size: f32,
    narrow: bool,
    on_down: impl Fn(InputId, Key) -> M + Copy + 'a,
    on_up: impl Fn(InputId, Key) -> M + Copy + 'a,
) -> iced::widget::Column<'a, M> {
    let shift_label = if osk.shift == ShiftState::Locked { "Shift •" } else { "Shift" };
    let word = |label: &str, key: Key, portion: u16, active: bool, locked: bool| {
        text_cap(
            label.to_owned(),
            word_size,
            Length::FillPortion(portion),
            key_height,
            style,
            key.is_control(),
            active,
            locked,
            move |id| on_down(id, key),
            Some(Box::new(move |id| on_up(id, key))),
        )
    };
    let mut all = column![].spacing(GAP);
    for (r, caps) in osk.rows().iter().enumerate() {
        let mut line = row![].spacing(GAP);
        match r {
            0 => line = line.push(word("Esc", Key::Esc, 2, false, false)),
            1 => line = line.push(word("Tab", Key::Tab, 3, false, false)),
            3 => line = line.push(word(shift_label, Key::Shift, if narrow { 3 } else { 4 }, osk.shifted(), osk.shift_locked())),
            _ => {}
        }
        let range = row_range(r, caps.len(), osk.symbols, narrow);
        for i in range {
            let (low, up) = &caps[i];
            let label = if osk.shifted() { up } else { low };
            let key = Key::Char(r, i);
            line = line.push(text_cap(
                label.clone(),
                char_size,
                Length::FillPortion(2),
                key_height,
                style,
                false,
                false,
                false,
                move |id| on_down(id, key),
                Some(Box::new(move |id| on_up(id, key))),
            ));
        }
        match r {
            0 => line = line.push(word("Back", Key::Back, 3, false, false)),
            2 => line = line.push(word("Enter", Key::Enter, 4, false, false)),
            3 => line = line.push(word(shift_label, Key::Shift, 3, osk.shifted(), osk.shift_locked())),
            _ => {}
        }
        all = all.push(line);
    }
    all
}

fn desktop_bottom_row<'a, M: 'a>(
    osk: &Osk,
    style: KeyStyle,
    key_height: f32,
    word_size: f32,
    narrow: bool,
    on_down: impl Fn(InputId, Key) -> M + Copy + 'a,
    on_up: impl Fn(InputId, Key) -> M + Copy + 'a,
) -> iced::widget::Row<'a, M> {
    let word = |label: &str, key: Key, portion: u16, active: bool| {
        text_cap(
            label.to_owned(),
            word_size,
            Length::FillPortion(portion),
            key_height,
            style,
            key.is_control(),
            active,
            false,
            move |id| on_down(id, key),
            Some(Box::new(move |id| on_up(id, key))),
        )
    };
    let arrow = |path: &'static str, key: Key| {
        glyph_cap(
            path,
            18.0,
            Length::FillPortion(4),
            key_height,
            style,
            move |id| on_down(id, key),
            move |id| on_up(id, key),
        )
    };
    let symbols = if osk.symbols { "Letters" } else { "?123" };
    let (ctrl, sup, alt, sym, space) = if narrow {
        (5, 5, 4, 5, 10)
    } else {
        (6, 6, 5, 6, 14)
    };
    row![
        word("Ctrl", Key::Ctrl, ctrl, osk.ctrl),
        word("Super", Key::Super, sup, osk.super_key),
        word("Alt", Key::Alt, alt, osk.alt),
        word(symbols, Key::Symbols, sym, osk.symbols),
        word("Space", Key::Space, space, false),
        arrow(ARROW_LEFT, Key::Left),
        arrow(ARROW_UP, Key::Up),
        arrow(ARROW_DOWN, Key::Down),
        arrow(ARROW_RIGHT, Key::Right),
        word("Hide", Key::Hide, 5, false),
    ]
    .spacing(GAP)
    .align_y(Alignment::Center)
}

/// The desktop on-screen keyboard, anchored along the bottom of the screen.
pub fn desktop_view<'a, M: 'a>(
    osk: &Osk,
    style: KeyStyle,
    key_height: f32,
    screen_width: f32,
    text_scale: f64,
    on_down: impl Fn(InputId, Key) -> M + Copy + 'a,
    on_up: impl Fn(InputId, Key) -> M + Copy + 'a,
) -> Element<'a, M> {
    let scale = (text_scale as f32).clamp(1.0, 1.35);
    let char_size = (18.0 * scale).min(24.0);
    let word_size = (13.0 * scale).min(17.0);
    let narrow = is_narrow(screen_width);
    let all = desktop_char_rows(osk, style, key_height, char_size, word_size, narrow, on_down, on_up)
        .push(desktop_bottom_row(osk, style, key_height, word_size, narrow, on_down, on_up));
    let bg = style.surface;
    let line_color = style.border;
    container(all)
        .padding(PAD)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| {
            container::background(bg).border(Border {
                color: line_color,
                width: 1.0,
                radius: 0.0.into(),
            })
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turned_screen_keeps_44_px_keys_and_narrow_triggers_below() {
        assert!(min_key_width(800.0) >= super::super::layout::MIN_KEY_HEIGHT);
        assert!(!is_narrow(800.0));
        assert!(is_narrow(640.0));
    }

    #[test]
    fn control_keys_have_quieter_face_in_dark_and_light() {
        for dark in [false, true] {
            let app = nexus_config::Appearance {
                dark,
                ..Default::default()
            };
            let style = KeyStyle::from_ui(Ui::new(&app));
            assert_ne!(style.control, style.face);
            assert_eq!(style.control, style.surface);
        }
    }
}
