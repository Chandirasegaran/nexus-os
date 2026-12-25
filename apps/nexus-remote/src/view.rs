//! The list, the sheets and the connection.

use crate::{
    app::{
        DOMAIN, FIRST_FIELD, Field, Form, Msg, NAME, PASSWORD, Remote, SEARCH, Session, Sheet,
        SignIn, Stop, USER,
    },
    engine::Trust,
    store::Computer,
    surface::Surface,
};
use iced::{
    Alignment, Element, Length,
    widget::{Space, column, container, image, row},
};
use nexus_app::{Kind, Ui};
use nexus_ui::glyph;

pub const FULL_SCREEN: &str = "M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5";
pub const LEAVE: &str = "M12 3v8M7 6.5a7.5 7.5 0 1 0 10 0";
const PENCIL: &str = "M4 20l4-1L19 8l-3-3L5 16zM14 7l3 3";

const THUMB: (f32, f32) = (96.0, 54.0);

pub fn page(app: &Remote, ui: Ui) -> Element<'_, Msg> {
    match &app.session {
        Some(s) => session(app, s, ui),
        None => list(app, ui),
    }
}

fn session<'a>(app: &'a Remote, session: &'a Session, ui: Ui) -> Element<'a, Msg> {
    if !session.connected {
        let waiting = column![
            ui.text("Connecting…").size(15),
            ui.button("Cancel", Kind::Plain, Some(Msg::Disconnect), false),
        ]
        .spacing(16)
        .align_x(Alignment::Center);
        return container(waiting).center(Length::Fill).into();
    }
    let surface = Surface {
        tiles: &session.tiles,
        scale: app.scale,
        deaf: app.sheet.is_some(),
        on: Msg::Picture,
    };
    // The other computer gets the wheel as the mouse sends it.
    container(nexus_ui::raw_wheel(surface))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| container::Style {
            background: Some(iced::Color::BLACK.into()),
            ..container::Style::default()
        })
        .into()
}

fn list(app: &Remote, ui: Ui) -> Element<'_, Msg> {
    let top = row![
        ui.search_field("Search computers", &app.search)
            .id(SEARCH)
            .on_input(Msg::Search)
            .on_submit(Msg::SearchDone),
        ui.button("Add", Kind::Solid, Some(Msg::Add), false),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let mut all = column![top].spacing(8).padding(12);
    if !app.message.is_empty() {
        all = all.push(ui.muted(app.message.as_str()).size(13));
    }
    let mut rows = column![].spacing(4);
    let mut none = true;
    for (i, c) in app.shown().enumerate() {
        none = false;
        rows = rows.push(computer(app, c, ui, app.ring.at == Some(i)));
    }
    if none {
        let words = if app.book.computers.is_empty() {
            "Add a computer to connect to, or open an .rdp file."
        } else {
            "No computer matches."
        };
        return all
            .push(container(ui.muted(words).size(13)).center(Length::Fill))
            .into();
    }
    all.push(ui.scroll(rows).height(Length::Fill)).into()
}

fn computer<'a>(app: &'a Remote, c: &'a Computer, ui: Ui, ringed: bool) -> Element<'a, Msg> {
    let picture: Element<'a, Msg> = match app.pictures.get(&c.id) {
        Some(h) => image(h.clone()).width(THUMB.0).height(THUMB.1).into(),
        None => ui
            .well(ui.symbol(glyph::MONITOR, 24.0), 6.0)
            .width(THUMB.0)
            .height(THUMB.1)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into(),
    };
    let under = if c.user.is_empty() {
        c.address()
    } else {
        format!("{}, {}", c.user, c.address())
    };
    let words = column![ui.text(c.title()).size(14), ui.muted(under).size(12),]
        .spacing(2)
        .width(Length::Fill);
    let open = ui
        .row_button(
            row![picture, words].spacing(12).align_y(Alignment::Center),
            Some(Msg::Open(c.id)),
            false,
            ringed,
        )
        .width(Length::Fill)
        .height(THUMB.1 + 12.0);
    let edit = ui.tooltip(
        ui.icon_button(
            glyph::line(PENCIL, 18.0, ui.ink()),
            Some(Msg::Edit(c.id)),
            false,
            false,
        ),
        "Edit",
    );
    row![open, edit]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
}

pub fn sheet(app: &Remote, ui: Ui) -> Option<Element<'_, Msg>> {
    let content = match app.sheet.as_ref()? {
        Sheet::Edit(form) => edit(app, form, ui),
        Sheet::SignIn(s) => sign_in(app, s, ui),
        Sheet::Certificate {
            sign_in,
            seen,
            changed,
        } => certificate(app, app.book.get(sign_in.id), seen, *changed, ui),
    };
    Some(ui.panel(content.padding(20), 12.0).width(380).into())
}

type Column<'a> = iced::widget::Column<'a, Msg>;

fn heading<'a>(ui: Ui, words: impl ToString) -> Element<'a, Msg> {
    ui.text(words.to_string()).size(16).into()
}

fn buttons<'a>(
    app: &Remote,
    ui: Ui,
    left: Option<Element<'a, Msg>>,
    yes: (&'a str, Msg),
    kind: Kind,
) -> Element<'a, Msg> {
    let mut line = row![].spacing(8).align_y(Alignment::Center);
    if let Some(left) = left {
        line = line.push(left);
    }
    line.push(Space::new().width(Length::Fill))
        .push(ui.button(
            "Cancel",
            Kind::Raised,
            Some(Msg::Cancel),
            app.at(Stop::Cancel),
        ))
        .push(ui.button(yes.0, kind, Some(yes.1), app.at(Stop::Yes)))
        .into()
}

fn switch<'a>(
    ui: Ui,
    words: &'a str,
    on: bool,
    turn: fn(bool) -> Msg,
    ringed: bool,
) -> Element<'a, Msg> {
    row![
        ui.text(words).size(13).width(Length::Fill),
        ui.toggle(on, Some(turn(!on)), ringed),
    ]
    .align_y(Alignment::Center)
    .into()
}

fn edit<'a>(app: &'a Remote, form: &'a Form, ui: Ui) -> Column<'a> {
    let c = &form.computer;
    let field = |hint: &str, value: &str, which: Field, id: &'static str| {
        ui.text_field(hint, value)
            .id(id)
            .on_input(move |v| Msg::Typed(which, v))
            .on_submit(Msg::Save)
    };
    let known = app.book.get(c.id).is_some();
    let mut all = column![
        heading(
            ui,
            if known {
                "Edit computer"
            } else {
                "Add computer"
            }
        ),
        field(
            "Address, such as office-pc or 192.168.1.20",
            &form.address,
            Field::Address,
            FIRST_FIELD
        ),
        field("Name shown here (optional)", &c.name, Field::Name, NAME),
        field("User name (optional)", &c.user, Field::User, USER),
        field("Domain (optional)", &c.domain, Field::Domain, DOMAIN),
        switch(
            ui,
            "Sound from that computer",
            c.sound,
            Msg::Sound,
            app.at(Stop::Sound)
        ),
        switch(
            ui,
            "Share the clipboard (text)",
            c.clipboard,
            Msg::Clipboard,
            app.at(Stop::Clipboard)
        ),
    ]
    .spacing(10);
    if form.wrong {
        all = all.push(ui.text("That is not an address.").size(13));
    }
    let remove = known.then(|| {
        ui.button(
            "Remove",
            Kind::Raised,
            Some(Msg::Remove),
            app.at(Stop::Remove),
        )
        .into()
    });
    all.push(buttons(app, ui, remove, ("Save", Msg::Save), Kind::Solid))
}

fn sign_in<'a>(app: &'a Remote, s: &'a SignIn, ui: Ui) -> Column<'a> {
    let name = app.book.get(s.id).map_or("", Computer::title);
    let mut all = column![heading(ui, format!("Sign in to {name}"))].spacing(10);
    if !s.note.is_empty() {
        all = all.push(ui.text(s.note).size(13));
    }
    all = all
        .push(
            ui.text_field("User name", &s.user)
                .id(FIRST_FIELD)
                .on_input(Msg::User)
                .on_submit(Msg::Connect),
        )
        .push(
            ui.text_field("Password", &s.password)
                .id(PASSWORD)
                .secure(true)
                .on_input(Msg::Password)
                .on_submit(Msg::Connect),
        );
    if app.keyring {
        all = all.push(switch(
            ui,
            "Remember password",
            s.remember,
            Msg::Remember,
            app.at(Stop::Remember),
        ));
    }
    all.push(buttons(
        app,
        ui,
        None,
        ("Connect", Msg::Connect),
        Kind::Solid,
    ))
}

fn certificate<'a>(
    app: &Remote,
    c: Option<&'a Computer>,
    seen: &Trust,
    changed: bool,
    ui: Ui,
) -> Column<'a> {
    let name = c.map_or("", Computer::title);
    let lost_nla = !seen.nla && c.and_then(|c| c.trust.as_ref()).is_some_and(|t| t.nla);
    let (title, words) = if changed {
        let what = if lost_nla {
            "no longer checks your password before the connection, as it did before"
        } else {
            "does not show the identity it showed before"
        };
        (
            "Warning: this computer has changed".to_owned(),
            format!(
                "{name} {what}. Someone may be pretending to be it and waiting for \
                 your password. Go on only if you know why it changed, such as after \
                 it was set up again."
            ),
        )
    } else if !seen.nla {
        (
            "Connect without Network Level Authentication?".to_owned(),
            format!(
                "{name} cannot check your password before the connection, so your \
                 password goes to whoever holds this certificate. Is this the \
                 fingerprint of that computer?"
            ),
        )
    } else {
        (
            format!("First connection to {name}"),
            "Check that this fingerprint belongs to that computer.".to_owned(),
        )
    };
    let half = seen.fingerprint.len() / 2;
    let (first, second) = seen.fingerprint.split_at(half.min(seen.fingerprint.len()));
    let line = |words: &str| {
        ui.text(words.trim_matches(':').to_owned())
            .size(11)
            .font(iced::Font::MONOSPACE)
    };
    let all = column![
        heading(ui, title),
        ui.text(words).size(13),
        ui.well(column![line(first), line(second)].spacing(2), 6.0)
            .padding(8)
            .width(Length::Fill),
    ]
    .spacing(10);
    let yes = match (changed, seen.nla) {
        (true, _) => "Trust the new one",
        (false, false) => "Trust and connect without it",
        (false, true) => "Trust and connect",
    };
    // Never the default: it takes a click or Tab to it.
    all.push(buttons(app, ui, None, (yes, Msg::Accept), Kind::Raised))
}
