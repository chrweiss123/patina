# SPDX-License-Identifier: GPL-3.0-or-later
module-title = SOC-Werkzeuge
module-summary = Text dekodieren, Indikatoren einer Kompromittierung finden und markieren, Triage und eine Zeitleiste.
module-short = Decoder, IOC, Triage
module-adds = Befehle und Menüeinträge zum Dekodieren einer Auswahl und zum Finden von IOCs, die Markierungen auf IOCs und ihre Einstellungen.

# Commands
cmd-soc-timeline = Zeitleiste aller Panes …
cmd-soc-triage = Triage-Set ausführen …
cmd-soc-decode = Auswahl dekodieren
cmd-soc-iocs-find = IOCs suchen
cmd-soc-iocs-block = Befehlsblock: IOCs in der Ausgabe suchen
cmd-soc-iocs-copy = IOC kopieren
cmd-soc-iocs-copy-defanged = IOC entschärft kopieren

# Texte beim Ausschalten des Moduls
triage-stopped-off = Angehalten: die SOC-Werkzeuge wurden ausgeschaltet.

# Texts that used to be in the central table
result-copied = Ergebnis kopiert.
result-copied-as-hex = Ergebnis als Hex kopiert.
selection = Auswahl
count-bytes = { $count ->
    [one] 1 Byte
   *[other] { $count } Bytes
}
text = Text
binary = binär
algorithm-alg-alg = Algorithmus (alg): { $alg }
no-signature-nothing-was-verified = Keine Signatur. Nichts wurde geprüft.
signature-count-bytes-not-verified-anyone = Signatur ({ $count } Bytes) NICHT geprüft: Dieses Token könnte jeder erstellt haben.
decode = Dekodieren
local-only = Nur lokal
auto-decoder = Automatisch: { $decoder }
auto-nothing-fits = Automatisch: nichts passt
only-the-first-4-kib-are-shown-as-a-hex = Nur die ersten 4 KiB werden als Hex-Dump gezeigt; „Ergebnis kopieren“ kopiert alles.
only-the-first-32-kib-are-shown-copy-result = Nur die ersten 32 KiB werden gezeigt; „Ergebnis kopieren“ kopiert alles.
hidden-characters-controls-direction-marks = Verborgene Zeichen (Steuerzeichen, Richtungsmarken) werden als � gezeigt.
close = schließen
back = Zurück
copy-result = Ergebnis kopieren
close-2 = Schließen
scrollback = Verlauf
command-output = Befehlsausgabe
copied-values = { $values } kopiert.
saved-as-file = Gespeichert als { $file }.
a-ticked-value-is-a-secret-it-is-not-sent = Ein angehakter Wert ist ein Geheimnis; er wird nicht an ein Plugin gesendet.
plugin-answered-for-values = { $plugin } hat zu { $values } geantwortet.
copy = Kopieren
open-host = { $host } öffnen
all-count = Alle ({ $count })
look-up-with-plugin = Mit { $plugin } nachschlagen
asking-the-plugin = Frage das Plugin …
tick-at-most-50-values-for-a-lookup = Hake für eine Abfrage höchstens 50 Werte an.
only-the-ticked-values-go-to-the-plugin = Nur die angehakten Werte gehen an das Plugin.
file-iocs-csv = Datei (~/iocs.csv)
save = Speichern
indicators-of-compromise = Indicators of Compromise
looking-for-iocs = Suche nach IOCs …
no-ip-addresses-domains-urls-e-mail = Keine IP-Adressen, Domains, URLs, E-Mail-Adressen oder Hashes gefunden.
defanged = Entschärft
ticked-ticked = { $ticked } angehakt
untick-all = Alle Haken entfernen
tick-all-shown = Alle gezeigten anhaken
the-first-drawn-of-count-values-are-shown = Die ersten { $drawn } von { $count } Werten werden gezeigt; Kopieren und Speichern umfassen alle.
the-text-was-too-long-or-held-too-many = Der Text war zu lang oder enthielt zu viele Werte; nur ein Teil wurde durchsucht.
count-values = { $count ->
    [one] 1 Wert
   *[other] { $count } Werte
}
saved-as-path = Gespeichert als { $path }.
this-row-is-only-in-the-evidence-log-the = Diese Zeile steht nur im Nachweis-Protokoll; die Karte „Nachweis-Protokolle“ zeigt sie.
the-pane-of-this-row-is-closed = Das Pane dieser Zeile ist geschlossen.
the-block-has-left-the-scrollback = Der Block ist nicht mehr im Verlauf.
open-or-create-a-case-first-palette-open = Öffne oder lege zuerst einen Fall an (Palette: „Fall öffnen …“).
the-case-has-these-rows-already = Der Fall enthält diese Zeilen schon.
count-rows-go-into-the-case-file = { $count ->
    [one] 1 Zeile kommt in die Fallakte.
   *[other] { $count } Zeilen kommen in die Fallakte.
}
a-file-of-this-name-exists-already-choose = Eine Datei mit diesem Namen gibt es schon; wähle einen anderen Namen.
the-file-could-not-be-written-error = Die Datei konnte nicht geschrieben werden: { $error }
exit-code-code = Exit-Code { $code }
logged = protokolliert
in-case = in der Akte
count-events = { $count ->
    [one] 1 Ereignis
   *[other] { $count } Ereignisse
}
count-shown = { $count ->
    [one] 1 angezeigt
   *[other] { $count } angezeigt
}
count-ticked = { $count ->
    [one] 1 angekreuzt
   *[other] { $count } angekreuzt
}
timeline = Zeitleiste
read-again = Neu einlesen
filter-by-text = Nach Text filtern …
pane = Pane
all-panes = alle Panes
host = Host
all-hosts = alle Hosts
reading-the-evidence-logs = Nachweis-Protokolle werden gelesen …
no-commands-yet-blocks-appear-with-the = Noch keine Befehle: Blöcke erscheinen mit der Shell-Integration oder einem user@host-Prompt, Protokolle, solange ein Nachweis-Protokoll läuft.
nothing-matches-the-filter = Nichts passt zum Filter.
count-older-rows-are-not-listed-the-export = { $count ->
    [one] 1 ältere Zeile ist nicht aufgeführt (der Export enthält sie).
   *[other] { $count } ältere Zeilen sind nicht aufgeführt (der Export enthält sie).
}
add-to-case = Zum Fall hinzufügen
export-as = Exportieren als
file-absolute-or = Datei (absolut oder ~/ …)
export = Exportieren
redact-in-the-export = Im Export schwärzen:
row = Zeile
tick = ankreuzen
go-to-the-block = zum Block springen
stopped = Gestoppt.
not-started-command-number-reason = Nicht gestartet: Befehl { $number }: { $reason }
not-started-the-pane-is-gone = Nicht gestartet: Das Pane ist weg.
not-started-patina-sees-no-prompt-in-this = Nicht gestartet: Patina sieht in diesem Pane keinen Prompt und kann daher nicht erkennen, wann ein Befehl endet (nötig ist die Shell-Integration oder ein user@host-Prompt).
not-started-the-prompt-is-not-empty-clear = Nicht gestartet: Der Prompt ist nicht leer. Leere die Zeile (Strg+U) und öffne die Karte erneut.
not-started-the-pane-is-on-host-now-not-on = Nicht gestartet: Das Pane ist jetzt auf { $host }, nicht auf dem Host, den die Karte gezeigt hat. Öffne die Karte erneut.
the-pane-is-on-host-now-the-set-stopped = Das Pane ist jetzt auf { $host }: Das Set wurde angehalten.
the-pane-is-gone = Das Pane ist nicht mehr da.
no-prompt-came-back-after-the-last-command = Nach dem letzten Befehl kam kein Prompt zurück.
command-number-was-refused-reason = Befehl { $number } wurde abgelehnt: { $reason }
the-command-could-not-be-sent-a-question-is = Der Befehl konnte nicht gesendet werden (eine Frage ist offen).
command-number-took-longer-than-seconds-s = Befehl { $number } dauerte länger als { $seconds } s und wurde gestoppt.
built-in = eingebaut
own = eigenes
sudo = sudo
count-commands = { $count ->
    [one] 1 Befehl
   *[other] { $count } Befehle
}
triage-sets = Triage-Sets
read-only-command-sets-each-command-runs = Nur lesende Befehls-Sets. Jeder Befehl läuft erst, wenn du das ganze Set gesehen und Ausführen gewählt hast.
review = Prüfen …
running = läuft …
exit-code = Exit { $code }
done = erledigt
cut = gekürzt
timed-out = Zeit überschritten
stopped-2 = beendet
not-run = nicht ausgeführt
run-name = „{ $name }“ ausführen?
count-read-only-commands-one-after-the-other = { $count ->
    [one] 1 nur lesender Befehl, einer nach dem anderen
   *[other] { $count } nur lesende Befehle, einer nach dem anderen
}
the-pane-is-on-a-live-host = Das Pane ist auf einem Live-Host.
the-output-goes-into-the-pane-s-running = Die Ausgabe kommt in das laufende Nachweis-Protokoll des Panes.
an-evidence-log-is-started-for-the-pane-the = Für das Pane wird ein Nachweis-Protokoll gestartet; die Ausgabe kommt hinein.
the-system-policy-allows-no-evidence-log = Die Systemrichtlinie erlaubt kein Nachweis-Protokoll: Die Ausgabe wird nicht protokolliert.
this-set-runs-commands-with-sudo = Dieses Set führt Befehle mit sudo aus.
each-command-with-its-output-goes-into-the = Jeder Befehl kommt mit seiner Ausgabe in die Fallakte „{ $case }“.
no-case-file-is-open-the-output-only-goes = Keine Fallakte ist offen: Die Ausgabe kommt nur ins Nachweis-Protokoll.
each-command-may-take-seconds-s-it-is = Jeder Befehl darf { $seconds } s dauern; danach wird er gestoppt (Strg+C) und das Set endet.
ctrl-enter-runs-esc-goes-back = Strg+Enter führt aus, Esc geht zurück.
commands = Befehle
cancel = Abbrechen
run = Ausführen
running-name = „{ $name }“ läuft
name-ended = „{ $name }“ beendet
done-of-total-commands-ran = { $done } von { $total } Befehlen ausgeführt
count-entries-for-the-case-file = { $count ->
    [one] 1 Eintrag für die Fallakte
   *[other] { $count } Einträge für die Fallakte
}
stop = stoppen
stop-2 = Stoppen
the-command-is-empty = der Befehl ist leer
the-command-is-too-long = der Befehl ist zu lang
the-command-holds-characters-other-than = der Befehl enthält andere Zeichen als druckbares ASCII
the-shell-character-char-is-not-allowed = das Shell-Zeichen { $char } ist nicht erlaubt
a-variable-assignment-in-front-of-the = eine Variablenzuweisung vor dem Befehl ist nicht erlaubt
a-file-pattern-is-only-allowed-in-a-path = ein Dateimuster (* ? [) ist nur in einem Pfad erlaubt, der mit / oder ~/ beginnt
sudo-is-not-allowed-here-or-has-options = sudo ist hier nicht erlaubt (oder hat Optionen)
program-is-not-one-of-the-read-only = { $program } gehört nicht zu den nur lesenden Programmen, die ein Triage-Set ausführen darf
program-an-argument-is-missing-or-the = { $program }: Ein Argument fehlt oder die Argumente sind nicht erlaubt
program-the-argument-word-is-not-allowed-in = { $program }: Das Argument { $word } ist in einem Triage-Set nicht erlaubt
program-needs-n-without-it-every-address-is = { $program } braucht -n (ohne wird jede Adresse im DNS nachgeschlagen)
program-needs-no-pager-a-pager-would-wait = { $program } braucht --no-pager (ein Pager würde auf eine Taste warten)
the-contents-of-path-may-not-be-read-device = der Inhalt von { $path } darf nicht gelesen werden (Gerätedateien, .., /proc-Verweise und Protokollpuffer werden abgelehnt)
the-live-host-guard-calls-it-dangerous-rule = der Live-Host-Schutz hält ihn für gefährlich ({ $rule })
the-file-cannot-be-read = die Datei lässt sich nicht lesen
it-is-no-regular-file = es ist keine normale Datei
the-file-is-larger-than-32-kb = die Datei ist größer als 32 KB
the-file-is-not-utf-8-text = die Datei ist kein UTF-8-Text
line-line-is-not-understood = Zeile { $line } ist nicht verständlich
the-set-has-no-name = das Set hat keinen Namen
the-set-has-no-commands = das Set hat keine Befehle
the-set-has-more-than-100-commands = das Set hat mehr als 100 Befehle
a-set-with-this-name-exists-already = ein Set mit diesem Namen gibt es schon
command-number-reason = Befehl { $number }: { $reason }
triage-set-file-was-not-loaded-reasons = Triage-Set { $file } wurde nicht geladen: { $reasons }
