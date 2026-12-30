// SPDX-License-Identifier: GPL-3.0-or-later
//! A stand-in for the part of `src/plugin_app/` the title bar draws (`plugin_app/` needs the
//! plugin runtime and the keyring, which the fuzz crate does not build).

pub mod view {
    use iced::Element;

    /// An item of a bar as the bar draws it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct BarView {
        pub plugin: String,
        pub id: String,
        pub text: String,
        pub tip: String,
        pub command: Option<String>,
    }

    pub fn pill<'a, M: Clone + 'a>(item: &BarView, _on_press: Option<M>) -> Element<'a, M> {
        iced::widget::text(item.text.clone()).into()
    }
}
