// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (rules: the model, rules.toml, export and import of the rules).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Area and kinds
    ("Rules", "Regeln"),
    ("Output", "Ausgabe"),
    ("Command end", "Befehlsende"),
    ("Connection", "Verbindung"),
    ("Plugin channel", "Plugin-Kanal"),
    ("Notice", "Hinweis"),
    ("Mark", "Markieren"),
    ("Show host note", "Host-Notiz einblenden"),
    ("Suggest command", "Befehl vorschlagen"),
    ("Run after asking", "Nach Rückfrage ausführen"),
    ("Call plugin", "Plugin aufrufen"),
    // Problems of a rule
    ("The rule has no name.", "Die Regel hat keinen Namen."),
    (
        "The name is too long (at most 60 characters).",
        "Der Name ist zu lang (höchstens 60 Zeichen).",
    ),
    (
        "The name contains control or invisible characters.",
        "Der Name enthält Steuer- oder unsichtbare Zeichen.",
    ),
    (
        "Another rule has the same name.",
        "Eine andere Regel hat denselben Namen.",
    ),
    (
        "“{key}” has a value of the wrong kind.",
        "„{key}“ hat einen Wert der falschen Art.",
    ),
    ("Unknown setting “{key}”.", "Unbekannte Einstellung „{key}“."),
    ("“{key}” is set twice.", "„{key}“ ist doppelt gesetzt."),
    (
        "The origin of the rule is not valid.",
        "Die Herkunft der Regel ist ungültig.",
    ),
    (
        "Unknown trigger “{value}” (output, command_end, connection or channel).",
        "Unbekannter Auslöser „{value}“ (output, command_end, connection oder channel).",
    ),
    ("The trigger needs a pattern.", "Der Auslöser braucht ein Muster."),
    (
        "The pattern is too long (at most 512 characters).",
        "Das Muster ist zu lang (höchstens 512 Zeichen).",
    ),
    (
        "Only the output and channel triggers have a pattern.",
        "Nur die Auslöser Ausgabe und Kanal haben ein Muster.",
    ),
    (
        "The regular expression is not valid: {error}",
        "Der reguläre Ausdruck ist ungültig: {error}",
    ),
    (
        "The regular expression is too complex.",
        "Der reguläre Ausdruck ist zu komplex.",
    ),
    (
        "The exit code condition is not valid (examples: 0, !=0, 1-5).",
        "Die Bedingung für den Exit-Code ist ungültig (Beispiele: 0, !=0, 1-5).",
    ),
    (
        "An exit code condition only works with the output and command end triggers.",
        "Eine Exit-Code-Bedingung gibt es nur bei den Auslösern Ausgabe und Befehlsende.",
    ),
    (
        "The command pattern is too long or contains control characters.",
        "Das Befehlsmuster ist zu lang oder enthält Steuerzeichen.",
    ),
    (
        "A command pattern only works with the output and command end triggers.",
        "Ein Befehlsmuster gibt es nur bei den Auslösern Ausgabe und Befehlsende.",
    ),
    (
        "Choose when the rule fires: opened, closed or failed.",
        "Wähle, wann die Regel auslöst: geöffnet, getrennt oder fehlgeschlagen.",
    ),
    (
        "Only the connection trigger has an event.",
        "Nur der Auslöser Verbindung hat ein Ereignis.",
    ),
    (
        "Write the channel as plugin.channel.",
        "Schreibe den Kanal als plugin.kanal.",
    ),
    (
        "Only the channel trigger has a channel.",
        "Nur der Auslöser Kanal hat einen Kanal.",
    ),
    (
        "Unknown pane kind “{value}” (all, local or ssh).",
        "Unbekannte Pane-Art „{value}“ (all, local oder ssh).",
    ),
    (
        "A connection is always an ssh pane.",
        "Eine Verbindung ist immer ein ssh-Pane.",
    ),
    (
        "A channel trigger has no pane, so it has no scope.",
        "Ein Kanal-Auslöser hat kein Pane und daher keinen Geltungsbereich.",
    ),
    (
        "Unknown action “{value}” (notice, mark, host_note, suggest, run or plugin).",
        "Unbekannte Aktion „{value}“ (notice, mark, host_note, suggest, run oder plugin).",
    ),
    ("The notice needs a text.", "Der Hinweis braucht einen Text."),
    (
        "The notice is too long (at most 200 characters).",
        "Der Hinweis ist zu lang (höchstens 200 Zeichen).",
    ),
    (
        "The notice must not contain control characters.",
        "Der Hinweis darf keine Steuerzeichen enthalten.",
    ),
    (
        "Mark what? Choose block, pane or tab.",
        "Was markieren? Wähle Block, Pane oder Tab.",
    ),
    (
        "Only the output and command end triggers have a block to mark.",
        "Nur die Auslöser Ausgabe und Befehlsende haben einen Block zum Markieren.",
    ),
    (
        "A channel trigger has no pane: use a notice or a plugin.",
        "Ein Kanal-Auslöser hat kein Pane: Nimm einen Hinweis oder ein Plugin.",
    ),
    (
        "The action needs a command or a snippet.",
        "Die Aktion braucht einen Befehl oder ein Snippet.",
    ),
    (
        "Give a command or a snippet, not both.",
        "Gib einen Befehl oder ein Snippet an, nicht beides.",
    ),
    (
        "Run takes a command, not a snippet.",
        "Ausführen nimmt einen Befehl, kein Snippet.",
    ),
    ("The snippet name is not valid.", "Der Snippet-Name ist ungültig."),
    (
        "The command must be one line.",
        "Der Befehl muss eine einzige Zeile sein.",
    ),
    (
        "The command must not contain control characters.",
        "Der Befehl darf keine Steuerzeichen enthalten.",
    ),
    (
        "The command is too long (at most 1024 bytes).",
        "Der Befehl ist zu lang (höchstens 1024 Bytes).",
    ),
    (
        "The command has a quote that is not closed.",
        "Der Befehl hat ein Anführungszeichen, das nicht geschlossen ist.",
    ),
    (
        "Unknown placeholder {{{name}}}: use host, user, exit, match or a group of the pattern.",
        "Unbekannter Platzhalter {{{name}}}: Nimm host, user, exit, match oder eine Gruppe des Musters.",
    ),
    (
        "The placeholder {{{name}}} must stand outside quotes: Patina quotes its value itself.",
        "Der Platzhalter {{{name}}} muss außerhalb von Anführungszeichen stehen: Patina maskiert seinen Wert selbst.",
    ),
    (
        "The placeholder {{{name}}} must not stand in arithmetic, [[ ]], ${ }, a subscript, after case, among the arguments of let, declare, read, unset and the like or in the value of PS1, PROMPT_COMMAND and the like: the shell would evaluate its value.",
        "Der Platzhalter {{{name}}} darf nicht in Arithmetik, [[ ]], ${ }, einem Index, nach case, unter den Argumenten von let, declare, read, unset und ähnlichen oder im Wert von PS1, PROMPT_COMMAND und ähnlichen stehen: Die Shell würde seinen Wert auswerten.",
    ),
    (
        "The placeholder {{{name}}} must not come after $( ), backticks or ${ } inside double quotes: Patina cannot tell how the shell reads it there.",
        "Der Platzhalter {{{name}}} darf nicht nach $( ), Backticks oder ${ } in doppelten Anführungszeichen stehen: Patina kann nicht erkennen, wie die Shell ihn dort liest.",
    ),
    (
        "Placeholders only work in the commands of suggest and run.",
        "Platzhalter gibt es nur in den Befehlen von Vorschlagen und Ausführen.",
    ),
    (
        "The group name “{name}” is reserved (host, user, exit, match, g1 to g9).",
        "Der Gruppenname „{name}“ ist reserviert (host, user, exit, match, g1 bis g9).",
    ),
    ("The plugin name is not valid.", "Der Plugin-Name ist ungültig."),
    (
        "Only the run action can run without asking.",
        "Nur die Aktion Ausführen kann ohne Rückfrage laufen.",
    ),
    (
        "A command with placeholders never runs without asking.",
        "Ein Befehl mit Platzhaltern läuft nie ohne Rückfrage.",
    ),
    (
        "A rule that runs without asking needs a cooldown of at least 30 seconds.",
        "Eine Regel, die ohne Rückfrage ausführt, braucht eine Abklingzeit von mindestens 30 Sekunden.",
    ),
    (
        "The cooldown must be between 1 and 86400 seconds.",
        "Die Abklingzeit muss zwischen 1 und 86400 Sekunden liegen.",
    ),
    (
        "An allowed command must be one line without placeholders (at most 1024 bytes).",
        "Ein freigegebener Befehl muss eine Zeile ohne Platzhalter sein (höchstens 1024 Bytes).",
    ),
    // The rules file
    (
        "The rules file has lines that were not understood; they are ignored ({count}).",
        "Die Regeldatei hat Zeilen, die nicht verstanden wurden; sie werden ignoriert ({count}).",
    ),
    (
        "The rules file has unknown sections or settings; they are ignored ({count}).",
        "Die Regeldatei hat unbekannte Abschnitte oder Einstellungen; sie werden ignoriert ({count}).",
    ),
    (
        "Rules ignored because of problems in the rules file: {count} ({reasons}).",
        "Wegen Problemen in der Regeldatei ignorierte Regeln: {count} ({reasons}).",
    ),
    (
        "There are more than {count} rules; the rest is ignored.",
        "Es gibt mehr als {count} Regeln; der Rest wird ignoriert.",
    ),
    (
        "{count} more rules are switched off because of problems.",
        "{count} weitere Regeln sind wegen Problemen ausgeschaltet.",
    ),
    (
        "Rule “{name}” is switched off: {problem}",
        "Regel „{name}“ ist ausgeschaltet: {problem}",
    ),
    (
        "The rules file could not be read: {error}",
        "Die Regeldatei konnte nicht gelesen werden: {error}",
    ),
    (
        "The rules file is too large and was ignored.",
        "Die Regeldatei ist zu groß und wurde ignoriert.",
    ),
    (
        "The rules file is not valid UTF-8 text and was ignored.",
        "Die Regeldatei ist kein gültiger UTF-8-Text und wurde ignoriert.",
    ),
    (
        "The rules file could not be understood; the rules stay as they are.",
        "Die Regeldatei konnte nicht verstanden werden; die Regeln bleiben, wie sie sind.",
    ),
    (
        "The rules file is full: 1 rule was not saved.",
        "Die Regeldatei ist voll: 1 Regel wurde nicht gespeichert.",
    ),
    (
        "The rules file is full: {count} rules were not saved.",
        "Die Regeldatei ist voll: {count} Regeln wurden nicht gespeichert.",
    ),
    (
        "The rules file was changed on disk and has been reloaded. Please repeat your change.",
        "Die Regeldatei wurde auf der Festplatte geändert und neu geladen. Bitte wiederhole deine Änderung.",
    ),
    (
        "The rules file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Regeldatei hatte Inhalt, den Patina nicht behalten konnte; die vorherige Fassung wurde als {path} gesichert.",
    ),
    ("Rules could not be saved: {error}", "Regeln konnten nicht gespeichert werden: {error}"),
    (
        "Rules were not saved: the rules file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away.",
        "Regeln wurden nicht gespeichert: Die Regeldatei hat Inhalt, den Patina nicht behalten kann, und {path} enthält schon eine frühere Sicherung. Korrigiere die Datei oder verschiebe die Sicherung.",
    ),
    // Export and import
    (
        "{count} rules name hosts or groups of lists marked “Only on this device” and are left out.",
        "{count} Regeln nennen Hosts oder Gruppen von Listen mit „Nur auf diesem Gerät“ und werden weggelassen.",
    ),
    (
        "1 rule names hosts or groups of lists marked “Only on this device” and is left out.",
        "1 Regel nennt Hosts oder Gruppen von Listen mit „Nur auf diesem Gerät“ und wird weggelassen.",
    ),
    (
        "{count} rules do not fit and are left out.",
        "{count} Regeln passen nicht mehr hinein und werden weggelassen.",
    ),
    (
        "1 rule does not fit and is left out.",
        "1 Regel passt nicht mehr hinein und wird weggelassen.",
    ),
    (
        "Imported rules may run commands without asking only when automatic is switched on on this device.",
        "Importierte Regeln dürfen Befehle nur dann ohne Rückfrage ausführen, wenn die Automatik auf diesem Gerät eingeschaltet ist.",
    ),
    ("Allowed command: {command}", "Freigegebener Befehl: {command}"),
    (
        "The import switched automatic rules off.",
        "Der Import hat die Automatik für Regeln ausgeschaltet.",
    ),
    // What rules do
    ("Rule “{rule}”: {text}", "Regel „{rule}“: {text}"),
    ("Note for {host}: {note}", "Notiz zu {host}: {note}"),
    (
        "Rule “{rule}” has a suggestion, but the command line is busy.",
        "Regel „{rule}“ hat einen Vorschlag, aber die Befehlszeile ist nicht leer.",
    ),
    (
        "Rule “{rule}” built no command: {reason}",
        "Regel „{rule}“ hat keinen Befehl gebildet: {reason}",
    ),
    (
        "Rule “{rule}”: the snippet “{snippet}” was not found.",
        "Regel „{rule}“: Das Snippet „{snippet}“ wurde nicht gefunden.",
    ),
    (
        "Rule “{rule}” put a command into {pane}.",
        "Regel „{rule}“ hat einen Befehl in {pane} eingefügt.",
    ),
    (
        "The pane is no longer waiting for a command; nothing was sent.",
        "Das Pane wartet nicht mehr auf einen Befehl; es wurde nichts gesendet.",
    ),
    (
        "Rule “{rule}” wants to run this command:",
        "Regel „{rule}“ möchte diesen Befehl ausführen:",
    ),
    ("Pane: {pane}", "Pane: {pane}"),
    ("Host: {host}", "Host: {host}"),
    (
        "Highlighted parts come from the output; Patina quotes them for the shell.",
        "Hervorgehobene Teile stammen aus der Ausgabe; Patina setzt sie für die Shell in Anführungszeichen.",
    ),
    (
        "Control characters were removed from a value, or it was shortened.",
        "Aus einem Wert wurden Steuerzeichen entfernt, oder er wurde gekürzt.",
    ),
    (
        "A value contains !, which csh reads differently.",
        "Ein Wert enthält !, was csh anders liest.",
    ),
    ("This pane is a live host.", "Dieses Pane ist ein Live-Host."),
    (
        "Only this pane gets the command, never a broadcast.",
        "Nur dieses Pane bekommt den Befehl, nie ein Broadcast.",
    ),
    ("Receive events of your rules", "Ereignisse deiner Regeln empfangen"),
    // Automatic
    ("Automatic is switched off.", "Die Automatik ist ausgeschaltet."),
    ("Automatic is paused.", "Die Automatik ist pausiert."),
    (
        "The system policy does not allow automatic runs.",
        "Die Systemrichtlinie erlaubt keine automatischen Ausführungen.",
    ),
    (
        "This rule does not run commands without asking.",
        "Diese Regel führt Befehle nicht ohne Rückfrage aus.",
    ),
    (
        "The command has values from the output.",
        "Der Befehl enthält Werte aus der Ausgabe.",
    ),
    (
        "The command is not on the allow list.",
        "Der Befehl steht nicht in der Freigabeliste.",
    ),
    ("The pane is a live host.", "Das Pane ist ein Live-Host."),
    (
        "The pane is part of a broadcast.",
        "Das Pane ist Teil eines Broadcasts.",
    ),
    (
        "The command was caused by another rule's run.",
        "Der Befehl wurde durch die Ausführung einer anderen Regel ausgelöst.",
    ),
    (
        "Too many automatic runs in a short time.",
        "Zu viele automatische Ausführungen in kurzer Zeit.",
    ),
    (
        "Not run automatically: {why}",
        "Nicht automatisch ausgeführt: {why}",
    ),
    ("Automatic active", "Automatik aktiv"),
    ("Automatic paused", "Automatik pausiert"),
    (
        "Click to pause automatic rules ({key})",
        "Klicken, um die Automatik zu pausieren ({key})",
    ),
    (
        "Click to resume automatic rules ({key})",
        "Klicken, um die Automatik fortzusetzen ({key})",
    ),
    ("Automatic paused.", "Automatik pausiert."),
    ("Automatic resumed.", "Automatik fortgesetzt."),
    (
        "Automatic was paused: more than 20 automatic runs in 10 minutes.",
        "Die Automatik wurde pausiert: mehr als 20 automatische Ausführungen in 10 Minuten.",
    ),
    (
        "Rule “{rule}” ran “{command}” in {pane}.",
        "Regel „{rule}“ hat „{command}“ in {pane} ausgeführt.",
    ),
    (
        "Pause or resume automatic rules",
        "Automatik pausieren oder fortsetzen",
    ),
    // The question of a rule: Run takes no keyboard focus
    (
        "Click Run or press Ctrl+Enter to run.",
        "Zum Ausführen auf „Ausführen“ klicken oder Strg+Enter drücken.",
    ),
    // A value fish could read differently, or one a command would take as an option
    (
        "Rule “{rule}”: a value holds a backslash or a single quote, or starts with a dash, so no command was built.",
        "Regel „{rule}“: Ein Wert enthält einen Backslash oder ein einfaches Anführungszeichen oder beginnt mit einem Bindestrich, darum wurde kein Befehl gebaut.",
    ),
    (
        "The pattern took too long on this output and was stopped.",
        "Das Muster hat für diese Ausgabe zu lange gebraucht und wurde abgebrochen.",
    ),
    (
        "A value holds a backslash or a single quote, or starts with a dash: no command would be built.",
        "Ein Wert enthält einen Backslash oder ein einfaches Anführungszeichen oder beginnt mit einem Bindestrich: Es würde kein Befehl gebaut.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_rule_files_are_translated() {
        for source in [
            include_str!("../rules/check.rs"),
            include_str!("../rules/file.rs"),
            include_str!("../rules/pattern.rs"),
            include_str!("../rules/template.rs"),
            include_str!("../rules/engine.rs"),
            include_str!("../rules/runtime.rs"),
            include_str!("../rules/ask.rs"),
            include_str!("../rules/gate.rs"),
            include_str!("../rules_app.rs"),
        ] {
            crate::i18n::tests::assert_translated(source);
        }
    }
}
