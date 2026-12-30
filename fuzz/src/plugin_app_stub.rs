// SPDX-License-Identifier: GPL-3.0-or-later
//! A stand-in for the part of `src/plugin_app/` the title bar draws (`plugin_app/` needs the
//! plugin runtime and the keyring, which the fuzz crate does not build).

pub mod view {
    use iced::Element;

    /// What shows a view of a plugin.
    #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub struct TreeKey;

    /// What the user did in a view of a plugin.
    #[derive(Clone, Debug, PartialEq)]
    pub struct UiMsg;

    pub struct UiState;

    pub type Trees = std::collections::BTreeMap<TreeKey, UiState>;

    pub fn item_size() -> iced::Size {
        iced::Size::new(320.0, 28.0)
    }

    pub fn item_tree<'a>(_: &'a UiState) -> Element<'a, UiMsg> {
        iced::widget::text("").into()
    }

    /// An item of a bar as the bar draws it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct BarView {
        pub plugin: String,
        pub id: String,
        pub text: String,
        pub tip: String,
        pub command: Option<String>,
        pub tree: Option<TreeKey>,
    }

    pub fn pill<'a, M: Clone + 'a>(item: &BarView, _on_press: Option<M>) -> Element<'a, M> {
        iced::widget::text(item.text.clone()).into()
    }
}
