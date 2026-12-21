<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/patina-logo-horizontal-on-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo/patina-logo-horizontal-on-light.svg">
    <img alt="Patina" src="assets/logo/patina-logo-horizontal-on-light.svg" height="96">
  </picture>
</h1>

Patina ist ein schlankes Terminal für Linux mit Split-Panes im Terminator-Stil.
Wayland nativ, X11 als Rückfall. Gebaut mit Rust, [iced](https://iced.rs)
(wgpu) und [alacritty_terminal](https://crates.io/crates/alacritty_terminal).

## Installation

Pakete gibt es unter [Releases](https://github.com/chrweiss123/patina/releases)
(x86_64). Sie laufen auf Ubuntu 22.04+, Debian 12+, aktuellem Fedora,
AlmaLinux 9+ und Arch.

| System                    | Befehl                                                     |
|---------------------------|------------------------------------------------------------|
| Ubuntu, Debian            | `sudo apt install ./patina_<Version>_amd64.deb`            |
| Fedora, AlmaLinux, RHEL   | `sudo dnf install ./patina-<Version>-1.x86_64.rpm`         |
| Arch (AUR)                | `yay -S patina-bin`                                        |
| Überall (AppImage)        | `chmod +x Patina-<Version>-x86_64.AppImage` und starten    |

Nach der Installation startet Patina über das Anwendungsmenü oder mit `patina`.
Grafiktreiber (Vulkan oder OpenGL) und Wayland bzw. X11 müssen vorhanden sein.

### Signaturen prüfen

Jede Datei hat eine Signatur (`.minisig`). Prüfen mit [minisign](https://jedisct1.github.io/minisign/):

```bash
minisign -Vm <Datei> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
```

## Updates

Patina fragt beim Start und danach alle 24 Stunden bei GitHub, ob es eine neuere
Version gibt, und zeigt dann einen Hinweis. Erst nach „Jetzt aktualisieren“ wird
geladen. Installiert wird nur, was eine gültige Signatur des in Patina
eingebauten Schlüssels trägt. Laufende Shells bleiben offen; die neue Version
gilt nach einem Neustart.

| Installation | Update                                                        |
|--------------|---------------------------------------------------------------|
| .deb         | `pkexec apt install` (Passwortabfrage des Systems)            |
| .rpm         | `pkexec dnf install`                                          |
| AppImage     | Die Datei wird ersetzt                                        |
| Arch (AUR)   | Nur Hinweis, Update mit dem AUR-Helper                        |

Abschalten mit `PATINA_NO_UPDATE=1`. Das ist die einzige Netzwerkverbindung von
Patina; es gibt keine Telemetrie.

## Bauen

Benötigt Rust (≥ 1.90) und einen C-Compiler (für `ring`). Grafik- und
Fensterbibliotheken werden erst zur Laufzeit geladen.

```bash
sudo apt install rustc cargo gcc
cargo build --release
cargo run --release
```

Auf schwachen Rechnern begrenzt `cargo build -j 2` die Last. Gestartet wird
die Shell aus `$SHELL`.

## Tastenkürzel

| Kürzel                    | Aktion                                   |
|---------------------------|------------------------------------------|
| Strg+Umschalt+T           | Neuer Tab                                |
| Strg+Bild↑ / Bild↓        | Vorheriger / nächster Tab                |
| Strg+Umschalt+Bild↑/↓     | Tab nach links / rechts verschieben      |
| Strg+Umschalt+O           | Pane darunter teilen                     |
| Strg+Umschalt+E           | Pane daneben teilen                      |
| Strg+Umschalt+W           | Pane schließen (das letzte: Tab, dann Fenster) |
| Alt+Pfeiltasten           | Fokus zum Nachbar-Pane                   |
| Strg+Umschalt+C / V       | Auswahl kopieren / einfügen              |
| Strg+Umschalt+A           | Alles markieren                          |
| Strg+Umschalt+F           | Suchleiste (Enter / Umschalt+Enter: nächster / voriger Treffer, Alt+C: Groß-/Kleinschreibung, Esc: schließen) |
| Strg+Plus / Minus / 0     | Schrift größer / kleiner / Standard      |

Maus: Ziehen markiert (Doppelklick Wort, Dreifachklick Zeile) und legt die
Auswahl in die Primary-Selection, Mittelklick fügt sie ein. Ein Klick fokussiert
ein Pane, die Trenner lassen sich ziehen, das Mausrad scrollt den Verlauf.
Rechtsklick öffnet das Kontextmenü (bei Programmen mit Mausmodus: Umschalt+Rechtsklick).
Strg+Klick auf eine `http`/`https`-Adresse öffnet sie im Browser.
Tabs lassen sich in der Kopfleiste ziehen; Mittelklick schließt einen Tab.
`exit` in der Shell schließt das Pane.

## Sicherheit

- OSC 52 (Clipboard-Zugriff durch Programme) ist abgeschaltet.
- Fenstertitel aus Escape-Sequenzen werden als reiner Text übernommen und gekürzt.
- Eingefügter Text wird bei „Bracketed Paste“ von Escape-Zeichen befreit.
- Netzwerk nur für die Update-Prüfung (HTTPS, nur GitHub), signierte Pakete, keine Telemetrie.

## Lizenz

GPL-3.0-or-later, siehe `LICENSE`. Lizenzen der verwendeten Crates: `THIRDPARTY.md`.

## Schrift

Mitgeliefert ist DejaVu Sans Mono (`assets/fonts`, Lizenz: `LIZENZ-DejaVu.txt`).

## Noch nicht enthalten

Konfigurationsdatei, wählbare Themes, Schriftwahl, gespeicherte Schriftgröße,
Maus-Meldungen an Programme (außer Mausrad).
