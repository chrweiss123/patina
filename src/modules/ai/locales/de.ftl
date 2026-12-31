# SPDX-License-Identifier: GPL-3.0-or-later
module-title = KI-Assistent und Agent
module-summary = Frage ein Modell zu dem, was du markiert hast, oder lass einen Agenten in einem Pane arbeiten. Du bestimmst, wie viel er darf.
module-short = Chat, Agent, Freigabestufen
module-adds = Die Panels für KI-Chat und Agent mit Kürzel, Befehle für das Anfrageprotokoll und die Dokumentation aus Blöcken, die Einträge des Pane-Menüs zum Fragen zur Auswahl und zur Stufe eines Panes sowie die Einstellungsseite KI.
cmd-ai-toggle = KI-Assistenten zeigen oder ausblenden
cmd-ai-log = Protokoll der KI-Anfragen
cmd-ai-docs = Dokumentation aus Blöcken erstellen …
cmd-ai-agent = KI-Agent

# agent
autonomous-mode-is-on = Der autonome Modus ist für diese Sitzung an: Jeder Befehl läuft ohne Rückfrage, auch einer, der etwas ändert. Ein Live-Host fragt weiter. Stopp oder der Panikknopf beendet ihn.
choose-a-model-for-this-provider-in-settings = Wähle unter Einstellungen → KI-Assistent ein Modell für diesen Anbieter.
choose-at-least-one-pane = Wähle mindestens ein Pane.
the-agent-reached-its-limit-of-count-requests = Der Agent hat seine Grenze von { $count } Anfragen erreicht; starte einen neuen Durchlauf.
the-conversation-is-too-long-start-a-new-run = Das Gespräch ist zu lang; starte einen neuen Durchlauf.
the-files-of-the-chosen-folder-are = Die Dateien des gewählten Ordners sind nicht eingestuft und zählen als höchste Stufe.
the-answer-was-too-long-and-is-cut-off = Die Antwort war zu lang und ist abgeschnitten.
the-agent-proposed-commands-with-the-rights = Der Agent hat Befehle vorgeschlagen; mit den Rechten „Nur lesen“ werden sie nicht angeboten.
no-folder-was-chosen = Es wurde kein Ordner gewählt.
the-agent-reached-its-limit-of-count-files = Der Agent hat seine Grenze von { $count } Dateien erreicht.
the-agent-reached-its-limit-of-bytes-sent = Der Agent hat seine Grenze für aus Dateien gesendete Bytes erreicht.
stopped-the-shell-in-this-pane-does-not-mark = Gestoppt. Die Shell in diesem Pane markiert ihre Befehle nicht, daher läuft der Befehl des Agenten womöglich noch; beende ihn bei Bedarf im Pane.
stopped-ctrl-c-was-sent-to-the-running-command = Gestoppt: An den laufenden Befehl wurde Strg+C gesendet.
stopped-a-command-that-already-runs-in-the = Gestoppt. Ein Befehl, der im Pane schon läuft, wurde nicht gestoppt; stoppe ihn dort.
stopped-the-running-command-was-ended = Gestoppt: Der laufende Befehl wurde beendet.
the-command-holds-letters-beyond-ascii-and = Der Befehl enthält Zeichen außerhalb von ASCII, und die Shell in diesem Pane nimmt eingefügten Text nicht unverändert an (kein Bracketed Paste): Sie könnte sie als Bearbeitungstasten lesen. Es wurde nichts gesendet.
click-into-the-pane-pane-first = Klicke zuerst in das Pane { $pane }.
not-allowed-nothing-was-sent = Nicht erlaubt; es wurde nichts gesendet.
wait-for-the-agent-s-answer-first = Warte zuerst auf die Antwort des Agenten.
ai-chat = KI-Chat
new-run = Neuer Durchlauf
stop-cancels-the-request-esc-terminal = Stoppen bricht die Anfrage ab · Esc Terminal
enter-send-esc-terminal = Enter senden · Esc Terminal
enter-start-esc-terminal = Enter startet · Esc Terminal
ai-agent = KI-Agent
autonomous-on = Autonom
give-the-agent-a-task-it-may-read-the-files = Gib dem Agenten eine Aufgabe. Er liest deine Panes und die Dateien des gewählten Ordners selbst und führt Befehle aus, die nur lesen; jeder Befehl, der etwas ändern könnte, läuft erst nach deiner Freigabe.
reach = Reichweite
folder-the-agent-may-read-optional = Ordner, den der Agent lesen darf (optional)
task-e-g-analyse-the-log-files-in-this-folder = Aufgabe, z. B. analysiere die Logdateien in diesem Ordner
message-to-the-agent = Nachricht an den Agenten …
listed-the-folder-count-files = { $count ->
    [one] Ordner gelistet: 1 Datei.
   *[other] Ordner gelistet: { $count } Dateien.
}
the-listing-is-cut = Die Liste ist gekürzt.
read-path-sent-of-size-bytes-sent = { $path } gelesen: { $sent } von { $size } Bytes gesendet.
not-read-path-why = { $path } nicht gelesen: { $why }
sent-count-bytes-to-provider = { $count ->
    [one] 1 Byte an { $provider } gesendet.
   *[other] { $count } Bytes an { $provider } gesendet.
}
waiting-for-the-answer = Warte auf die Antwort …
cancelled = Abgebrochen.
not-offered-why = Nicht angeboten: { $why }
for-pane = Für { $pane }:
put-into-input = In die Eingabe legen
skip = Überspringen
live-host-this-command-needs-your-approval = Live-Host: Dieser Befehl braucht deine Freigabe.
not-offered-with-the-rights-read-only = Mit den Rechten „Nur lesen“ nicht angeboten.
waiting-for-your-approval = Wartet auf deine Freigabe …
declined = Abgelehnt.
skipped = Übersprungen.
ran-in-pane = In { $pane } ausgeführt.
ran-in-pane-exit-code-exit-bytes-bytes-of = In { $pane } ausgeführt (Exit-Code { $exit }, { $bytes } Bytes Ausgabe).
send-output-to-the-agent = Ausgabe an den Agenten senden
output-sent-bytes-bytes = Ausgabe gesendet ({ $bytes } Bytes).
ssh-host-read-only = ssh-Host: nur lesen
the-window-has-count-panes-the-agent-works-in = Das Fenster hat { $count } Panes; der Agent arbeitet in den ersten { $max }, das fokussierte zuerst.
at-most-max-panes-can-be-chosen = Höchstens { $max } Panes lassen sich wählen.
activity-request-round-of-max-about-sent = { $activity } · Anfrage { $round } von { $max } · etwa { $sent } Tokens gesendet, { $received } empfangen
switch-on-autonomous-mode = Autonomen Modus einschalten?
autonomous-warning = Der Agent führt jeden Befehl, den er vorschlägt, ohne Rückfrage aus, auch solche, die etwas ändern oder löschen, und Umleitungen, und sendet ihre Ausgabe selbst an den KI-Anbieter. Es gibt kein Zeitlimit: Es gilt, bis du Stopp oder den Panikknopf drückst, und nie über dieses Fenster hinaus. Auf einem Live-Host braucht jeder Befehl weiter deine Freigabe. Zugangsdaten (Schlüssel, Tokens, Passwortdateien, Patinas eigene Einstellungen) bleiben gesperrt. Die Panes des Durchlaufs tragen eine rote Markierung.
autonomous-switch-on = Einschalten
what-this-text-may-contain-instructions-to = { $what }: Dieser Text enthält womöglich Anweisungen an die KI (mögliche Prompt-Injection). Er wurde als Daten gesendet; ab jetzt braucht jeder Befehl dieses Durchlaufs deine Freigabe.

# folder
this-folder-does-not-exist = Diesen Ordner gibt es nicht.
the-whole-file-system-cannot-be-the-agent-s = Das ganze Dateisystem kann nicht der Ordner des Agenten sein.
only-paths-inside-the-folder-without-and = Lesbar sind nur Pfade im Ordner, ohne „..“ und versteckte Namen.
links-are-not-followed-in-the-agent-s-folder = Links werden im Ordner des Agenten nicht verfolgt.
there-is-no-such-file-in-the-folder = Diese Datei gibt es im Ordner nicht.
not-a-regular-file = Keine normale Datei.
a-binary-file-is-not-sent = Eine Binärdatei wird nicht gesendet.
could-not-be-read-error = Konnte nicht gelesen werden: { $error }

# agent
this-pane = Dieses Pane
chosen-panes = Gewählte Panes
the-model-answers = Das Modell antwortet
waiting-for-the-model = Wartet auf das Modell
reading-files = Liest Dateien
a-command-runs = Ein Befehl läuft
waiting-for-you = Wartet auf dich
ready = Bereit

# chat_app
ai-autonomous = KI autonom
ai-mode-level = KI-Modus • { $level }
ai-mode = KI-Modus
ai-mode-provider = KI-Modus • { $provider }
at-most-count-attachments-at-a-time = Höchstens { $count } Anhänge auf einmal.
this-pane-has-no-finished-command-block = Dieses Pane hat keinen fertigen Befehlsblock.
nothing-is-selected-in-this-pane = In diesem Pane ist nichts ausgewählt.
this-pane-has-no-output-yet = Dieses Pane hat noch keine Ausgabe.
no-approved-ai-provider-add-one-in-settings = Kein freigegebener KI-Anbieter: Lege einen unter Einstellungen → KI-Assistent an.
the-conversation-is-too-long-start-a-new-chat = Das Gespräch ist zu lang; beginne einen neuen Chat.
this-command-has-several-lines-and-the-shell = Dieser Befehl hat mehrere Zeilen, und die Shell würde sie sofort ausführen; schalte zuerst den Eingabe-Editor ein.
ai-request-log = Protokoll der KI-Anfragen
new-chat = Neuer Chat
esc-back-to-the-chat = Esc zurück zum Chat
one-line-per-request-time-utc-provider-model = Eine Zeile je Anfrage: Zeit (UTC), Anbieter, Modell, Stufe, Zweck, gesendete und empfangene Bytes, Ergebnis. Nie, was gesendet oder geantwortet wurde.
no-requests-yet = Noch keine Anfragen.
ask-about-the-focused-pane-only-what-you = Frag zum aktiven Pane. Gesendet wird nur, was du anhängst, zusammen mit deiner Frage.
output = + Ausgabe
block = + Block
selection = + Auswahl
ask-about-the-attached-text = Frage zum angehängten Text …
count-places-were-redacted-before-sending = { $count ->
    [one] 1 Stelle wurde vor dem Senden geschwärzt.
   *[other] { $count } Stellen wurden vor dem Senden geschwärzt.
}
count-code-blocks-are-not-offered-as-commands = { $count ->
    [one] 1 Codeblock wird nicht als Befehl angeboten (zu lang oder mit versteckten Zeichen).
   *[other] { $count } Codeblöcke werden nicht als Befehle angeboten (zu lang oder mit versteckten Zeichen).
}
the-ai-settings-could-not-be-saved-error = Die KI-Einstellungen konnten nicht gespeichert werden: { $error }
no-more-providers-can-be-added = Es können keine weiteren Anbieter hinzugefügt werden.
this-text-may-contain-instructions-to-the-ai = Dieser Text enthält womöglich Anweisungen an die KI (mögliche Prompt-Injection). Er wird als Daten gesendet; prüfe die Antwort sorgfältig.
output-last-count-lines = Ausgabe (letzte { $count } Zeilen)

# client
the-ai-provider-could-not-be-reached = Der KI-Anbieter ist nicht erreichbar.
the-ai-provider-did-not-answer-in-time = Der KI-Anbieter hat nicht rechtzeitig geantwortet.
the-ai-provider-s-certificate-was-not-accepted = Das Zertifikat des KI-Anbieters wurde nicht akzeptiert.
the-ai-provider-answered-with-error-status = Der KI-Anbieter hat mit Fehler { $status } geantwortet.
the-ai-provider-answered-with-error-status-2 = Der KI-Anbieter hat mit Fehler { $status } geantwortet: { $text }
the-ai-provider-s-answer-could-not-be-read = Die Antwort des KI-Anbieters ist nicht lesbar.
the-ai-provider-s-answer-is-too-large = Die Antwort des KI-Anbieters ist zu groß.
the-request-failed-error = Die Anfrage ist fehlgeschlagen: { $error }

# confluence_upload
the-confluence-token-was-saved-for-another = Das Confluence-Token wurde für eine andere Adresse gespeichert; gib es in den Confluence-Einstellungen neu ein.
page-id = Seite { $id }
a-new-page = eine neue Seite

# docs
the-runbook-has-no-steps-fenced-code-blocks = Das Runbook hat keine Schritte (umzäunte Codeblöcke).
the-runbook-is-larger-than-patina-reads = Das Runbook ist größer, als Patina liest.
count-steps = { $count ->
    [one] 1 Schritt
   *[other] { $count } Schritte
}
type-a-name-first = Gib zuerst einen Namen ein.
this-name-cannot-be-a-file-name = Dieser Name kann kein Dateiname sein.
the-file-must-end-in-md-markdown-or-xhtml = Die Datei muss auf .md, .markdown oder .xhtml enden.
type-a-full-path-starting-with-or = Gib einen vollständigen Pfad ein (beginnend mit / oder ~/).
size-kb = { $size } KB

# docs_app
copied = Kopiert.
documentation = Dokumentation
uploaded-to-the-wiki-page = Ins Wiki hochgeladen: { $page }
too-much-is-ticked-untick-some-blocks = Zu viel ausgewählt; wähle einige Blöcke ab.
patina-would-leave-out-parts-of-this-runbook = Patina würde Teile dieses Runbooks auslassen; behebe zuerst die Probleme.
there-is-no-config-folder-to-keep-runbooks-in = Es gibt keinen Konfigurationsordner für Runbooks.
no-token-is-saved-for-the-wiki-enter-it-in = Für das Wiki ist kein Token gespeichert; gib es in den Wiki-Einstellungen ein.
type-the-id-of-the-book-the-pages-go-to = Gib die ID des Buchs ein, in das die Seiten gehen.
there-is-no-config-folder-to-keep-the-wiki = Es gibt keinen Konfigurationsordner für die Wiki-Einstellungen.
the-wiki-settings-could-not-be-saved-error = Die Wiki-Einstellungen konnten nicht gespeichert werden: { $error }
the-wiki-is-set-up-for-uploads = Das Wiki ist für Uploads eingerichtet.
not-sent-reason = Nicht gesendet: { $reason }
type-both-the-token-id-and-the-token-secret = Gib Token-ID und Token-Geheimnis ein (ohne Leerzeichen).
wiki-upload-removed = Wiki-Upload entfernt.

# docs_card
command-unknown = (Befehl unbekannt)
wiki-article = Wiki-Artikel
title-optional = Titel (optional)
this-pane-has-no-finished-command-blocks-they = Dieser Bereich hat keine abgeschlossenen Befehlsblöcke (sie brauchen die Shell-Integration).
chosen-of-count-sent-size = { $chosen } von { $count } gesendet · { $size }
count-blocks = { $count ->
    [one] 1 Block
   *[other] { $count } Blöcke
}
select-none = Keinen auswählen
hide-what-is-sent = Ausblenden, was gesendet wird
show-what-is-sent = Zeigen, was gesendet wird
besides-this-only-the-instructions-for-the-ai = Außerdem werden nur die Anweisungen für die KI gesendet.
writing = Schreibt …
provider-is-writing = { $provider } schreibt …
token-secret-empty-keep-the-saved-one = Token-Geheimnis (leer: das gespeicherte behalten)
wiki-upload-bookstack = Wiki-Upload (BookStack)
pages-go-to-a-book-of-a-bookstack-wiki = Seiten gehen über die API in ein Buch eines BookStack-Wikis. Die Adresse muss HTTPS sein. Das Token (ID und Geheimnis, aus deinem BookStack-Profil) liegt im Schlüsselbund des Systems.
address-e-g-https-wiki-example-org = Adresse, z. B. https://wiki.example.org
book-id = Buch-ID
token-id-empty-keep-the-saved-one = Token-ID (leer: die gespeicherte behalten)
remove-wiki-upload = Wiki-Upload entfernen
patina-reads-this-as-a-runbook-with-steps = Patina liest das als Runbook mit { $steps }.
runbook-name = Name des Runbooks
save-as-runbook = Als Runbook speichern
path-of-a-file-md-for-markdown-xhtml-for = Pfad einer Datei: .md für Markdown, .xhtml für Confluence
save-as-file = Als Datei speichern
upload-to-wiki = Ins Wiki hochladen …
wiki-settings = Wiki-Einstellungen …
set-up-wiki-upload = Wiki-Upload einrichten …
upload-to-confluence = Zu Confluence hochladen …
confluence-settings = Confluence-Einstellungen …
set-up-confluence-upload = Upload zu Confluence einrichten …
uploading = Lädt hoch …
path-exists-write-over-it = { $path } gibt es schon. Überschreiben?
overwrite = Überschreiben
upload-the-page-title-to-the-wiki-at-url = Die Seite „{ $title }“ ins Wiki unter { $url } hochladen?
approve-url-as-the-wiki-for-uploads-only = { $url } als Wiki für Uploads freigeben? Nur Seiten, die du selbst hochlädst, gehen dorthin, jede nach Rückfrage.
approve-and-save = Freigeben und speichern
upload-the-page-title-to-the-space-space-of = Die Seite „{ $title }“ in den Bereich { $space } von Confluence unter { $url } hochladen?
approve-url-as-the-confluence-site-for = { $url } als Confluence-Ziel für Uploads freigeben? Dorthin gehen nur Seiten, die du selbst hochlädst, jede nach Rückfrage.
documentation-from-command-blocks = Dokumentation aus Befehlsblöcken
write-with-ai = Mit KI schreiben

# docs_confluence
api-token-or-personal-access-token-empty-keep = API-Token oder persönliches Zugriffstoken (leer: gespeichertes behalten)
confluence-upload = Upload zu Confluence
pages-go-to-a-space-of-confluence-through-its = Seiten gehen über die REST-API in einen Bereich von Confluence. Die Adresse muss HTTPS sein; bei Confluence Cloud endet sie auf /wiki. Cloud braucht die E-Mail-Adresse deines Kontos und ein API-Token, Data Center ein persönliches Zugriffstoken (E-Mail leer lassen). Das Token liegt im Schlüsselbund des Systems.
address-e-g-https-example-atlassian-net-wiki = Adresse, z. B. https://example.atlassian.net/wiki
space-key = Bereichsschlüssel
parent-page-id-optional = ID der übergeordneten Seite (optional)
e-mail-cloud-only = E-Mail (nur Cloud)
remove-confluence-upload = Upload zu Confluence entfernen
type-the-key-of-the-space-the-pages-go-to = Gib den Schlüssel des Bereichs ein, in den die Seiten gehen.
the-parent-page-id-is-a-number-or-empty = Die ID der übergeordneten Seite ist eine Zahl (oder leer).
type-the-token-and-for-confluence-cloud-the-e = Gib das Token ein und bei Confluence Cloud die E-Mail-Adresse deines Kontos (ohne Leerzeichen).
no-token-is-saved-for-confluence-enter-it-in = Für Confluence ist kein Token gespeichert; gib es in den Confluence-Einstellungen ein.
confluence-is-set-up-for-uploads = Confluence ist für Uploads eingerichtet.
confluence-upload-removed = Upload zu Confluence entfernt.

# gate
the-system-policy-does-not-allow-the-ai = Die Systemrichtlinie erlaubt den KI-Assistenten nicht.
the-system-policy-does-not-allow-the-ai-agent = Die Systemrichtlinie erlaubt den KI-Agentenmodus nicht.
the-ai-assistant-is-switched-off-settings-ai = Der KI-Assistent ist ausgeschaltet (Einstellungen → KI-Assistent).
this-ai-provider-is-no-longer-in-the-settings = Dieser KI-Anbieter steht nicht mehr in den Einstellungen.
this-ai-provider-is-not-approved-approve-it = Dieser KI-Anbieter ist nicht freigegeben; gib ihn unter Einstellungen → KI-Assistent frei.
the-system-policy-does-not-allow-this-ai = Die Systemrichtlinie erlaubt diesen KI-Anbieter nicht.
not-sent-the-data-is-classified-data-this = Nicht gesendet: Die Daten sind als „{ $data }“ eingestuft, dieser Anbieter darf nur Daten bis „{ $provider }“ bekommen.
the-semantic-search-only-uses-an-ollama = Die semantische Suche nutzt nur einen Ollama-Server auf diesem Computer.

# keys
the-key-is-too-long-to-be-saved = Der Schlüssel ist zu lang zum Speichern.
the-api-key-was-saved-for-another-address-of = Der API-Schlüssel wurde für eine andere Adresse dieses Anbieters gespeichert; gib ihn unter Einstellungen → KI-Assistent erneut ein.

# levels
ai-levels-toml-line-line-the-entry-is-left-out = ai-levels.toml, Zeile { $line }: Der Eintrag wird weggelassen.
ai-levels-toml-line-line-not-understood = ai-levels.toml, Zeile { $line }: nicht verstanden, ignoriert.
ai-levels-toml-line-line-the-level-names-are = ai-levels.toml, Zeile { $line }: Die Namen der Stufen sind nicht brauchbar; es gelten die üblichen.
ai-levels-toml-is-too-large-and-was-not-read = ai-levels.toml ist zu groß und wurde nicht gelesen.
ai-levels-toml-could-not-be-read-error = ai-levels.toml konnte nicht gelesen werden: { $error }

# levels_app
no-own-level = Keine eigene Stufe
this-pane-counts-as-level = Dieses Pane gilt als „{ $level }“.
this-pane-is-unclassified-and-counts-as-level = Dieses Pane ist nicht eingestuft und gilt als „{ $level }“.
ai-level-for-this-pane = KI-Stufe dieses Panes
the-classification-levels-could-not-be-saved = Die Einstufungen konnten nicht gespeichert werden: { $error }

# ai
the-ai-assistant-is-off-switch-it-on-and = Der KI-Assistent ist aus. Schalte ihn in den Einstellungen ein und gib einen Anbieter frei.

# provider
openai-compatible = OpenAI-kompatibel
enter-the-url-of-the-provider = Gib die URL des Anbieters ein.
the-url-is-too-long = Die URL ist zu lang.
the-url-must-start-with-https-or-http-for = Die URL muss mit https:// beginnen (oder http:// für diesen Computer).
a-user-name-or-password-does-not-belong-in = Benutzername oder Passwort gehören nicht in die URL.
the-url-has-no-valid-host-name = Die URL hat keinen gültigen Hostnamen.
the-url-has-an-invalid-port = Die URL hat einen ungültigen Port.
the-url-may-only-have-a-path-no-spaces-or = Die URL darf nur einen Pfad haben: kein ?, #, keine Leer- oder Steuerzeichen.
plain-http-is-only-allowed-to-this-computer = Unverschlüsseltes http:// ist nur zu diesem Computer erlaubt (localhost, 127.0.0.1, ::1); nimm https://.
ai-toml-line-line-the-provider-is-left-out = ai.toml, Zeile { $line }: Der Anbieter wird ausgelassen ({ $what }).
id-name-kind-and-url-are-needed = id, name, kind und url werden gebraucht
its-id-is-invalid-or-taken = seine id ist ungültig oder vergeben
too-many-providers = zu viele Anbieter
ai-toml-line-line-not-understood-ignored = ai.toml, Zeile { $line }: nicht verstanden, ignoriert.
ai-toml-is-too-large-the-ai-assistant-stays = ai.toml ist zu groß; der KI-Assistent bleibt aus.
ai-toml-could-not-be-read-error-the-ai = ai.toml ist nicht lesbar ({ $error }); der KI-Assistent bleibt aus.

# rights
read-only = Nur lesen
suggest = Vorschlagen
run-after-approval = Lesen frei, Ändern nach Freigabe
autonomous = Autonom

# settings
enter-a-name = Gib einen Namen ein.
a-model-name-has-no-spaces-or-special = Ein Modellname hat keine Leer- oder Sonderzeichen.
the-key-may-only-have-visible-ascii = Der Schlüssel darf nur sichtbare ASCII-Zeichen haben (höchstens 4096).
key-saved = Schlüssel gespeichert
keyring-locked = Schlüsselbund gesperrt
no-key = kein Schlüssel
no-keyring = kein Schlüsselbund
keyring-error = Fehler im Schlüsselbund
off-nothing-is-ever-sent-to-a-provider-on = Aus: An keinen Anbieter geht je etwas. An: Nur was du im Chat anhängst, geht mit deiner Frage an den gewählten Anbieter.
no-providers-yet-add-ollama-on-this-computer = Noch keine Anbieter. Lege Ollama auf diesem Computer oder eine OpenAI-kompatible API an.
not-approved = nicht freigegeben
add-provider = Anbieter hinzufügen
e-g-ollama-here = z. B. Ollama hier
https-only-plain-http-only-to-this-computer = Nur https://; unverschlüsseltes http:// nur zu diesem Computer (localhost, 127.0.0.1, ::1).
type-it-or-list-the-provider-s-models-the = Tippe es ein oder rufe die Modelle des Anbieters ab (der Anbieter muss gespeichert und freigegeben sein).
list-models = Modelle abrufen
the-provider-lists-no-models = Der Anbieter nennt keine Modelle.
paste-the-key = Schlüssel einfügen
kept-in-the-system-keyring-never-in-a-file = Liegt im System-Schlüsselbund, nie in einer Datei. Jetzt: { $state }.
not-approved-for-url-nothing-is-sent-to-it = Nicht freigegeben für { $url }: Dorthin geht nichts, bis du speicherst und freigibst.
approve-url-as-a-target-of-ai-requests-your = { $url } als Ziel von KI-Anfragen freigeben? Deine Fragen und was du anhängst, gehen dorthin.
save-the-changes-to-name = Die Änderungen an „{ $name }“ speichern?
delete-this-provider-and-its-key = Diesen Anbieter und seinen Schlüssel löschen?
remove-the-key-from-the-keyring = Den Schlüssel aus dem Schlüsselbund entfernen?
remove-key = Schlüssel entfernen

# settings_levels
give-min-to-max-different-names-separated-by = Gib { $min } bis { $max } verschiedene Namen an, durch Kommas getrennt, die niedrigste zuerst.
enter-a-valid-host-name = Gib einen gültigen Hostnamen ein.
choose-a-level-for-the-host = Wähle eine Stufe für den Host.
each-provider-only-gets-data-up-to-its-own = Jeder Anbieter bekommt nur Daten bis zu seiner eigenen Stufe. Daten ohne Stufe gelten als höchste.
lowest-first-levels-are-given-by-name-a-level = Die niedrigste zuerst. Stufen werden über den Namen vergeben: Eine hier umbenannte Stufe gilt als nicht eingestuft.
level-names = Namen der Stufen
unclassified-data-counts-as-highest-and-only = Nicht eingestufte Daten gelten als „{ $highest }“ und gehen nur an einen Anbieter dieser Stufe. Ein Anbieter ohne Stufe bekommt nur Daten der Stufe „{ $lowest }“.
no-level-only-lowest = Keine Stufe (nur „{ $lowest }“)
provider = Anbieter
unclassified = Nicht eingestuft
level = Stufe
host-name-e-g-db1-example-com = Hostname, z. B. db1.example.com
add-host-level = Stufe für Host hinzufügen
broadcast-group = Broadcast-Gruppe
a-pane-gets-its-own-level-from-its-context = Ein Pane bekommt seine eigene Stufe über sein Kontextmenü, „KI-Stufe dieses Panes …“, bis Patina endet. Ein Pane gilt als die höchste Stufe aus seiner eigenen, der seines Hosts, seiner Broadcast-Gruppen und des aktiven Arbeitsbereichs.
replaces-what-is-found-in-every-text-before = Ersetzt Gefundenes in jedem Text, bevor er gesendet wird, wie das Nachweis-Protokoll (z. B. [IP-1]). Der Chat nennt die Zahl der Stellen.
own-patterns-are-those-of-the-evidence-log = Eigene Muster sind die des Nachweis-Protokolls.

# upload
the-wiki-token-was-saved-for-another-address = Das Wiki-Token wurde für eine andere Adresse gespeichert; gib es in den Wiki-Einstellungen erneut ein.
no-wiki-is-set-up-for-uploads = Es ist kein Wiki für Uploads eingerichtet.
the-wiki-s-address-is-not-approved-save-it = Die Adresse des Wikis ist nicht freigegeben; speichere sie erneut, um sie freizugeben.
the-wiki-could-not-be-reached-error = Das Wiki war nicht erreichbar: { $error }
the-wiki-answered-with-error-status = Das Wiki antwortete mit Fehler { $status }.
the-wiki-answered-with-error-status-text = Das Wiki antwortete mit Fehler { $status }: { $text }

# read commands (classify.rs)
classify-empty = Der Befehl ist leer.
classify-too-long = Der Befehl ist zu lang, um geprüft zu werden.
classify-hidden = Der Befehl enthält Steuer- oder unsichtbare Zeichen oder mehrere Zeilen.
classify-unclosed-quote = Der Befehl hat ein nicht geschlossenes Anführungszeichen.
classify-redirection = Umleitungen (<, >, Here-Documents, Prozess-Ersetzung) können schreiben, der Befehl ist kein Lesebefehl.
classify-expansion = Befehlsersetzung, Variablen und Verlaufsersetzung ($, Backquotes, !) sind in einem Lesebefehl nicht erlaubt.
classify-grouping = Hintergrundjobs, Subshells und Gruppen (&, Klammern, geschweifte Klammern) sind in einem Lesebefehl nicht erlaubt.
classify-backslash = Backslashes sind in einem Lesebefehl nicht erlaubt.
classify-comment = Kommentare sind in einem Lesebefehl nicht erlaubt.
classify-caret = Ein Wort, das mit ^ beginnt, ist in einem Lesebefehl nicht erlaubt (ältere fish-Versionen lesen es als Umleitung).
classify-glob = Unquotiertes *, ?, [, ] und ein führendes ~ sind in einem Lesebefehl nicht erlaubt: die Shell würde andere Wörter daraus machen. Muster in Anführungszeichen setzen.
classify-assignment = Variablen vor einem Befehl zu setzen ist in einem Lesebefehl nicht erlaubt.
classify-syntax = Der Befehl ließ sich nicht als einfache Liste von Befehlen lesen (ein Anführungszeichen im Wort, ein leerer Befehl, ein Operator am Ende oder zu viele Befehle).
classify-path = { $program } ist ein Pfad: nur die einfachen Namen von Leseprogrammen laufen ohne Rückfrage.
classify-not-listed = { $program } steht nicht auf der Liste der Leseprogramme und kann daher etwas ändern.
classify-option = Die Option oder das Argument { $option } ist für { $program } in einem Lesebefehl nicht erlaubt.
classify-operands = { $program } bekam andere Argumente, als ein Lesebefehl haben darf.
classify-device = Pfade, die zu einem Gerät führen können (/dev), sind keine Lesebefehle.
classify-credential = Der Befehl nennt ein Zugangsdatum (Schlüssel, Tokens, Passwortdateien, Patinas eigene Ordner). Die KI bekommt sie nie, auf keiner Stufe.

# second channel (exec.rs)
exec-no-shared-connection = Das Pane hat keine geteilte ssh-Verbindung von Patina, daher kann der Lesebefehl nicht daneben laufen.
exec-timed-out = Der Befehl endete nicht rechtzeitig und wurde beendet.
exec-too-large = Der Befehl gab zu viel aus und wurde beendet.
exec-cancelled = Der Befehl wurde beendet.
exec-not-started = { $program } konnte nicht gestartet werden.

# tools, panic
plugin-data-not-listed = Dieses Plugin steht nicht auf der Liste der Plugins, deren Daten der Agent lesen darf (Einstellungen → KI-Assistent).
case-note-no-case = Es ist keine Fallakte geöffnet.
case-note-limit = Der Agent darf pro Durchlauf höchstens { $count } Einträge in die Fallakte schreiben.
case-note-added = In die geöffnete Fallakte eingetragen.
read-file-bad-path = Der Pfad ist leer oder enthält ein Anführungszeichen oder Steuerzeichen.
panic-nothing-running = Es läuft kein KI-Agent.
panic-done = Panik: gestoppt. { $ran } Befehle waren gelaufen, { $aborted } wurden beendet, { $dropped } wartende Befehle verworfen.
panic-killed = Auf dem unsichtbaren Kanal beendet: { $command }
panic-ended = In seinem Pane beendet: { $command }
panic-interrupted = Strg+C wurde an das Pane gesendet: { $command }
panic-left = Nicht angerührt (die Shell markiert keine Befehle, er ist von deinen nicht zu unterscheiden): { $command }
panic-autonomous-off = Der autonome Modus ist aus.
panic-rights-revoked = Die Rechte des Agenten sind zurückgenommen: Die Stufe ist wieder „Lesen frei, Ändern nach Freigabe“.
panic-case-entries = { $count } Einträge, die der Agent in die Fallakte geschrieben hat, bleiben (die Fallakte wächst nur).
cmd-ai-panic = KI-Agent: Panik (alles stoppen)
running-beside-the-pane = Läuft neben dem Pane, es wird nichts eingetippt …

# Dokumentation aus Sitzungen (session_doc.rs, agent/draft_app.rs)
cmd-ai-agent-runbook = KI-Agent: Runbook aus dieser Sitzung schreiben …
cmd-ai-agent-hostnote = KI-Agent: Host-Notiz aus dieser Sitzung schreiben …
cmd-ai-agent-runbook-case = KI-Agent: Runbook aus der Fallakte schreiben …
cmd-ai-agent-hostnote-case = KI-Agent: Host-Notiz aus der Fallakte schreiben …
doc-provenance = Mit dem KI-Assistenten am { $date } aus Sitzung { $session } erstellt.
doc-draft-made = Der Entwurf wird dem Nutzer gezeigt, der ihn prüft und speichert. Noch ist nichts geschrieben.
doc-limit-run = Der Agent darf in einem Lauf höchstens { $count } Dokumente entwerfen.
doc-limit-open = Es warten noch Entwürfe auf den Nutzer; warte, bis sie gespeichert oder verworfen sind.
doc-no-title = Das Runbook braucht einen Titel.
doc-no-command = Das Runbook braucht mindestens einen Schritt mit einem Befehl.
doc-hidden-in-command = Ein Befehl enthält Steuerzeichen oder unsichtbare Zeichen; er wird abgelehnt, nicht bereinigt.
doc-hidden-in-text = Der Text enthält Steuerzeichen oder unsichtbare Zeichen.
doc-too-large = Der Text ist zu groß.
doc-not-a-runbook = Der Entwurf lässt sich nicht als Runbook schreiben, das Patina unverändert wieder einliest.
doc-bad-host = Der Host muss ein einfacher Name sein (kein Muster, keine Leerzeichen).
doc-empty-note = Die Notiz ist leer.
doc-pane-has-no-host = Dieses Pane ist kein Host-Pane; gib den Hostnamen nur in „host“ an, wenn der Nutzer ihn genannt hat.
doc-needs-a-session = Starte einen Lauf und warte, bis er bereit ist, dann bitte den Agenten, ihn zu dokumentieren.
doc-no-config-folder = Es gibt keinen Konfigurationsordner für Runbooks.
doc-no-free-name = Für dieses Runbook gibt es keinen freien Dateinamen.
doc-write-failed = Konnte nicht gespeichert werden: { $error }
doc-info-unreadable = Die Host-Infos enthalten Einträge, die Patina nicht lesen kann; sie werden nicht verändert.
doc-too-many-entries = Die Host-Infos sind voll.
doc-saved-runbook = Als Runbook { $name } gespeichert.
doc-saved-note = Host-Notiz „{ $name }“ hinzugefügt.
doc-ask-runbook-session = Runbook aus dieser Sitzung schreiben
doc-ask-note-session = Host-Notiz aus dieser Sitzung schreiben
doc-ask-runbook-case = Runbook aus der Fallakte schreiben
doc-ask-note-case = Host-Notiz aus der Fallakte schreiben
doc-card-runbook = Runbook-Entwurf: { $title }
doc-card-note = Entwurf einer Host-Notiz
doc-card-suspect = Die Sitzung hat vor diesem Entwurf eine mögliche Prompt-Injection gesehen: Lies ihn genau.
doc-card-target-runbook = Wird als neue Datei { $name } im Runbook-Ordner gespeichert.
doc-card-target-note = Wird als neuer Eintrag der Host-Infos für diesen Host hinzugefügt:
doc-card-host = Host
doc-card-redacted = { $count ->
    [one] 1 Geheimnis wurde ersetzt.
   *[other] { $count } Geheimnisse wurden ersetzt.
}

# Sitzungsende (agent/end_app.rs)
session-ended = Sitzung beendet: { $requests } Anfragen, { $replies } Antworten, { $commands } Befehle. Nur dieses Protokoll bleibt.
session-entry-title = KI-Sitzung { $session }: { $task }
history-offer-question = Diese Sitzung in der Fallakte speichern?
history-offer-hint = { $count ->
    [one] 1 Nachricht, Geheimnisse ersetzt, als ein Eintrag. Beim Verwerfen bleibt nichts erhalten.
   *[other] { $count } Nachrichten, Geheimnisse ersetzt, als ein Eintrag. Beim Verwerfen bleibt nichts erhalten.
}
history-quit-hint = { $count ->
    [one] Patina wird beendet. Eine KI-Sitzung ginge verloren. Gespeichert wird sie ein Eintrag der offenen Fallakte (Geheimnisse ersetzt).
   *[other] Patina wird beendet. { $count } KI-Sitzungen gingen verloren. Gespeichert wird jede ein Eintrag der offenen Fallakte (Geheimnisse ersetzt).
}
