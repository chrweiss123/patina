// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: draws what an [`App`] shows with the software renderer into PNG files (for
//! looking at, not for comparing). Used by the `*_shots` tests.

use iced::advanced::layout::Limits;
use iced::advanced::widget::Tree;
use iced::{Rectangle, Size};

use crate::App;

/// A few lines of a shell session in the (first) terminal pane.
pub(crate) fn terminal_lines(app: &App) {
    let terminal = app
        .tab()
        .panes
        .iter()
        .map(|(_, pane)| pane)
        .find(|pane| !pane.is_content_only())
        .expect("a terminal pane");
    // The shell of the test may have printed a prompt: start on a clean line. The lines are
    // short since the grid keeps its size when a pane is split off (no resize runs here).
    let lines = "\r\x1b[2K\x1b]133;A\x07$ \x1b]133;B\x07ssh ops@db-01.example.com\r\n\
                 Last login: Thu Jan  1 01:52:11 2026\r\n\
                 \x1b]133;A\x07ops@db-01:~$ \x1b]133;B\x07systemctl is-failed replication\r\n\
                 failed\r\n\
                 \x1b]133;A\x07ops@db-01:~$ \x1b]133;B\x07";
    crate::blocks::tests::feed_session(&terminal.session, lines);
}

/// What `app` shows in a `size` window, as RGBA pixels: laid out, given one redraw event (the
/// widgets take their look from it, as in a window; without it every button looks disabled)
/// and drawn with the software renderer. Overlays (menus, tooltips) are not drawn.
pub(crate) fn raster(app: &App, size: Size) -> Vec<u8> {
    raster_of(app.view(), size, &app.theme())
}

/// [`raster`] for any element (a card alone), in `theme`.
pub(crate) fn raster_of<M>(
    mut element: iced::Element<'_, M>,
    size: Size,
    theme: &iced::Theme,
) -> Vec<u8> {
    use iced::advanced::renderer::{Headless, Style};
    use iced::advanced::{clipboard, Layout, Renderer as _, Shell};
    let mut renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut tree = Tree::new(&element);
    let limits = Limits::new(Size::ZERO, size);
    let mut node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    let bounds = Rectangle::with_size(size);
    let redraw = iced::Event::Window(iced::window::Event::RedrawRequested(
        iced::time::Instant::now(),
    ));
    let mut messages = Vec::new();
    let mut shell = Shell::new(&mut messages);
    element.as_widget_mut().update(
        &mut tree,
        &redraw,
        Layout::new(&node),
        iced::mouse::Cursor::Unavailable,
        &renderer,
        &mut clipboard::Null,
        &mut shell,
        &bounds,
    );
    if shell.is_layout_invalid() {
        node = element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits);
    }
    renderer.reset(bounds);
    element.as_widget().draw(
        &tree,
        &mut renderer,
        theme,
        &Style {
            text_color: theme.palette().text,
        },
        Layout::new(&node),
        iced::mouse::Cursor::Unavailable,
        &bounds,
    );
    renderer.screenshot(
        iced::Size::new(size.width as u32, size.height as u32),
        1.0,
        // What a window is cleared to: the gaps between the panes show it.
        theme.palette().background,
    )
}

/// The messages `element`, laid out in a `size` window, publishes for `events`, each with the
/// cursor at its point: the way a window routes the mouse through the widgets (a test that
/// sends messages directly cannot see a handle without area or a layer that takes the press).
pub(crate) fn messages_of<M>(
    mut element: iced::Element<'_, M>,
    size: Size,
    events: &[(iced::Event, iced::Point)],
) -> Vec<M> {
    use iced::advanced::renderer::Headless;
    use iced::advanced::{clipboard, Layout, Shell};
    let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut tree = Tree::new(&element);
    let limits = Limits::new(Size::ZERO, size);
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    let bounds = Rectangle::with_size(size);
    let mut messages = Vec::new();
    for (event, at) in events {
        let mut shell = Shell::new(&mut messages);
        element.as_widget_mut().update(
            &mut tree,
            event,
            Layout::new(&node),
            iced::mouse::Cursor::Available(*at),
            &renderer,
            &mut clipboard::Null,
            &mut shell,
            &bounds,
        );
    }
    messages
}

/// A press of the left mouse button at `at`, for [`messages_of`].
pub(crate) fn press(at: iced::Point) -> (iced::Event, iced::Point) {
    let button = iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left);
    (iced::Event::Mouse(button), at)
}

/// The cursor moving to `at`, for [`messages_of`].
pub(crate) fn moved(at: iced::Point) -> (iced::Event, iced::Point) {
    (
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: at }),
        at,
    )
}

/// Writes what `app` shows in a `size` window to `<dir>/<name>.png`.
pub(crate) fn shot(app: &App, size: Size, dir: &std::path::Path, name: &str) {
    write_png(raster(app, size), size, dir, name);
}

/// [`shot`] for any element (a page alone), in `theme`.
pub(crate) fn shot_of<M>(
    element: iced::Element<'_, M>,
    size: Size,
    theme: &iced::Theme,
    dir: &std::path::Path,
    name: &str,
) {
    write_png(raster_of(element, size, theme), size, dir, name);
}

fn write_png(pixels: Vec<u8>, size: Size, dir: &std::path::Path, name: &str) {
    let (width, height) = (size.width as u32, size.height as u32);
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    let path = dir.join(format!("{name}.png"));
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    eprintln!("wrote {}", path.display());
}
