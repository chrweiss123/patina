// SPDX-License-Identifier: GPL-3.0-or-later
//! Parsers of short texts: the pasted host list ("Open hosts"), the ssh/tsh command line a
//! pane runs, the OSC 8 link guard with its URL helpers, shortcuts (chords), the
//! `user@host` of shell prompts and the text tools of the extras (clickable host names,
//! cleaned up pastes, Markdown fences).

use std::collections::BTreeMap;

use crate::cleantext;
use crate::copyfmt;
use crate::hostcopy;
use crate::hostedit;
use crate::hostlinks;
use crate::hosts::{self, Connect, Host, SourceId};
use crate::hyperlinks::{self, Verdict};
use crate::instance;
use crate::keymap::{Action, Chord, Keymap};
use crate::links;
use crate::urlhost;
use crate::userhost;

/// `text` as UTF-8, or `None` (the program never reads anything else from these places).
fn utf8(data: &[u8]) -> Option<&str> {
    std::str::from_utf8(data).ok()
}

// ---------------------------------------------------------------------------
// Hosts from pasted text and from a command line
// ---------------------------------------------------------------------------

/// A host Patina would connect to: valid, and it can never be read as an option of ssh.
fn check_host(host: &str, user: Option<&str>) {
    assert!(
        hosts::validate_host(host),
        "invalid host accepted: {host:?}"
    );
    assert!(!host.starts_with('-'), "host reads as an option: {host:?}");
    if let Some(user) = user {
        assert!(
            hosts::validate_user(user),
            "invalid user accepted: {user:?}"
        );
        assert!(!user.starts_with('-'), "user reads as an option: {user:?}");
    }
    for connect in [Connect::Ssh, Connect::Tsh] {
        let entry = Host {
            name: host.to_owned(),
            user: user.map(str::to_owned),
            source: SourceId::List("fuzz".to_owned()),
            connect,
        };
        let (program, args) = hosts::command(&entry, None).expect("a valid host gives a command");
        assert!(program == "ssh" || program == "tsh");
        // The host is the last argument, right after `--`.
        let end = args.len();
        assert!(
            end >= 2 && args[end - 2] == "--",
            "no `--` before the host: {args:?}"
        );
    }
}

/// The host list of the "Open hosts" dialog (`hosts::parse_list`), and the same text as the
/// command line of a pane (`hosts::ssh_endpoint`, used to offer "reconnect").
pub fn host_list(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let parsed = hosts::parse_list(text);
    let mut seen = std::collections::HashSet::new();
    for host in &parsed.valid {
        check_host(&host.host, host.user.as_deref());
        assert!(
            seen.insert((hosts::host_key(&host.host), host.user.clone())),
            "duplicate host kept: {host:?}"
        );
    }

    // "Copy host names": only valid names reach the clipboard, each once, and the text ends
    // without a line break.
    let copied = hostcopy::unique_hosts(text.split(['\n', ' ', ',']));
    let mut keys = std::collections::HashSet::new();
    for name in &copied {
        assert!(hosts::validate_host(name), "invalid name copied: {name:?}");
        assert!(keys.insert(hosts::host_key(name)), "copied twice: {name:?}");
    }
    assert!(!hostcopy::clipboard_text(&copied).ends_with('\n'));

    // Find and replace in the dialog: the first line is `find<TAB>with<TAB>flag` (`1` = only
    // at the end), the rest is the list.
    if let Some((first, list_text)) = text.split_once('\n') {
        let mut fields = first.split('\t');
        let replace = hostedit::Replace {
            find: hostedit::cut_field(fields.next().unwrap_or("").to_owned()),
            with: hostedit::cut_field(fields.next().unwrap_or("").to_owned()),
            at_end: fields.next() == Some("1"),
        };
        check_replace(&hosts::parse_list(list_text), &replace);
    }

    // A command line: arguments split at NUL (as in /proc/<pid>/cmdline) or else at white space.
    let argv: Vec<String> = if text.contains('\0') {
        text.split('\0').map(str::to_owned).collect()
    } else {
        text.split_whitespace().map(str::to_owned).collect()
    };
    if let Some((host, user, port)) = hosts::ssh_endpoint(&argv) {
        check_host(&host, user.as_deref());
        assert_ne!(port, Some(0), "port 0 accepted: {argv:?}");
    }
    // `host:port` splits into a host that passes on its own and a port of 1 to 65535.
    if let Some((rest, port)) = hosts::split_port(text.trim()) {
        assert_ne!(port, Some(0), "{text:?}");
        assert!(rest.len() <= text.len());
    }
}

/// The command line of a typed ssh connection (`hosts::ssh_connection`), the way "Open SSH pane"
/// takes it over: a host and user that pass the checks of every host, jump hops and an
/// identity path that pass theirs, and an argument vector made of nothing but `-p`, `-l`, `-J`,
/// `-i` and their values in front of `-- host` (the identity file itself needs a real file, so
/// the vector is built without it here).
pub fn ssh_options(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let argv: Vec<String> = if text.contains('\0') {
        text.split('\0').map(str::to_owned).collect()
    } else {
        text.split_whitespace().map(str::to_owned).collect()
    };
    let Some(typed) = hosts::ssh_connection(&argv) else {
        return;
    };
    check_host(&typed.host, typed.user.as_deref());
    assert!(typed.extras.jump.len() <= hosts::launch::MAX_JUMPS);
    for hop in &typed.extras.jump {
        assert!(hosts::SshExtras::valid_hop(hop), "{hop:?}");
        assert!(
            !hop.starts_with('-') && !hop.contains([',', ' ']),
            "{hop:?}"
        );
    }
    if let Some(path) = &typed.extras.identity {
        assert!(path.starts_with('/'), "{path:?}");
        assert!(!path.chars().any(char::is_control), "{path:?}");
    }
    assert!(typed.port != Some(0), "{argv:?}");
    let entry = Host {
        name: typed.host.clone(),
        user: typed.user.clone(),
        source: SourceId::History,
        connect: Connect::Ssh,
    };
    let extras = hosts::SshExtras {
        jump: typed.extras.jump.clone(),
        identity: None,
    };
    let (program, args) = hosts::command_with(&entry, None, &extras).expect("valid input builds");
    assert_eq!(program, "ssh");
    let end = args.len();
    // IPv6 addresses are passed without their brackets.
    let bare = typed
        .host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(&typed.host);
    assert!(end >= 2 && args[end - 2] == "--" && args[end - 1] == bare);
    for pair in args[..end - 2].chunks(2) {
        assert!(
            matches!(pair, [flag, _] if ["-p", "-l", "-J", "-i"].contains(&flag.as_str())),
            "{args:?}"
        );
    }
    assert!(args.iter().filter(|arg| *arg == "-J").count() <= 1);
}

/// Find and replace promises: valid results only where marked so, bounded results, and an
/// applied replacement keeps the invalid entries and adds no host.
fn check_replace(list: &hosts::ParsedList, replace: &hostedit::Replace) {
    let preview = hostedit::preview(list, replace);
    for change in &preview.changes {
        assert_eq!(
            change.valid,
            hosts::validate_host(&change.after),
            "{change:?}"
        );
        assert!(
            change.after.len() <= 254,
            "a result grew without bound: {change:?}"
        );
        assert!(change.index < list.valid.len());
    }
    assert_eq!(
        preview.invalid,
        preview
            .changes
            .iter()
            .filter(|change| !change.valid)
            .count()
    );
    if !preview.can_apply() {
        return;
    }
    let again = hosts::parse_list(&hostedit::rewritten(list, replace));
    assert_eq!(again.invalid, list.invalid, "invalid entries changed");
    assert!(again.valid.len() <= list.valid.len(), "hosts were added");
    let mut seen = std::collections::HashSet::new();
    for host in &again.valid {
        check_host(&host.host, host.user.as_deref());
        assert!(seen.insert((hosts::host_key(&host.host), host.user.clone())));
    }
}

// ---------------------------------------------------------------------------
// Links (OSC 8 guard)
// ---------------------------------------------------------------------------

fn is_web(uri: &str) -> bool {
    let lower = uri.get(..8).unwrap_or(uri).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://")
}

fn is_never(uri: &str) -> bool {
    let lower = uri.get(..11).unwrap_or(uri).to_ascii_lowercase();
    ["javascript:", "data:", "vbscript:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

/// The guard's promises for a link whose cells show `text` and whose target is `uri`.
pub(crate) fn check_link(text: &str, uri: &str) {
    let verdict = hyperlinks::decide(text, uri);
    let accepted = hyperlinks::accept(uri);
    if verdict != Verdict::Ignore || accepted {
        assert!(!is_never(uri), "a forbidden scheme is usable: {uri:?}");
        let kind = links::classify(uri);
        assert!(
            kind.is_ok(),
            "a target that fails the link check is usable: {uri:?}"
        );
        if matches!(kind, Ok(links::Kind::File | links::Kind::Other)) {
            assert!(
                verdict != Verdict::Open,
                "a file or other-scheme target opens without asking: {uri:?}"
            );
        }
        if kind == Ok(links::Kind::Mail) {
            let addresses = uri["mailto:".len()..].split('?').next().unwrap_or("");
            assert!(
                !addresses.contains('%'),
                "an escaped mail address is usable: {uri:?}"
            );
        }
        if kind == Ok(links::Kind::File) {
            // What is checked is what every opener opens: no raw query or fragment.
            let path = &uri["file://".len()..];
            assert!(
                !path.contains(['?', '#']),
                "a file link with a raw ? or # is usable: {uri:?}"
            );
            // What the check at the click (by name) refuses, the check after the answer
            // refuses as well (without looking at the file system then).
            if !links::file_type_may_open(uri) {
                assert!(!links::file_may_open(uri), "{uri:?}");
            }
        }
        if kind == Ok(links::Kind::Other) {
            let rest = uri.split_once(':').map_or("", |(_, rest)| rest);
            let body = rest.strip_prefix("//").unwrap_or(rest);
            assert!(
                !body.starts_with('-') && !body.to_ascii_lowercase().starts_with("%2d"),
                "an option-like other-scheme target is usable: {uri:?}"
            );
        }
        assert!(
            uri.len() <= hyperlinks::MAX_URI_BYTES,
            "an oversized target is usable"
        );
        assert!(
            !uri.chars().any(|c| c.is_control() || c.is_whitespace()),
            "control or white space in a usable target: {uri:?}"
        );
    }
    if links::validate_link(uri).is_ok() {
        assert!(
            is_web(uri),
            "the web link check let a non-web URL through: {uri:?}"
        );
        // What the opener gets is still a valid link to the same host.
        let escaped = links::for_opener(uri);
        assert!(
            links::validate_escaped(&escaped).is_ok(),
            "the escaped link is refused: {uri:?} -> {escaped:?}"
        );
        assert_eq!(
            urlhost::comparable_host(urlhost::split(&escaped).host),
            urlhost::comparable_host(urlhost::split(uri).host),
            "escaping changed the host: {uri:?} -> {escaped:?}"
        );
    }
    let host = urlhost::split(uri).host;
    if verdict == Verdict::Open && links::classify(uri) == Ok(links::Kind::Mail) {
        // A mail link opened without asking: no internationalised domain, every host the
        // text claims (e-mail addresses included) is one of the domains, and if the text
        // claims any, every domain is claimed.
        let addresses = uri["mailto:".len()..].split('?').next().unwrap_or("");
        let domains: Vec<String> = addresses
            .split(',')
            .map(|address| {
                let domain = address.rsplit_once('@').expect("an address").1;
                assert!(
                    !urlhost::is_idn(domain),
                    "internationalised mail domain opened without asking: {uri:?}"
                );
                urlhost::comparable_host(domain).expect("an opened domain")
            })
            .collect();
        let claimed = hyperlinks::claimed_hosts(text);
        for host in &claimed {
            assert!(
                domains.contains(host),
                "the text shows another mail domain than the target: {text:?} -> {uri:?}"
            );
        }
        if !claimed.is_empty() {
            for domain in &domains {
                assert!(
                    claimed.contains(domain),
                    "a recipient the text does not show opened without asking: {text:?} -> {uri:?}"
                );
            }
        }
    } else if verdict == Verdict::Open {
        // Opened without asking: no user information, no internationalised host, and
        // every host the text claims is the target's.
        assert!(
            urlhost::split(uri).userinfo.is_empty(),
            "user information opened without asking: {uri:?}"
        );
        assert!(
            !urlhost::is_idn(host),
            "internationalised host opened without asking: {uri:?}"
        );
        let target = urlhost::comparable_host(host).expect("an opened target has a host");
        for claimed in hyperlinks::claimed_hosts(text) {
            assert_eq!(
                claimed, target,
                "the text shows another host than the target: {text:?} -> {uri:?}"
            );
        }
    }

    // What the hover pill and the question show is printable; shortening keeps its limit.
    if links::classify(uri) == Ok(links::Kind::Mail) {
        // Mail domains are shown in their ASCII form, as web hosts are.
        let shown = hyperlinks::target_shown(uri);
        let shown_addresses = shown["mailto:".len()..].split('?').next().unwrap_or("");
        assert!(
            shown_addresses.is_ascii(),
            "a mail domain is shown in Unicode: {uri:?} -> {shown:?}"
        );
    }
    for shown in [
        hyperlinks::pill_text(uri, 60),
        hyperlinks::target_shown(uri),
        urlhost::printable(text),
        urlhost::printable(uri),
    ] {
        assert!(
            !shown.chars().any(char::is_control),
            "control character shown: {shown:?}"
        );
    }
    for max in [0, 1, 3, 10, 40] {
        assert!(
            urlhost::truncate_middle(text, max).chars().count() <= max.max(3),
            "truncate_middle too long"
        );
    }
    let _ = urlhost::ascii_host(host);
    let _ = urlhost::host_of(uri);
}

/// Input: the target up to the first line break, then the visible text of the link.
/// Also runs the plain-URL finder over the text.
pub fn link_guard(data: &[u8]) {
    let Some(input) = utf8(data) else {
        return;
    };
    let (uri, text) = input.split_once('\n').unwrap_or((input, ""));
    check_link(text, uri);
    check_link(uri, uri);

    let chars: Vec<char> = text.chars().collect();
    let mut last_end = 0;
    for range in links::find_url_ranges(&chars) {
        assert!(
            range.start >= last_end && range.start < range.end && range.end <= chars.len(),
            "bad URL range {range:?}"
        );
        last_end = range.end;
        let url: String = chars[range].iter().collect();
        check_link(&url, &url);
    }
}

// ---------------------------------------------------------------------------
// Text tools of the extras
// ---------------------------------------------------------------------------

/// Input: any text, as a line of terminal output and as pasted text. Host names found in it
/// are valid for ssh, ordered, in bounds and never inside a URL; cleaning up a paste is done
/// after one round; a Markdown fence is longer than every backtick run inside.
pub fn text_tools(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let chars: Vec<char> = text.chars().collect();
    let urls = links::find_url_ranges(&chars);
    let mut last_end = 0;
    for hit in hostlinks::find_hosts(&chars) {
        let range = hit.range.clone();
        assert!(
            range.start >= last_end && range.start < range.end && range.end <= chars.len(),
            "bad host range {range:?}"
        );
        last_end = range.end;
        assert!(
            !urls
                .iter()
                .any(|url| url.start < range.end && range.start < url.end),
            "host {:?} inside a URL",
            hit.target
        );
        let (user, host) = match hit.target.rsplit_once('@') {
            Some((user, host)) => (Some(user), host),
            None => (None, hit.target.as_str()),
        };
        assert!(hosts::validate_host(host), "invalid host {:?}", hit.target);
        assert!(
            user.is_none_or(hosts::validate_user),
            "invalid user {:?}",
            hit.target
        );
        // The target is made of the characters it covers (IPv6 without its brackets).
        let covered: String = chars[range].iter().collect();
        assert!(
            covered.contains(host),
            "{:?} not in {covered:?}",
            hit.target
        );
    }

    let (clean, _) = cleantext::clean_paste(text);
    let (again, replaced) = cleantext::clean_paste(&clean);
    assert_eq!(replaced, 0, "cleaning twice changed {clean:?}");
    assert_eq!(again, clean);

    let fence = copyfmt::fence_for(text);
    assert!(fence.len() >= 3 && fence.bytes().all(|b| b == b'`'));
    assert!(
        !text.contains(fence.as_str()),
        "fence {fence} inside the text"
    );
    let block = copyfmt::markdown_block(text, "");
    assert!(block.starts_with(fence.as_str()) && block.ends_with(fence.as_str()));
}

// ---------------------------------------------------------------------------
// Shortcuts
// ---------------------------------------------------------------------------

/// Input: one chord per line, `action=chord` or a bare chord. Every chord is parsed (and
/// must read back from what Patina writes), and the lines with an action are the `[keys]`
/// table of the config, from which a keymap is built.
pub fn chord(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    let mut overrides = BTreeMap::new();
    for line in text.lines() {
        let (action, chord_text) = match line.split_once('=') {
            Some((action, chord)) => (Some(action), chord),
            None => (None, line),
        };
        if let Ok(chord) = Chord::parse(chord_text) {
            let written = chord.to_config_string();
            assert_eq!(
                Chord::parse(&written),
                Ok(chord),
                "{written:?} does not read back"
            );
            let _ = crate::keymap::chord_label(&chord);
            let _ = chord.to_string();
            let _ = chord.check_assignable();
        }
        if let Some(action) = action {
            overrides.insert(action.to_owned(), chord_text.to_owned());
        }
    }

    let (keymap, first_notices) = Keymap::from_overrides(&overrides);
    // Two actions share a chord only when a line of the user took it over from the default of
    // the other (legal, said in a notice, the user's wins); two defaults never share one, and
    // actions without a chord (unbound, `action=`) never clash.
    for (i, first) in Action::ALL.iter().enumerate() {
        let Some(chord) = keymap.chord(*first) else {
            continue;
        };
        for second in &Action::ALL[i + 1..] {
            if Some(chord) == keymap.chord(*second) {
                assert!(
                    !(keymap.is_default_id(first.id()) && keymap.is_default_id(second.id())),
                    "{first:?} and {second:?} share a chord without a line of the user"
                );
            }
        }
    }
    // What Patina writes back into the config gives the same keymap.
    let (again, notices) = Keymap::from_overrides(&keymap.overrides());
    assert_eq!(again, keymap, "the written shortcuts do not read back");
    // A line that takes a chord over from a default of another command is said ("wins") each
    // time it is read: the same notice again is right, a new problem is not.
    assert!(
        notices.iter().all(|n| first_notices.contains(n)),
        "the written shortcuts give new notices: {notices:?} (first read: {first_notices:?})"
    );
}

// ---------------------------------------------------------------------------
// The user@host of prompts
// ---------------------------------------------------------------------------

/// Input: one line per text left of a cursor (or row of a marked prompt). Whatever is found
/// is exactly `user@host` at the reported place, with names Patina would accept as a host and
/// a user, and a plain, bounded label; the strict form only matches a line that ends with a
/// prompt character (and at most one space).
pub fn prompt(data: &[u8]) {
    let Some(text) = utf8(data) else {
        return;
    };
    for line in text.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        let strict = userhost::parse_prompt(&chars);
        if let Some(found) = &strict {
            let end = line.strip_suffix(' ').unwrap_or(line);
            assert!(
                end.ends_with(['$', '#', '%', '>']),
                "a prompt that does not end at the cursor: {line:?}"
            );
            assert!(
                !chars[found.end..].contains(&'@'),
                "a second name after the prompt's: {line:?}"
            );
        }
        for found in [strict, userhost::parse_marked(&chars)]
            .into_iter()
            .flatten()
        {
            assert!(
                found.start < found.end && found.end <= chars.len(),
                "bad span in {line:?}"
            );
            let shown: String = chars[found.start..found.end].iter().collect();
            let identity = &found.identity;
            assert_eq!(
                shown,
                format!("{}@{}", identity.user, identity.host),
                "the span is not the name: {line:?}"
            );
            assert!(
                hosts::validate_user(&identity.user) && hosts::validate_host(&identity.host),
                "invalid name accepted: {identity:?}"
            );
            assert!(identity.user.chars().count() <= userhost::MAX_USER_CHARS);
            assert!(identity.host.chars().count() <= userhost::MAX_HOST_CHARS);
            assert!(
                identity.root || identity.user != "root",
                "root not seen: {identity:?}"
            );
            let label = identity.label();
            assert!(
                label.chars().count() <= userhost::MAX_LABEL_CHARS
                    && !label.chars().any(crate::cleantext::is_hidden),
                "label not plain or too long: {label:?}"
            );
            let _ = userhost::tone(identity, "-live-, prod-*", false);
        }
    }
}

// ---------------------------------------------------------------------------
// Requests of later starts (single instance)
// ---------------------------------------------------------------------------

/// A request on the single-instance socket (`instance::parse_request`): what is accepted is one
/// of the two commands with an absolute folder and a plain token, and it reads back the same
/// after it is written again.
pub fn instance_request(data: &[u8]) {
    let Ok(request) = instance::parse_request(data) else {
        return;
    };
    if let Some(cwd) = &request.cwd {
        assert!(cwd.is_absolute(), "relative folder accepted: {cwd:?}");
    }
    if let Some(token) = &request.token {
        assert!(!token.chars().any(char::is_control), "{token:?}");
    }
    let again = instance::parse_request(&instance::encode(&request));
    assert_eq!(again, Ok(request), "the request does not read back");
}
