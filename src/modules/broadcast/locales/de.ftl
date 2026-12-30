# SPDX-License-Identifier: GPL-3.0-or-later
module-title = Broadcast
module-summary = In mehrere Panes gleichzeitig tippen, mit gespeicherten Auswahlen und einem Verlauf.
module-short = Eingabe in mehrere Panes
module-adds = Die Befehle und Kürzel zum Starten, Ändern und Beenden eines Broadcasts, den Broadcast-Knopf in der Titelleiste mit Menü und Anzeige, die Eingabezeile, die Einträge in der Palette und im Pane-Menü sowie die Einstellungen.

# Texts that used to be in the central table
broadcast-off = Broadcast aus
broadcast = Broadcast
n-of-1-pane = { $n } von 1 Pane
n-of-total-panes = { $n } von { $total } Panes
send-to-panes = An { $panes } senden
count-live = { $count } Live
comparing-done-total = Vergleiche … { $done }/{ $total }
show-last-result = Letztes Ergebnis zeigen
same-output = Gleiche Ausgabe
count-groups = { $count } Gruppen
send = Senden
cancel = Abbrechen
paste = Einfügen
a-question-about-these-panes-is-open-in = In einem anderen Fenster ist eine Frage zu diesen Panes offen.
no-open-pane = Kein offenes Pane
t-1-open-pane = 1 offenes Pane
count-open-panes = { $count } offene Panes
no-open-pane-matches-name = Kein offenes Pane passt zu „{ $name }“.
saved-name = „{ $name }“ gespeichert.
answer-the-open-question-first = Beantworte zuerst die offene Frage.
dropdown-tab = Dropdown · { $tab }
window-n-tab = Fenster { $n } · { $tab }
unknown-version-version = unbekannte Version { $version }
the-broadcast-history-could-not-be-read-it = Der Broadcast-Verlauf konnte nicht gelesen werden; er beginnt leer: { $error }
the-broadcast-history-could-not-be-saved = Der Broadcast-Verlauf konnte nicht gespeichert werden: { $error }
the-broadcast-history-file-could-not-be = Die Datei des Broadcast-Verlaufs konnte nicht gelesen werden; sie bleibt, wie sie ist, bis der nächste Befehl sie ersetzt: { $error }
the-broadcast-history-file-could-not-be-2 = Die Datei des Broadcast-Verlaufs konnte nicht gelöscht werden: { $error }
to-all-panes-in-this-tab = An alle Panes im Tab
to-all-panes-of-the-group = An alle Panes der Gruppe
choose-panes = Panes auswählen …
click-panes-in-the-window = Panes im Fenster anklicken …
broadcast-to-panes = Broadcast an { $panes }
add-more-panes = Weitere hinzufügen …
click-panes = Panes anklicken …
save-selection = Auswahl speichern …
copy-host-names = Hostnamen kopieren
stop-broadcast = Broadcast beenden
saved-selections = Gespeicherte Auswahlen
count-more-in-the-palette = { $count } weitere in der Palette
manage-selections = Auswahlen verwalten …
recent-commands = Letzte Befehle
filter-by-host-or-pane-name-e-g-live-dns = Nach Host oder Pane-Name filtern, z. B. *-live-*, dns-*
all-panes = Alle Panes
only-live = Nur Live
without-live = Ohne Live
all = Alle
none = Keine
invert = Umkehren
no-pane-matches-the-filter = Kein Pane passt zum Filter.
n-of-total-selected = { $n } von { $total } ausgewählt
move = wählen
select = markieren
apply = Übernehmen
start-broadcast = Broadcast starten
click-in-window = Im Fenster anklicken
choose-panes-for-broadcast = Panes für Broadcast auswählen
some-patterns-are-ignored-at-most-32-no = Einige Muster werden ignoriert (höchstens 32, keine Steuerzeichen).
selected = Ausgewählt
click-to-select = Zum Auswählen klicken
count-selected = { $count } ausgewählt
click-panes-to-choose-them-for-broadcast = Klicke Panes an, um sie für den Broadcast auszuwählen
enter-applies-esc-cancels = Enter übernimmt · Esc bricht ab
save-broadcast-selection = Broadcast-Auswahl speichern
saved-as-host-names-and-patterns-not-as = Gespeichert als Hostnamen und Muster, nicht als Panes: Es zählt, welche Panes beim Anwenden offen sind.
name = Name
e-g-dns-live = z. B. DNS live
hosts = Hosts
separated-by-commas-or-spaces = Durch Kommas oder Leerzeichen getrennt
patterns = Muster
t-1-pane-without-a-host-name-is-left-out = 1 Pane ohne Hostnamen wird nicht gespeichert.
replace-selection = Auswahl ersetzen
save = Speichern
count-hosts = { $count ->
    [one] 1 Host
   *[other] { $count } Hosts
}
count-patterns = { $count ->
    [one] 1 Muster
   *[other] { $count } Muster
}
a-selection-needs-a-name = Eine Auswahl braucht einen Namen.
invalid-host-name-host = Ungültiger Hostname: { $host }
a-selection-can-hold-at-most-count-hosts = Eine Auswahl kann höchstens { $count } Hosts enthalten.
check-the-patterns-at-most-32-without = Prüfe die Muster: höchstens 32, ohne Steuerzeichen.
add-a-host-or-a-pattern = Gib einen Host oder ein Muster an.
t-1-saved-broadcast-selection-could-not-be = 1 gespeicherte Broadcast-Auswahl konnte nicht gelesen werden.
before-the-selections-are-saved-again-the = Bevor die Auswahlen wieder gespeichert werden, wird die Datei nach { $path } kopiert.
could-not-read-the-broadcast-selections = Die Broadcast-Auswahlen konnten nicht gelesen werden: { $reason }
could-not-save-the-broadcast-selections = Die Broadcast-Auswahlen konnten nicht gespeichert werden: { $reason }
the-file-has-entries-patina-could-not-read = die Datei hat Einträge, die Patina nicht lesen konnte, und { $path } enthält schon eine frühere Sicherung; korrigiere die Datei oder verschiebe die Sicherung
the-file-cannot-be-read-reason-correct-or = die Datei ist nicht lesbar ({ $reason }); korrigiere oder entferne sie zuerst
the-broadcast-selections-file-had-entries = Die Datei der Broadcast-Auswahlen hatte Einträge, die Patina nicht lesen konnte; die vorherige Fassung wurde als { $path } gesichert.
at-most-count-selections = höchstens { $count } Auswahlen

# Texts that used to be in the central table
the-selections-would-make-the-file-larger = die Auswahlen würden die Datei größer als 1 MiB machen
the-file-was-changed-on-disk-and-has-been = die Datei wurde auf der Platte geändert und neu eingelesen; wiederhole deine Änderung

# Texts that used to be in the central table
send-1-line-to-panes-panes = 1 Zeile an { $panes } Panes senden?
send-lines-lines-to-panes-panes = { $lines } Zeilen an { $panes } Panes senden?
paste-1-line-into-panes-panes = 1 Zeile in { $panes } Panes einfügen?
paste-lines-lines-into-panes-panes = { $lines } Zeilen in { $panes } Panes einfügen?
t-1-host-of-name-is-not-open = 1 Host aus „{ $name }“ ist nicht offen.
count-hosts-of-name-are-not-open = { $count } Hosts aus „{ $name }“ sind nicht offen.
time-1-host = { $time } · 1 Host
time-count-hosts = { $time } · { $count } Hosts
count-panes-without-a-host-name-are-left-out = { $count } Panes ohne Hostnamen werden nicht gespeichert.
count-saved-broadcast-selections-could-not = { $count } gespeicherte Broadcast-Auswahlen konnten nicht gelesen werden.

# Commands
cmd-broadcast-menu = Broadcast-Menü
cmd-broadcast-input-toggle = Broadcast-Eingabezeile ein/aus
cmd-broadcast-start-tab = Broadcast an alle Panes im Tab
cmd-broadcast-start-group = Broadcast an alle Panes der Gruppe
cmd-broadcast-stop = Broadcast beenden
cmd-broadcast-pick = Broadcast: Panes auswählen …
cmd-broadcast-click = Broadcast: Panes anklicken …
cmd-broadcast-result = Broadcast: letztes Ergebnis zeigen
cmd-broadcast-copy-hosts = Broadcast: Hostnamen kopieren
cmd-broadcast-pane-toggle = Diesen Pane vom Broadcast ausnehmen oder wieder einbeziehen
cmd-broadcast-pane-toggle-exclude = Dieses Pane vom Broadcast ausnehmen
cmd-broadcast-pane-toggle-include = Dieses Pane wieder in den Broadcast aufnehmen

# The header button
pill-all = Broadcast · { $n }
pill-some = Broadcast · { $n } von { $total }
