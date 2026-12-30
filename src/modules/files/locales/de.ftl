# SPDX-License-Identifier: GPL-3.0-or-later
module-title = Dateibaum
module-summary = Ein Seitenfeld mit den Dateien des Ordners eines Panes, auf diesem Rechner oder auf einem ssh-Host.
module-short = Dateibaum, folgt dem Pane
module-adds = Das Dateifeld, der Befehl mit Kürzel zum Ein- und Ausblenden und seine Einstellungen.
cmd-files-toggle = Dateibrowser ein- oder ausblenden

# files
a-copy-is-under-way-wait-for-it-to-end = Eine Kopie läuft; warte, bis sie fertig ist.
the-host-of-this-copy-is-no-longer-connected = Der Host dieser Kopie ist nicht mehr verbunden.
downloading-name = { $name } wird heruntergeladen …
uploading-name = { $name } wird hochgeladen …
open-a-host-first-uploads-go-to-the-folder = Öffne zuerst einen Host: Uploads landen im dort zuletzt geöffneten Ordner.
this-path-has-control-characters-it-is-not = Dieser Pfad enthält Steuerzeichen; er wird nicht eingegeben.
choose-enter-open-esc-terminal = ↑↓ wählen · Enter öffnen · Esc Terminal
all-places = Alle Orte
folder-above = Übergeordneter Ordner
done-of-total = { $done } von { $total }
this-folder-is-empty = Dieser Ordner ist leer.
only-the-first-count-entries-are-listed = Nur die ersten { $count } Einträge werden aufgelistet.
count-entries-with-unusable-names-are-not = { $count ->
    [one] 1 Eintrag mit unbrauchbarem Namen wird nicht angezeigt.
   *[other] { $count } Einträge mit unbrauchbaren Namen werden nicht angezeigt.
}
enter-open-up-d-download-u-upload-c-cd-f2 = Enter öffnen · ⌫ hoch · D herunterladen · U hochladen · C cd · F2 umbenennen · Entf löschen
cd-here = cd hierher
download = Herunterladen
downloads-go-to-folder = Downloads landen in { $folder }
uploads-go-to-host-folder = Uploads landen in { $host }:{ $folder }
open-a-host-to-upload-to-it = Öffne einen Host, um dorthin hochzuladen.
preview-in-pane = Vorschau im Bereich
rename = Umbenennen
the-hosts-of-open-ssh-panes-are-listed-here = Die Hosts offener ssh-Bereiche werden hier ebenfalls aufgeführt.
delete-name-on-place-this-cannot-be-undone = „{ $name }“ auf { $place } löschen? Das lässt sich nicht rückgängig machen.
only-an-empty-folder-can-be-deleted = Nur ein leerer Ordner kann gelöscht werden.
rename-name-to-new-on-place = „{ $name }“ auf { $place } in „{ $new }“ umbenennen?
name-exists-already-there-replace-it = „{ $name }“ gibt es dort schon. Ersetzen?
ctrl-enter-confirms-enter-or-esc-cancels = Strg+Enter bestätigt · Enter oder Esc bricht ab
new-name-for-name = Neuer Name für „{ $name }“:
too-large-for-a-preview = Zu groß für eine Vorschau.

# browser
the-file-browser-works-with-ssh-hosts-only = Der Dateibrowser funktioniert nur mit ssh-Hosts.
no-sftp-connection-reason = Keine SFTP-Verbindung: { $reason }
no-sftp-connection-the-host-does-not-offer = Keine SFTP-Verbindung: Der Host bietet kein SFTP an.
that-name-exists-already = Diesen Namen gibt es schon.
this-name-cannot-be-used-on-this-computer = Dieser Name kann auf diesem Computer nicht verwendet werden.
the-host-does-not-say-how-large-the-file-is = Der Host nennt die Größe der Datei nicht.
the-host-sent-more-than-the-size-it-stated = Der Host hat mehr als die angegebene Größe ({ $size }) geschickt; der Download wurde abgebrochen.
only-files-can-be-copied = Nur Dateien können kopiert werden.
cancelled-the-incomplete-file-was-removed = Abgebrochen: Die unvollständige Datei wurde vom Host entfernt.
no-free-name-for-the-new-copy-on-the-host = Kein freier Name für die neue Kopie auf dem Host.
cancelled-the-file-on-the-host-was-left-as-it = Abgebrochen: Die Datei auf dem Host blieb unverändert.
the-old-file-was-removed-but-the-new-copy = Die alte Datei wurde entfernt, aber die neue Kopie konnte ihren Namen nicht übernehmen ({ $error }); sie liegt auf dem Host als { $file }.
type-a-name = Gib einen Namen ein.
a-name-cannot-contain-a-slash-or-control = Ein Name darf keinen Schrägstrich und keine Steuerzeichen enthalten.
