//! Schlankes Terminal mit Split-Panes.

use iced::widget::{container, text};
use iced::{Element, Length, Theme};

fn main() -> iced::Result {
    iced::application(App::default, App::update, App::view)
        .title("Terminal")
        .theme(App::theme)
        .run()
}

#[derive(Default)]
struct App;

#[derive(Debug, Clone)]
enum Message {}

impl App {
    fn update(&mut self, message: Message) {
        match message {}
    }

    fn view(&self) -> Element<'_, Message> {
        container(text("Terminal"))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn theme(&self) -> Theme {
        Theme::Dark
    }
}
