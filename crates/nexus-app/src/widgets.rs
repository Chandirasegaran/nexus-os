//! Pieces more than one app lays out the same way.

use crate::Ui;
use iced::{
    Element, Length,
    widget::{Id, column, container, text, text_input::TextInput},
};

/// The list of places at the side. `focused` draws the keyboard ring.
pub fn sidebar<'a, M: Clone + 'a>(
    ui: Ui,
    items: &[&'a str],
    selected: usize,
    focused: Option<usize>,
    width: f32,
    pick: impl Fn(usize) -> M,
) -> Element<'a, M> {
    let mut list = column![].spacing(2);
    for (i, label) in items.iter().enumerate() {
        list = list.push(
            ui.row_button(
                text(*label).size(13),
                Some(pick(i)),
                i == selected,
                focused == Some(i),
            )
            .height(32),
        );
    }
    container(ui.scroll(list.padding([8, 8])))
        .width(width)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(ui.panel_fill().into()),
            ..container::Style::default()
        })
        .into()
}

/// The rounded search field; give it an id to focus it from a key.
pub fn search<'a, M: Clone + 'a>(
    ui: Ui,
    id: impl Into<Id>,
    hint: &str,
    value: &str,
    typed: impl Fn(String) -> M + 'a,
) -> TextInput<'a, M> {
    ui.search_field(hint, value).id(id.into()).on_input(typed)
}
