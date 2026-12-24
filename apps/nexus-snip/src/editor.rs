//! The editor: one picture, marked up, then copied or saved.

use crate::{
    draw::Text,
    icons,
    ops::{self, COLOURS, Op, Point, Tool},
    places::Settings,
};
use iced::{
    Alignment, Color, ContentFit, Element, Length, Size, Task, keyboard,
    keyboard::key::Named,
    widget::{Space, button, column, container, image, mouse_area, responsive, row, text_input},
};
use ::image::RgbaImage;
use nexus_app::{App, Cx, Dialog, Info, Item, KeyPress};
use nexus_ui::{Kind, glyph};
use std::{cell::RefCell, path::PathBuf, process::ExitCode};

/// The largest picture shown; marks are still made on every pixel when saved.
const SHOWN: (u32, u32) = (1600, 1000);

const TOOLS: [(Tool, &str, &str, char); 9] = [
    (Tool::Pen, icons::PEN, "Pen (P)", 'p'),
    (Tool::Highlighter, icons::HIGHLIGHT, "Highlighter (H)", 'h'),
    (Tool::Arrow, icons::ARROW, "Arrow (A)", 'a'),
    (Tool::Box, icons::BOX, "Rectangle (R)", 'r'),
    (Tool::Text, "M 5 7 L 5 5 L 19 5 L 19 7 M 12 5 L 12 19 M 9 19 L 15 19", "Text (T)", 't'),
    (Tool::Number, "M 12 3 C 24 3 24 21 12 21 C 0 21 0 3 12 3 M 10 9.5 L 12.5 8 L 12.5 16", "Numbered dot (N)", 'n'),
    (Tool::Blur, icons::BLUR, "Blur (B). For secrets, the solid cover is the safe choice.", 'b'),
    (Tool::Cover, "M 4 6 L 20 6 L 20 18 L 4 18 Z M 4 10 L 20 10 M 4 14 L 20 14 M 4 8 L 20 8 M 4 12 L 20 12 M 4 16 L 20 16", "Solid cover (X): the safe choice for secrets", 'x'),
    (Tool::Crop, "M 7 2 L 7 17 L 22 17 M 2 7 L 17 7 L 17 22", "Crop (C)", 'c'),
];

#[derive(Debug, Clone)]
enum Message {
    Tool(Tool),
    Colour(usize),
    Move(iced::Point),
    Press,
    Release,
    Words(String),
    WordsDone,
    /// Arrows: move the last mark, or its far corner.
    Nudge(f32, f32, bool),
    Place,
    Undo,
    Redo,
    Copy,
    Save,
    SaveAs,
    SaveAsName(String),
    SaveAsDone,
    SaveAsOff,
    Delete,
    Deleted,
    Discard,
    Menu,
    SaveSnips,
}

struct Editor {
    file: Option<PathBuf>,
    base: RgbaImage,
    /// The base made small enough to show.
    small: RgbaImage,
    shown: image::Handle,
    /// Pixels of the shown picture, after cropping.
    shown_size: (u32, u32),
    /// Where the shown part starts, in the base's pixels.
    origin: Point,
    ops: Vec<Op>,
    undone: Vec<Op>,
    saved: usize,
    changed: bool,
    drawing: bool,
    tool: Tool,
    colour: usize,
    at: iced::Point,
    /// The picture's size on the screen, noted while it is laid out.
    on_screen: RefCell<Size>,
    text: Text,
    save_as: Option<String>,
    settings: Settings,
    closing: bool,
}

fn small_of(base: &RgbaImage) -> RgbaImage {
    let (w, h) = base.dimensions();
    let k = (SHOWN.0 as f32 / w as f32)
        .min(SHOWN.1 as f32 / h as f32)
        .min(1.0);
    if k >= 1.0 {
        base.clone()
    } else {
        ::image::imageops::thumbnail(
            base,
            ((w as f32 * k) as u32).max(1),
            ((h as f32 * k) as u32).max(1),
        )
    }
}

impl Editor {
    fn scale(&self) -> f32 {
        self.small.width() as f32 / self.base.width() as f32
    }

    /// Draw the shown picture again.
    fn render(&mut self) {
        let k = self.scale();
        let marks: Vec<Op> = self.ops.iter().map(|o| o.mapped((0.0, 0.0), k)).collect();
        let mut picture = self.small.clone();
        ops::apply(&mut picture, &marks, &mut self.text, k);
        let (x, y, w, h) = ops::cropped(&self.ops, self.base.width(), self.base.height());
        self.origin = (x as f32, y as f32);
        let (sx, sy, sw, sh) = ops::cropped(&marks, picture.width(), picture.height());
        if (sw, sh) != picture.dimensions() && (w, h) != self.base.dimensions() {
            picture = ::image::imageops::crop_imm(&picture, sx, sy, sw, sh).to_image();
        }
        self.shown_size = picture.dimensions();
        let (pw, ph) = picture.dimensions();
        self.shown = image::Handle::from_rgba(pw, ph, picture.into_raw());
    }

    /// Image pixels under a point of the shown picture.
    fn under(&self, p: iced::Point) -> Point {
        let seen = *self.on_screen.borrow();
        let k = self.shown_size.0 as f32 / seen.width.max(1.0) / self.scale();
        (self.origin.0 + p.x * k, self.origin.1 + p.y * k)
    }

    /// The line's width in image pixels: about three on the screen.
    fn width(&self) -> f32 {
        (self.base.width() as f32 / 400.0).clamp(3.0, 10.0)
    }

    fn start(&mut self, at: Point) {
        self.finish_words();
        let mut op = Op::new(self.tool, at, COLOURS[self.colour], self.width());
        if self.tool == Tool::Number {
            let n = self.ops.iter().filter(|o| o.tool == Tool::Number).count() + 1;
            op.words = n.to_string();
        }
        self.ops.push(op);
        self.undone.clear();
        self.changed = true;
    }

    /// Drop a mark nothing came of.
    fn finish_words(&mut self) {
        self.drawing = false;
        if self.ops.last().is_some_and(Op::empty) {
            self.ops.pop();
            self.render();
        }
    }

    fn typing(&self) -> bool {
        self.tool == Tool::Text && self.ops.last().is_some_and(|o| o.tool == Tool::Text)
    }

    fn png(&mut self) -> Option<Vec<u8>> {
        let picture = ops::finish(self.base.clone(), &self.ops, &mut self.text);
        crate::take::png(&picture).ok()
    }

    fn write(&mut self, to: PathBuf, cx: &mut Cx<Message>) -> bool {
        let done = self.png().ok_or_else(|| std::io::Error::other("cannot make the picture"));
        let done = done.and_then(|bytes| {
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir)?;
            }
            nexus_config::write_atomic(&to, &bytes)
        });
        match done {
            Ok(()) => {
                cx.toast(format!("Saved as {}", name_of(&to)));
                self.file = Some(to);
                self.saved = self.ops.len();
                self.changed = false;
                true
            }
            Err(err) => {
                cx.toast(format!("Not saved: {err}"));
                false
            }
        }
    }

    /// Where Save puts a picture that is not yet in a folder of the user's.
    fn target(&self) -> PathBuf {
        match &self.file {
            Some(f) if !f.starts_with(crate::places::runtime()) => f.clone(),
            _ => crate::places::screenshots()
                .unwrap_or_default()
                .join(format!("{}.png", crate::places::stamp("Screenshot"))),
        }
    }
}

fn name_of(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl App for Editor {
    type Message = Message;

    fn new(args: &[String], cx: &mut Cx<Message>) -> Self {
        let file = args
            .iter()
            .position(|a| a == "--open")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from);
        let base = file
            .as_ref()
            .and_then(|f| ::image::ImageReader::open(f).ok())
            .and_then(|r| r.with_guessed_format().ok())
            .and_then(|r| r.decode().ok())
            .map(::image::DynamicImage::into_rgba8);
        if base.is_none() {
            cx.toast("The picture cannot be opened");
        }
        let base = base.unwrap_or_else(|| RgbaImage::new(1, 1));
        let small = small_of(&base);
        let mut editor = Self {
            file,
            shown: image::Handle::from_rgba(1, 1, vec![0; 4]),
            shown_size: (1, 1),
            origin: (0.0, 0.0),
            small,
            base,
            ops: Vec::new(),
            undone: Vec::new(),
            saved: 0,
            changed: false,
            drawing: false,
            tool: Tool::Pen,
            colour: 0,
            at: iced::Point::ORIGIN,
            on_screen: RefCell::new(Size::new(1.0, 1.0)),
            text: Text::new(),
            save_as: None,
            settings: Settings::load(),
            closing: false,
        };
        editor.render();
        editor
    }

    fn update(&mut self, message: Message, cx: &mut Cx<Message>) -> Task<Message> {
        match message {
            Message::Tool(t) => {
                self.finish_words();
                self.tool = t;
            }
            Message::Colour(c) => {
                self.colour = c;
                if self.typing()
                    && let Some(op) = self.ops.last_mut()
                {
                    op.colour = COLOURS[c];
                    self.render();
                }
            }
            Message::Move(p) => {
                self.at = p;
                if self.drawing {
                    let to = self.under(p);
                    if let Some(op) = self.ops.last_mut() {
                        op.drag(to);
                        self.render();
                    }
                }
            }
            Message::Press => {
                self.start(self.under(self.at));
                self.drawing = true;
                self.render();
                if self.tool == Tool::Text {
                    return iced::widget::operation::focus("words");
                }
            }
            Message::Release => {
                if self.drawing && self.tool != Tool::Text {
                    self.finish_words();
                    self.render();
                }
                self.drawing = false;
            }
            Message::Words(words) => {
                if let Some(op) = self.ops.last_mut() {
                    op.words = words;
                    self.render();
                }
            }
            Message::WordsDone => {
                self.finish_words();
                self.tool = Tool::Pen;
            }
            Message::Place => {
                let (x, y, w, h) =
                    ops::cropped(&self.ops, self.base.width(), self.base.height());
                let at = (x as f32 + w as f32 * 0.25, y as f32 + h as f32 * 0.25);
                self.start(at);
                if let Some(op) = self.ops.last_mut()
                    && !matches!(op.tool, Tool::Text | Tool::Number)
                {
                    op.drag((x as f32 + w as f32 * 0.75, y as f32 + h as f32 * 0.75));
                }
                self.render();
                if self.tool == Tool::Text {
                    return iced::widget::operation::focus("words");
                }
            }
            Message::Nudge(dx, dy, far) => {
                let step = self.width() * 3.0;
                if let Some(op) = self.ops.last_mut() {
                    let from = if far { op.points.len() - 1 } else { 0 };
                    for p in &mut op.points[from..] {
                        *p = (p.0 + dx * step, p.1 + dy * step);
                    }
                    self.changed = true;
                    self.render();
                }
            }
            Message::Undo => {
                if let Some(op) = self.ops.pop() {
                    self.undone.push(op);
                    self.changed = true;
                    self.render();
                }
            }
            Message::Redo => {
                if let Some(op) = self.undone.pop() {
                    self.ops.push(op);
                    self.changed = true;
                    self.render();
                }
            }
            Message::Copy => {
                self.finish_words();
                let done = self.png().is_some_and(|png| crate::give(&png, &[]).is_ok());
                cx.toast(if done { "Copied" } else { "Not copied" });
            }
            Message::Save => {
                self.finish_words();
                self.write(self.target(), cx);
            }
            Message::SaveAs => {
                self.save_as = Some(self.target().to_string_lossy().into_owned());
                return iced::widget::operation::focus("save-as");
            }
            Message::SaveAsName(n) => self.save_as = Some(n),
            Message::SaveAsOff => self.save_as = None,
            Message::SaveAsDone => {
                if let Some(mut n) = self.save_as.take() {
                    if !n.to_lowercase().ends_with(".png") {
                        n.push_str(".png");
                    }
                    let to = PathBuf::from(n);
                    if to.is_absolute() && (!to.exists() || self.file.as_ref() == Some(&to)) {
                        self.write(to, cx);
                    } else {
                        cx.toast("Give a full path that is not taken yet");
                    }
                }
            }
            Message::Delete => cx.dialog(Dialog {
                title: "Delete this picture?".into(),
                body: "It goes to the recycle bin.".into(),
                actions: vec![("Cancel", None), ("Delete", Some(Message::Deleted))],
            }),
            Message::Deleted => {
                if let Some(f) = &self.file
                    && f.exists()
                    && !std::process::Command::new("gio")
                        .arg("trash")
                        .arg(f)
                        .status()
                        .is_ok_and(|s| s.success())
                {
                    cx.toast("Not deleted");
                    return Task::none();
                }
                self.changed = false;
                self.closing = true;
                cx.close();
            }
            Message::Discard => {
                self.closing = true;
                cx.close();
            }
            Message::Menu => cx.menu(vec![
                Item::new("Save every snip to Pictures", Message::SaveSnips)
                    .checked(self.settings.save),
            ]),
            Message::SaveSnips => {
                self.settings = Settings::load();
                self.settings.save ^= true;
                self.settings.store();
            }
        }
        Task::none()
    }

    fn may_close(&self) -> Option<Message> {
        // Asked once: the question's answers close by themselves.
        (self.changed && !self.closing).then_some(Message::SaveAs)
    }

    fn view<'a>(&'a self, cx: &'a Cx<Message>) -> Element<'a, Message> {
        let ui = cx.ui;
        let button_of = |path: &'static str, tip: &'static str, m: Option<Message>, on: bool| {
            let ink = if on { ui.on_accent() } else { ui.ink() };
            ui.tooltip(
                ui.icon_button(glyph::line(path, 18.0, ink), m, on, false)
                    .width(32)
                    .height(32),
                tip,
            )
        };
        let mut tools = row![].spacing(2).align_y(Alignment::Center);
        for (tool, path, tip, _) in TOOLS {
            tools = tools.push(button_of(path, tip, Some(Message::Tool(tool)), self.tool == tool));
        }
        let mut colours = row![].spacing(4).align_y(Alignment::Center);
        for (i, [r, g, b]) in COLOURS.into_iter().enumerate() {
            let ring = if i == self.colour { ui.accent() } else { ui.line() };
            let wide = if i == self.colour { 3.0 } else { 1.0 };
            colours = colours.push(
                button(Space::new())
                    .width(18)
                    .height(18)
                    .on_press(Message::Colour(i))
                    .style(move |_, _| button::Style {
                        background: Some(Color::from_rgb8(r, g, b).into()),
                        border: iced::Border {
                            color: ring,
                            width: wide,
                            radius: 9.0.into(),
                        },
                        ..button::Style::default()
                    }),
            );
        }
        let actions = row![
            button_of(icons::UNDO, "Undo (Ctrl+Z)", (!self.ops.is_empty()).then_some(Message::Undo), false),
            button_of("M 15 5 L 20 10 L 15 15 M 20 10 L 10 10 C 2 10 2 20 10 20 L 13 20", "Redo (Ctrl+Y)", (!self.undone.is_empty()).then_some(Message::Redo), false),
            button_of(icons::COPY, "Copy (Ctrl+C)", Some(Message::Copy), false),
            button_of(icons::SAVE, "Save (Ctrl+S)", Some(Message::Save), false),
            button_of(icons::EDIT, "Save as (Ctrl+Shift+S)", Some(Message::SaveAs), false),
            button_of("M 5 7 L 19 7 M 9 7 L 9 4 L 15 4 L 15 7 M 7 7 L 8 20 L 16 20 L 17 7", "Delete (Del)", Some(Message::Delete), false),
            button_of("M 5 12 L 5.1 12 M 12 12 L 12.1 12 M 19 12 L 19.1 12", "More", Some(Message::Menu), false),
        ]
        .spacing(2);
        let bar = row![tools, colours, actions]
            .spacing(16)
            .align_y(Alignment::Center)
            .wrap();
        let mut page = column![container(bar).padding([4, 10])];
        if self.typing() {
            let words = self.ops.last().map_or("", |o| o.words.as_str());
            page = page.push(
                container(
                    text_input("Type the words, then Enter", words)
                        .id("words")
                        .on_input(Message::Words)
                        .on_submit(Message::WordsDone)
                        .style(ui.field_style(8.0, false))
                        .padding([6, 10]),
                )
                .padding([0, 10]),
            );
        }
        if let Some(name) = &self.save_as {
            page = page.push(
                container(
                    row![
                        text_input("Full path", name)
                            .id("save-as")
                            .on_input(Message::SaveAsName)
                            .on_submit(Message::SaveAsDone)
                            .style(ui.field_style(8.0, false))
                            .padding([6, 10]),
                        ui.button("Save", Kind::Solid, Some(Message::SaveAsDone), false),
                        ui.button("Don't save", Kind::Plain, self.changed.then_some(Message::Discard), false),
                        ui.button("Cancel", Kind::Plain, Some(Message::SaveAsOff), false),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([0, 10]),
            );
        }
        let picture = responsive(move |area| {
            let (w, h) = (self.shown_size.0 as f32, self.shown_size.1 as f32);
            let k = (area.width / w).min(area.height / h).min(1.0);
            let size = Size::new((w * k).floor().max(1.0), (h * k).floor().max(1.0));
            *self.on_screen.borrow_mut() = size;
            let shown = image(self.shown.clone())
                .content_fit(ContentFit::Fill)
                .width(size.width)
                .height(size.height);
            container(
                mouse_area(shown)
                    .on_move(Message::Move)
                    .on_press(Message::Press)
                    .on_release(Message::Release)
                    .interaction(iced::mouse::Interaction::Crosshair),
            )
            .center(Length::Fill)
            .into()
        });
        page.push(container(picture).padding(10).width(Length::Fill).height(Length::Fill))
            .into()
    }

    fn title(&self) -> Option<String> {
        self.file.as_deref().map(name_of)
    }

    fn key(&self, press: &KeyPress) -> Option<Message> {
        let ctrl = press.modifiers.control();
        let shift = press.modifiers.shift();
        match press.key.as_ref() {
            keyboard::Key::Named(Named::Escape) if self.save_as.is_some() => {
                Some(Message::SaveAsOff)
            }
            keyboard::Key::Named(Named::Escape) if self.typing() => Some(Message::WordsDone),
            _ if press.captured => None,
            keyboard::Key::Character("z") if ctrl && shift => Some(Message::Redo),
            keyboard::Key::Character("z") if ctrl => Some(Message::Undo),
            keyboard::Key::Character("y") if ctrl => Some(Message::Redo),
            keyboard::Key::Character("c") if ctrl => Some(Message::Copy),
            keyboard::Key::Character("s") if ctrl && shift => Some(Message::SaveAs),
            keyboard::Key::Character("s") if ctrl => Some(Message::Save),
            keyboard::Key::Character(c) if !ctrl => TOOLS
                .iter()
                .find(|t| c.starts_with(t.3))
                .map(|t| Message::Tool(t.0)),
            keyboard::Key::Named(Named::Delete) => Some(Message::Delete),
            keyboard::Key::Named(Named::Enter) => Some(Message::Place),
            keyboard::Key::Named(Named::ArrowLeft) => Some(Message::Nudge(-1.0, 0.0, shift)),
            keyboard::Key::Named(Named::ArrowRight) => Some(Message::Nudge(1.0, 0.0, shift)),
            keyboard::Key::Named(Named::ArrowUp) => Some(Message::Nudge(0.0, -1.0, shift)),
            keyboard::Key::Named(Named::ArrowDown) => Some(Message::Nudge(0.0, 1.0, shift)),
            _ => None,
        }
    }

    fn debug(&self) -> serde_json::Value {
        serde_json::json!({
            "tool": format!("{:?}", self.tool),
            "marks": self.ops.len(),
            "changed": self.changed,
            "file": self.file,
            "size": [self.base.width(), self.base.height()],
        })
    }
}

pub fn run() -> ExitCode {
    let mut info = Info::new("org.nexusos.Snip", "snip", "Snipping Tool");
    info.size = Size::new(900.0, 640.0);
    info.min_size = Size::new(420.0, 360.0);
    nexus_app::run::<Editor>(info)
}
