// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI assistant: chat, providers, request log, settings). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menus, palette, shortcut, settings page names
    ("AI assistant", "KI-Assistent"),
    ("Show or hide the AI assistant", "KI-Assistenten zeigen oder ausblenden"),
    ("Ask AI about the selection", "KI zur Auswahl fragen"),
    ("Ask AI about this block", "KI zu diesem Block fragen"),
    (
        "Only with a selection and the AI assistant set up",
        "Nur mit einer Auswahl und eingerichtetem KI-Assistenten",
    ),
    (
        "Only with the AI assistant set up",
        "Nur mit eingerichtetem KI-Assistenten",
    ),
    ("Command block: ask AI", "Befehlsblock: KI fragen"),
    ("AI request log", "Protokoll der KI-Anfragen"),
    ("Assistant", "Assistent"),
    ("Use the AI assistant", "KI-Assistenten verwenden"),
    ("Providers", "Anbieter"),
    ("In each provider", "In jedem Anbieter"),
    ("Kind of API", "Art der API"),
    ("URL", "URL"),
    ("Model", "Modell"),
    ("API key (optional)", "API-Schlüssel (optional)"),
    ("OpenAI-compatible", "OpenAI-kompatibel"),
    // Chat
    ("+ Output", "+ Ausgabe"),
    ("+ Block", "+ Block"),
    ("+ Selection", "+ Auswahl"),
    ("Selection", "Auswahl"),
    ("Output (last {count} lines)", "Ausgabe (letzte {count} Zeilen)"),
    ("AI mode", "KI-Modus"),
    ("AI mode • {provider}", "KI-Modus • {provider}"),
    ("New chat", "Neuer Chat"),
    ("Open AI settings", "KI-Einstellungen öffnen"),
    ("AI settings", "KI-Einstellungen"),
    ("Put into input", "In die Eingabe legen"),
    ("Ask about the attached text…", "Frage zum angehängten Text …"),
    (
        "Ask about the focused pane. Only what you attach is sent, together with your question.",
        "Frag zum aktiven Pane. Gesendet wird nur, was du anhängst, zusammen mit deiner Frage.",
    ),
    ("Enter send · Esc terminal", "Enter senden · Esc Terminal"),
    ("Esc back to the chat", "Esc zurück zum Chat"),
    ("Waiting for the answer…", "Warte auf die Antwort …"),
    ("Cancelled.", "Abgebrochen."),
    (
        "The answer was too long and is cut off.",
        "Die Antwort war zu lang und ist abgeschnitten.",
    ),
    (
        "1 code block is not offered as a command (too long or with hidden characters).",
        "1 Codeblock wird nicht als Befehl angeboten (zu lang oder mit versteckten Zeichen).",
    ),
    (
        "{count} code blocks are not offered as commands (too long or with hidden characters).",
        "{count} Codeblöcke werden nicht als Befehle angeboten (zu lang oder mit versteckten Zeichen).",
    ),
    ("At most {count} attachments at a time.", "Höchstens {count} Anhänge auf einmal."),
    (
        "Nothing is selected in this pane.",
        "In diesem Pane ist nichts ausgewählt.",
    ),
    (
        "This pane has no finished command block.",
        "Dieses Pane hat keinen fertigen Befehlsblock.",
    ),
    ("This pane has no output yet.", "Dieses Pane hat noch keine Ausgabe."),
    (
        "The conversation is too long; start a new chat.",
        "Das Gespräch ist zu lang; beginne einen neuen Chat.",
    ),
    (
        "No approved AI provider: add one in Settings → AI assistant.",
        "Kein freigegebener KI-Anbieter: Lege einen unter Einstellungen → KI-Assistent an.",
    ),
    (
        "The API key was saved for another address of this provider; enter it again in Settings → AI assistant.",
        "Der API-Schlüssel wurde für eine andere Adresse dieses Anbieters gespeichert; gib ihn unter Einstellungen → KI-Assistent erneut ein.",
    ),
    ("The key is too long to be saved.", "Der Schlüssel ist zu lang zum Speichern."),
    (
        "The wiki token was saved for another address; enter it again in the wiki settings.",
        "Das Wiki-Token wurde für eine andere Adresse gespeichert; gib es in den Wiki-Einstellungen erneut ein.",
    ),
    (
        "Choose a model for this provider in Settings → AI assistant.",
        "Wähle unter Einstellungen → KI-Assistent ein Modell für diesen Anbieter.",
    ),
    (
        "The AI assistant is off. Switch it on and approve a provider in the settings.",
        "Der KI-Assistent ist aus. Schalte ihn in den Einstellungen ein und gib einen Anbieter frei.",
    ),
    (
        "This command has several lines and the shell would run them at once; turn on the input editor first.",
        "Dieser Befehl hat mehrere Zeilen, und die Shell würde sie sofort ausführen; schalte zuerst den Eingabe-Editor ein.",
    ),
    ("Not sent: {reason}", "Nicht gesendet: {reason}"),
    ("The request failed: {error}", "Die Anfrage ist fehlgeschlagen: {error}"),
    // Request log
    ("No requests yet.", "Noch keine Anfragen."),
    (
        "One line per request: time (UTC), provider, model, level, purpose, bytes sent and received, result. Never what was sent or answered.",
        "Eine Zeile je Anfrage: Zeit (UTC), Anbieter, Modell, Stufe, Zweck, gesendete und empfangene Bytes, Ergebnis. Nie, was gesendet oder geantwortet wurde.",
    ),
    // Gate
    (
        "The system policy does not allow the AI assistant.",
        "Die Systemrichtlinie erlaubt den KI-Assistenten nicht.",
    ),
    (
        "The AI assistant is switched off (Settings → AI assistant).",
        "Der KI-Assistent ist ausgeschaltet (Einstellungen → KI-Assistent).",
    ),
    (
        "This AI provider is no longer in the settings.",
        "Dieser KI-Anbieter steht nicht mehr in den Einstellungen.",
    ),
    (
        "This AI provider is not approved; approve it in Settings → AI assistant.",
        "Dieser KI-Anbieter ist nicht freigegeben; gib ihn unter Einstellungen → KI-Assistent frei.",
    ),
    // Client
    (
        "The AI provider could not be reached.",
        "Der KI-Anbieter ist nicht erreichbar.",
    ),
    (
        "The AI provider did not answer in time.",
        "Der KI-Anbieter hat nicht rechtzeitig geantwortet.",
    ),
    (
        "The AI provider's certificate was not accepted.",
        "Das Zertifikat des KI-Anbieters wurde nicht akzeptiert.",
    ),
    (
        "The AI provider answered with error {status}.",
        "Der KI-Anbieter hat mit Fehler {status} geantwortet.",
    ),
    (
        "The AI provider answered with error {status}: {text}",
        "Der KI-Anbieter hat mit Fehler {status} geantwortet: {text}",
    ),
    (
        "The AI provider's answer could not be read.",
        "Die Antwort des KI-Anbieters ist nicht lesbar.",
    ),
    (
        "The AI provider's answer is too large.",
        "Die Antwort des KI-Anbieters ist zu groß.",
    ),
    ("The provider lists no models.", "Der Anbieter nennt keine Modelle."),
    // Provider URLs
    ("The URL is too long.", "Die URL ist zu lang."),
    (
        "The URL must start with https:// (or http:// for this computer).",
        "Die URL muss mit https:// beginnen (oder http:// für diesen Computer).",
    ),
    (
        "A user name or password does not belong in the URL.",
        "Benutzername oder Passwort gehören nicht in die URL.",
    ),
    (
        "The URL has no valid host name.",
        "Die URL hat keinen gültigen Hostnamen.",
    ),
    ("The URL has an invalid port.", "Die URL hat einen ungültigen Port."),
    (
        "The URL may only have a path: no ?, #, spaces or control characters.",
        "Die URL darf nur einen Pfad haben: kein ?, #, keine Leer- oder Steuerzeichen.",
    ),
    (
        "Plain http:// is only allowed to this computer (localhost, 127.0.0.1, ::1); use https://.",
        "Unverschlüsseltes http:// ist nur zu diesem Computer erlaubt (localhost, 127.0.0.1, ::1); nimm https://.",
    ),
    (
        "https:// only; plain http:// only to this computer (localhost, 127.0.0.1, ::1).",
        "Nur https://; unverschlüsseltes http:// nur zu diesem Computer (localhost, 127.0.0.1, ::1).",
    ),
    // ai.toml
    (
        "ai.toml could not be read ({error}); the AI assistant stays off.",
        "ai.toml ist nicht lesbar ({error}); der KI-Assistent bleibt aus.",
    ),
    (
        "ai.toml is too large; the AI assistant stays off.",
        "ai.toml ist zu groß; der KI-Assistent bleibt aus.",
    ),
    (
        "ai.toml, line {line}: not understood, ignored.",
        "ai.toml, Zeile {line}: nicht verstanden, ignoriert.",
    ),
    (
        "ai.toml, line {line}: the provider is left out ({what}).",
        "ai.toml, Zeile {line}: Der Anbieter wird ausgelassen ({what}).",
    ),
    (
        "id, name, kind and url are needed",
        "id, name, kind und url werden gebraucht",
    ),
    ("its id is invalid or taken", "seine id ist ungültig oder vergeben"),
    ("too many providers", "zu viele Anbieter"),
    (
        "The AI settings could not be saved: {error}",
        "Die KI-Einstellungen konnten nicht gespeichert werden: {error}",
    ),
    // Settings page
    (
        "Off: nothing is ever sent to a provider. On: only what you attach in the chat, with your question, goes to the provider you chose.",
        "Aus: An keinen Anbieter geht je etwas. An: Nur was du im Chat anhängst, geht mit deiner Frage an den gewählten Anbieter.",
    ),
    (
        "No providers yet. Add Ollama on this computer or an OpenAI-compatible API.",
        "Noch keine Anbieter. Lege Ollama auf diesem Computer oder eine OpenAI-kompatible API an.",
    ),
    ("Add provider", "Anbieter hinzufügen"),
    (
        "No more providers can be added.",
        "Es können keine weiteren Anbieter hinzugefügt werden.",
    ),
    ("e.g. Ollama here", "z. B. Ollama hier"),
    ("Enter a name.", "Gib einen Namen ein."),
    ("Enter the URL of the provider.", "Gib die URL des Anbieters ein."),
    (
        "A model name has no spaces or special characters.",
        "Ein Modellname hat keine Leer- oder Sonderzeichen.",
    ),
    ("List models", "Modelle abrufen"),
    (
        "Type it, or list the provider's models (the provider must be saved and approved).",
        "Tippe es ein oder rufe die Modelle des Anbieters ab (der Anbieter muss gespeichert und freigegeben sein).",
    ),
    ("Paste the key", "Schlüssel einfügen"),
    (
        "Kept in the system keyring, never in a file. Now: {state}.",
        "Liegt im System-Schlüsselbund, nie in einer Datei. Jetzt: {state}.",
    ),
    (
        "The key may only have visible ASCII characters (at most 4096).",
        "Der Schlüssel darf nur sichtbare ASCII-Zeichen haben (höchstens 4096).",
    ),
    ("key saved", "Schlüssel gespeichert"),
    ("no key", "kein Schlüssel"),
    ("keyring locked", "Schlüsselbund gesperrt"),
    ("no keyring", "kein Schlüsselbund"),
    ("keyring error", "Fehler im Schlüsselbund"),
    ("not approved", "nicht freigegeben"),
    (
        "Not approved for {url}: nothing is sent to it until you save and approve it.",
        "Nicht freigegeben für {url}: Dorthin geht nichts, bis du speicherst und freigibst.",
    ),
    ("Remove key", "Schlüssel entfernen"),
    (
        "Remove the key from the keyring?",
        "Den Schlüssel aus dem Schlüsselbund entfernen?",
    ),
    (
        "Delete this provider and its key?",
        "Diesen Anbieter und seinen Schlüssel löschen?",
    ),
    ("Save the changes to “{name}”?", "Die Änderungen an „{name}“ speichern?"),
    ("Approve and save", "Freigeben und speichern"),
    (
        "Approve {url} as a target of AI requests? Your questions and what you attach go there.",
        "{url} als Ziel von KI-Anfragen freigeben? Deine Fragen und was du anhängst, gehen dorthin.",
    ),
];
