# Patina

Patina ist ein schlankes Terminal für Linux mit Split-Panes im Terminator-Stil.
Wayland nativ, X11 als Rückfall. Gebaut mit Rust, [iced](https://iced.rs)
(wgpu) und [alacritty_terminal](https://crates.io/crates/alacritty_terminal).

## Bauen

Benötigt Rust (≥ 1.90) und die Entwicklungspakete (Ubuntu):

```bash
sudo apt install rustc cargo libwayland-dev libxkbcommon-dev libx11-dev \
  libxcb1-dev libfontconfig-dev libfreetype-dev libvulkan-dev
cargo build --release
```

Der Release-Build braucht auf schwachen Rechnern einige Minuten;
`cargo build -j 2` begrenzt die Last.

## Starten

```bash
cargo run --release
```

Gestartet wird die Shell aus `$SHELL`.

## Tastenkürzel

| Kürzel             | Aktion                                  |
|--------------------|-----------------------------------------|
| Strg+Umschalt+O    | Pane darunter teilen                    |
| Strg+Umschalt+E    | Pane daneben teilen                     |
| Strg+Umschalt+W    | Pane schließen (das letzte: Fenster)    |
| Alt+Pfeiltasten    | Fokus zum Nachbar-Pane                  |
| Strg+Umschalt+C    | Auswahl kopieren                        |
| Strg+Umschalt+V    | Einfügen                                |

Maus: Ziehen markiert (Doppelklick Wort, Dreifachklick Zeile) und legt die
Auswahl in die Primary-Selection, Mittelklick fügt sie ein. Ein Klick fokussiert
ein Pane, die Trenner lassen sich ziehen, das Mausrad scrollt den Verlauf.
`exit` in der Shell schließt das Pane.

## Sicherheit

- OSC 52 (Clipboard-Zugriff durch Programme) ist abgeschaltet.
- Fenstertitel aus Escape-Sequenzen werden als reiner Text übernommen und gekürzt.
- Eingefügter Text wird bei „Bracketed Paste“ von Escape-Zeichen befreit.
- Keine Netzwerkzugriffe, keine Telemetrie.

## Lizenz

GPL-3.0-or-later, siehe `LICENSE`. Lizenzen der verwendeten Crates: `THIRDPARTY.md`.

## Schrift

Mitgeliefert ist DejaVu Sans Mono (`assets/fonts`, Lizenz: `LIZENZ-DejaVu.txt`).

## Noch nicht enthalten

Tabs, Konfigurationsdatei, Themes, Suche, Links, Schriftwahl,
Maus-Meldungen an Programme (außer Mausrad).
