// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (time zones: the zone clocks of the performance meter and the hover of
//! timestamps in the output).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Performance meter
    ("Clock {zone}", "Uhr {zone}"),
    ("More time zones", "Weitere Zeitzonen"),
    (
        "A clock for each zone of the system's time zone database, separated by commas (up to 8). The second clock shows the other of UTC and local time.",
        "Eine Uhr je Zeitzone aus der Zeitzonen-Datenbank des Systems, durch Kommas getrennt (bis zu 8). Die zweite Uhr zeigt die jeweils andere von UTC und Ortszeit.",
    ),
    (
        "A zone is not in the time zone database (or more than 8); the last valid list stays.",
        "Eine Zeitzone fehlt in der Zeitzonen-Datenbank (oder es sind mehr als 8); die letzte gültige Liste bleibt.",
    ),
    // Timestamps in the output
    ("Timestamps in UTC and local time", "Zeitstempel in UTC und Ortszeit"),
    (
        "The pointer over a timestamp in the output (ISO 8601, syslog, web server logs, Unix time in seconds or milliseconds) shows it in UTC and in local time. A time without a zone is taken as local time and marked so.",
        "Der Mauszeiger über einem Zeitstempel in der Ausgabe (ISO 8601, syslog, Webserver-Logs, Unix-Zeit in Sekunden oder Millisekunden) zeigt ihn in UTC und in Ortszeit. Eine Zeit ohne Zeitzone gilt als Ortszeit und wird so gekennzeichnet.",
    ),
    ("{time} local ({offset})", "{time} Ortszeit ({offset})"),
    ("No zone given: local time assumed", "Ohne Zeitzone: Ortszeit angenommen"),
    ("Unix time", "Unix-Zeit"),
];
