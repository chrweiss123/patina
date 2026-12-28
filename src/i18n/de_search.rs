// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the semantic search: panel, palette, settings, the AI gate's refusal).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Panel, palette, sidebar
    ("Semantic search", "Semantische Suche"),
    ("Semantic search…", "Semantische Suche …"),
    ("Delete search index…", "Suchindex löschen …"),
    ("Update search index", "Suchindex aktualisieren"),
    ("Enter search · Esc terminal", "Enter suchen · Esc Terminal"),
    ("Ask in plain words…", "In eigenen Worten fragen …"),
    ("Case file", "Fallakte"),
    ("Nothing found.", "Nichts gefunden."),
    ("Looking for new pieces…", "Neue Teile werden gesucht …"),
    ("Indexing… {done} of {total}", "Indizierung … {done} von {total}"),
    (
        "The index is up to date: 1 piece.",
        "Der Index ist aktuell: 1 Teil.",
    ),
    (
        "The index is up to date: {count} pieces.",
        "Der Index ist aktuell: {count} Teile.",
    ),
    (
        "The search index could not be saved: {reason}",
        "Der Suchindex konnte nicht gespeichert werden: {reason}",
    ),
    ("The search index is deleted.", "Der Suchindex ist gelöscht."),
    (
        "The search index could not be deleted: {reason}",
        "Der Suchindex konnte nicht gelöscht werden: {reason}",
    ),
    (
        "The index is empty: bring it up to date first.",
        "Der Index ist leer: zuerst aktualisieren.",
    ),
    (
        "The question's vector does not fit the index; bring the index up to date.",
        "Der Vektor der Frage passt nicht zum Index; den Index aktualisieren.",
    ),
    (
        "The semantic search is off. Switch it on in Settings → AI assistant.",
        "Die semantische Suche ist aus. In Einstellungen → KI-Assistent einschalten.",
    ),
    (
        "No approved Ollama server on this computer: add one in Settings → AI assistant.",
        "Kein freigegebener Ollama-Server auf diesem Computer: einen in Einstellungen → KI-Assistent hinzufügen.",
    ),
    (
        "Delete the search index? The sources stay; the index is built again when it is brought up to date.",
        "Suchindex löschen? Die Quellen bleiben; der Index wird beim Aktualisieren neu aufgebaut.",
    ),
    // The AI gate
    (
        "The semantic search only uses an Ollama server on this computer.",
        "Die semantische Suche nutzt nur einen Ollama-Server auf diesem Computer.",
    ),
    // Settings
    (
        "Search the input history, evidence logs and case files with questions in plain words. Embeddings only come from an Ollama server on this computer; the index holds vectors and pointers, no text.",
        "Eingabeverlauf, Nachweis-Protokolle und Fallakten mit Fragen in eigenen Worten durchsuchen. Embeddings kommen nur von einem Ollama-Server auf diesem Computer; der Index enthält Vektoren und Verweise, keinen Text.",
    ),
    ("Use the semantic search", "Semantische Suche verwenden"),
    ("Embeddings from", "Embeddings von"),
    ("Embedding model", "Embedding-Modell"),
    (
        "Embedding models the provider listed (List models above). Another model builds the index again.",
        "Embedding-Modelle aus der Liste des Anbieters (Modelle abrufen oben). Ein anderes Modell baut den Index neu auf.",
    ),
    ("Delete the search index?", "Suchindex löschen?"),
    ("Search index", "Suchindex"),
    (
        "Kept in the state folder (mode 600). The sources are not changed.",
        "Liegt im Zustandsordner (Modus 600). Die Quellen werden nicht verändert.",
    ),
];
