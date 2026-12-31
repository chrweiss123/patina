// SPDX-License-Identifier: GPL-3.0-or-later
//! The preview drawn offscreen, from made-up files of every kind. `every_kind_draws` lays
//! out and draws each one (no panic, something is painted); the ignored test `shots` writes
//! PNG files into the folder named by `PATINA_SCREENS_DIR`.

use std::rc::Rc;
use std::sync::Arc;

use iced::advanced::layout::{Layout, Limits, Node as LNode};
use iced::advanced::renderer::{Headless, Style};
use iced::advanced::widget::Tree;
use iced::advanced::{mouse, Renderer as _};
use iced::{Element, Rectangle, Size};
use patina_ids::PaneId;

use super::{Answer, Msg, Reply, Settings, State};
use crate::fonts::UI_FONT;

pub const SIZE: Size = Size::new(900.0, 560.0);

pub fn sample(name: &str) -> Vec<u8> {
    match name {
        "README.md" => include_str!("../../../../testdata/preview/README.md").as_bytes().to_vec(),
        "config.json" => br#"{"service": "alarm-list", "version": "3.0.0", "replicas": 3, "enabled": true, "tags": ["noc", "demo"], "limits": {"cpu": "500m", "memory": "256Mi", "burst": null}, "hosts": [{"name": "web-fra-12", "up": true, "load": 0.42}, {"name": "sw-core-02", "up": false, "load": 3.1}, {"name": "db-ber-03", "up": true, "load": 1.07}]}"#.to_vec(),
        "deploy.yaml" => b"# made-up deployment\nname: alarm-list\nreplicas: 3\nimage: registry.example.org/noc/alarm-list:3.0.0\nenv:\n  - name: LEVEL\n    value: info\n  - name: SITE\n    value: \"fra\"\nports: [8080, 8443]\nresources: {cpu: 500m, memory: 256Mi}\nnotes: |\n  first line\n  second line\n".to_vec(),
        "hosts.csv" => b"host,site,status,load,last_seen\nweb-fra-12,fra,up,0.42,2026-12-30T10:15:00Z\nsw-core-02,ber,down,3.10,2026-12-30T09:58:12Z\ndb-ber-03,ber,up,1.07,2026-12-30T10:14:41Z\nlb-fra-01,fra,degraded,2.55,2026-12-30T10:15:03Z\nmx-ham-02,ham,up,0.08,2026-12-30T10:14:59Z\n".to_vec(),
        "access.log" => {
            let mut s = String::new();
            for i in 0..60 {
                s += &format!("2026-12-30T10:{:02}:{:02}Z web-fra-12 nginx[412]: 203.0.113.{} GET /index.html 200 {}\n", i / 4, (i * 7) % 60, 10 + i % 5, 512 + i * 13);
                if i % 9 == 4 {
                    s += &format!("2026-12-30T10:{:02}:{:02}Z web-fra-12 nginx[412]: error: connection refused from 198.51.100.7 (sha256 {})\n", i / 4, (i * 7) % 60, "ab12".repeat(16));
                }
            }
            s.into_bytes()
        }
        "notes.txt" => "Plain notes\n\n\tindented with a tab\nÜmläute and 日本語 are fine\n".as_bytes().to_vec(),
        _ => Vec::new(),
    }
}

pub fn png() -> Vec<u8> {
    let (w, h) = (240u32, 140u32);
    let mut px = Vec::new();
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 160, 255]);
        }
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&px).unwrap();
    writer.finish().unwrap();
    out
}

pub fn state(name: &str, bytes: &[u8], host: Option<&str>) -> State {
    let mut s = State::new(1, &format!("/srv/demo/{name}"), host, Settings::default());
    let doc = crate::modules::preview::parse(name, bytes, false);
    let _ = s.update(Msg::Loaded(Reply(Arc::new(Ok(Answer::Doc(
        Box::new(doc),
        super::source::Stamp {
            size: Some(bytes.len() as u64),
            ..Default::default()
        },
        false,
    ))))));
    s
}

fn fonts() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut fs = iced::advanced::graphics::text::font_system()
            .write()
            .unwrap();
        for bytes in crate::fonts::FONT_FILES {
            fs.load_font(std::borrow::Cow::Borrowed(bytes));
        }
    });
}

pub struct Placed<'a> {
    element: Element<'a, Msg>,
    tree: Tree,
    node: LNode,
    renderer: iced::Renderer,
    size: Size,
}

pub fn place<'a>(element: Element<'a, Msg>, size: Size) -> Placed<'a> {
    fonts();
    let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut element = element;
    let mut tree = Tree::new(&element);
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &Limits::new(Size::ZERO, size));
    Placed {
        element,
        tree,
        node,
        renderer,
        size,
    }
}

impl Placed<'_> {
    pub fn pixels(&mut self) -> Vec<u8> {
        let bounds = Rectangle::with_size(self.size);
        self.renderer.reset(bounds);
        let theme = iced::Theme::Dark;
        self.element.as_widget().draw(
            &self.tree,
            &mut self.renderer,
            &theme,
            &Style {
                text_color: theme.palette().text,
            },
            Layout::new(&self.node),
            mouse::Cursor::Unavailable,
            &bounds,
        );
        self.renderer.screenshot(
            Size::new(self.size.width as u32, self.size.height as u32),
            1.0,
            crate::shell::style::color(crate::tokens_iced::tokens().color.pane_header),
        )
    }
}

fn framed(s: &State) -> Element<'_, Msg> {
    let t = crate::tokens_iced::tokens();
    iced::widget::container(s.framed(
        t,
        PaneId(1),
        true,
        Rc::new(|_| Msg::Release),
        |m| m,
        Vec::new(),
    ))
    .padding(8)
    .style(|_| iced::widget::container::Style {
        background: Some(iced::Background::Color(crate::shell::style::color(
            crate::tokens_iced::tokens().color.bg,
        ))),
        ..Default::default()
    })
    .into()
}

fn all() -> Vec<(&'static str, State)> {
    let mut v: Vec<(&'static str, State)> = Vec::new();
    for (shot, name) in [
        ("markdown", "README.md"),
        ("json", "config.json"),
        ("yaml", "deploy.yaml"),
        ("csv", "hosts.csv"),
        ("log", "access.log"),
        ("text", "notes.txt"),
    ] {
        v.push((
            shot,
            state(
                name,
                &sample(name),
                if shot == "log" {
                    Some("web-fra-12")
                } else {
                    None
                },
            ),
        ));
    }
    v.push(("image", state("gradient.png", &png(), None)));
    v.push((
        "image-refused",
        state("photo.jpg", b"\xff\xd8\xff\xe0 jpeg", None),
    ));
    v.push((
        "binary",
        state(
            "blob.bin",
            &(0..=255u8).cycle().take(700).collect::<Vec<_>>(),
            None,
        ),
    ));
    v.push((
        "broken-json",
        state("bad.json", b"{\n  \"a\": 1,\n  \"b\": ]\n}\n", None),
    ));
    let mut loading = State::new(
        2,
        "/srv/demo/slow.log",
        Some("db-ber-03"),
        Settings::default(),
    );
    loading.start_loading();
    v.push(("loading", loading));
    let mut failed = State::new(3, "/srv/demo/gone.txt", None, Settings::default());
    let _ = failed.update(Msg::Loaded(Reply(Arc::new(Err(
        "No such file or directory".into(),
    )))));
    v.push(("failed", failed));
    v
}

#[test]
fn every_kind_draws() {
    for (name, s) in all() {
        let mut p = place(framed(&s), SIZE);
        let pixels = p.pixels();
        assert!(
            pixels.chunks(4).any(|px| px[0] != pixels[0]),
            "{name} drew nothing"
        );
    }
}

#[test]
#[ignore = "writes pictures: set PATINA_SCREENS_DIR"]
fn shots() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, s) in all() {
        let mut p = place(framed(&s), SIZE);
        let pixels = p.pixels();
        let path = dir.join(format!("preview-{name}.png"));
        let file = std::fs::File::create(&path).unwrap();
        let mut enc = png::Encoder::new(
            std::io::BufWriter::new(file),
            SIZE.width as u32,
            SIZE.height as u32,
        );
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&pixels).unwrap();
        w.finish().unwrap();
        eprintln!("wrote {}", path.display());
    }
}
