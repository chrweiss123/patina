// SPDX-License-Identifier: GPL-3.0-or-later
//! Stand-ins for the relay management pages (`src/modules/relay/team/`) in the fuzz crate: the real
//! modules need the relay client and the keyring, which the fuzz crate does not build. The
//! settings pages that embed them compile against these empty versions.

pub mod page {
    use crate::settings_ui::Message;
    use iced::Element;

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Request {}

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Msg {}

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct State;

    impl State {
        pub fn update(&mut self, msg: Msg) -> Option<Request> {
            match msg {}
        }
    }

    pub fn button<'a>(_state: &State, _relay: &str) -> Element<'a, Message> {
        iced::widget::Space::new().into()
    }

    pub fn section_of(_state: &State) -> Option<Element<'_, Message>> {
        None
    }
}

pub mod share_page {
    use crate::settings_ui::Message;
    use iced::Element;

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Request {}

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Msg {}

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct State;

    impl State {
        pub fn update(&mut self, msg: Msg) -> Option<Request> {
            match msg {}
        }
    }

    pub fn sections(_state: &State) -> Vec<Element<'_, Message>> {
        Vec::new()
    }
}
