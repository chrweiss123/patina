// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing without a window: the view of the app is laid out and drawn with the software
//! renderer (tiny-skia) like a real frame, and every tenth frame is rasterised. Overlays
//! (menus, tooltips) are not drawn: there is no `UserInterface` outside the runtime.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use iced::advanced::layout::{Limits, Node};
use iced::advanced::renderer::{Headless, Style};
use iced::advanced::widget::Tree;
use iced::advanced::{mouse, Layout, Renderer as _};
use iced::{Color, Pixels, Rectangle, Size};

use crate::App;

pub struct Painter {
    renderer: iced::Renderer,
    tree: Option<Tree>,
    /// The size of the window being drawn (logical pixels).
    pub size: Size,
    pub frames: u64,
}

/// Runs a future that is ready at once (the software renderer's constructor).
fn ready<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("the software renderer did not start at once"),
    }
}

impl Painter {
    pub fn new(size: Size) -> Self {
        let renderer = ready(<iced::Renderer as Headless>::new(
            crate::fonts::UI_FONT,
            Pixels(14.0),
            Some("tiny-skia"),
        ))
        .expect("the software renderer is available");
        Self {
            renderer,
            tree: None,
            size,
            frames: 0,
        }
    }

    /// One frame of what `app` shows; every tenth one is rasterised.
    pub fn frame(&mut self, app: &App) {
        self.draw(app);
        self.frames += 1;
        if self.frames.is_multiple_of(10) {
            let _pixels = self.pixels();
        }
    }

    /// Draws `app` and returns the pixels (RGBA) of the frame.
    #[cfg(test)]
    pub fn raster(&mut self, app: &App) -> Vec<u8> {
        self.draw(app);
        self.pixels()
    }

    /// Lays out and draws what `app` shows (the renderer keeps the primitives).
    fn draw(&mut self, app: &App) {
        let mut element = app.view();
        let tree = match &mut self.tree {
            Some(tree) => {
                tree.diff(&element);
                tree
            }
            None => self.tree.insert(Tree::new(&element)),
        };
        let node: Node = element.as_widget_mut().layout(
            tree,
            &self.renderer,
            &Limits::new(Size::ZERO, self.size),
        );
        let bounds = Rectangle::with_size(self.size);
        self.renderer.reset(bounds);
        let theme = app.theme();
        let style = Style {
            text_color: theme.palette().text,
        };
        element.as_widget().draw(
            tree,
            &mut self.renderer,
            &theme,
            &style,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &bounds,
        );
    }

    /// Rasterises what was drawn last, at most 4096 pixels a side (the rest of a huge window
    /// is cut off).
    fn pixels(&mut self) -> Vec<u8> {
        let size = Size::new(
            self.size.width.clamp(1.0, 4096.0) as u32,
            self.size.height.clamp(1.0, 4096.0) as u32,
        );
        self.renderer.screenshot(size, 1.0, Color::BLACK)
    }
}
