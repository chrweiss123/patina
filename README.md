# terminal

Schlankes Terminal für Linux (Wayland nativ, X11 als Rückfall) mit Split-Panes
im Terminator-Stil. Gebaut mit Rust, [iced](https://iced.rs) und
[alacritty_terminal](https://crates.io/crates/alacritty_terminal).

## Bauen

Benötigt Rust (≥ 1.90) und die Entwicklungspakete:

```bash
sudo apt install rustc cargo libwayland-dev libxkbcommon-dev libx11-dev \
  libxcb1-dev libfontconfig-dev libfreetype-dev libvulkan-dev
cargo build
```

## Starten

```bash
cargo run
```

## Tastenkürzel

Folgt mit dem Funktionsumfang.
