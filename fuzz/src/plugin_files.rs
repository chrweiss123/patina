// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin files: the `.patina-plugin` archive (ustar subset) with the manifest inside it, and
//! `manifest.toml` on its own. Accepted input keeps every limit the program relies on. Also the
//! answers of plugins: what they ask Patina to do, and the requests Patina makes for them.

use std::collections::BTreeSet;

use crate::plugin::archive::{self, Archive};
use crate::plugin::manifest::{self, Manifest};
use crate::plugin::net::{self, HostEntry, RawRequest, SecretRef, TokenRule};
use crate::plugin::repo;
use crate::plugin::{valid_name, Right};

/// Headers a token may never go in (as the manifest's rules say).
const FORBIDDEN_SECRET_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "content-type",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "te",
    "trailer",
    "upgrade",
    "cookie",
    "proxy-authorization",
    "proxy-connection",
    "user-agent",
    "accept",
    "accept-encoding",
];

/// A one-line text of a manifest: not empty, no white space around it, no hidden characters,
/// at most `max` characters.
fn check_text(text: &str, max: usize) {
    assert!(!text.is_empty() && text.trim() == text, "{text:?}");
    assert!(
        !text.chars().any(crate::cleantext::is_hidden),
        "hidden: {text:?}"
    );
    assert!(text.chars().count() <= max, "{text:?}");
}

/// A plain GET request of the server `host`, with or without a token.
fn request_to(host: &HostEntry, secret: SecretRef) -> RawRequest {
    RawRequest {
        id: "check".into(),
        method: None,
        url: format!("https://{}/", host.id()),
        headers: Vec::new(),
        body: None,
        secret,
        timeout: None,
        connect_timeout: None,
    }
}

/// The settings fields of an accepted manifest: few, named like plugins, each once, with a
/// valid default; the token of a secret one goes in an allowed header, only to its servers.
fn check_settings(manifest: &Manifest) {
    use crate::plugin::settings;
    if manifest.api == 1 {
        assert!(manifest.settings.is_empty());
    }
    assert!(manifest.settings.len() <= settings::max_settings(manifest.api));
    assert!(
        manifest.api >= 4
            || manifest
                .settings
                .iter()
                .all(|def| def.section.is_none() && def.unit.is_none())
    );
    assert!(
        manifest
            .settings
            .iter()
            .filter(|def| def.is_secret())
            .count()
            <= settings::MAX_SECRET_SETTINGS
    );
    for (at, def) in manifest.settings.iter().enumerate() {
        assert!(valid_name(&def.key), "{:?}", def.key);
        assert!(!manifest.settings[..at]
            .iter()
            .any(|known| known.key == def.key));
        check_text(&def.label, settings::MAX_LABEL);
        if let Some(text) = &def.description {
            check_text(text, settings::MAX_DESCRIPTION);
        }
        match (&def.kind, def.default_value()) {
            (settings::Kind::Secret(spec), None) => {
                assert!(!manifest.network.is_empty() && !spec.hosts.is_empty());
                assert!(
                    !FORBIDDEN_SECRET_HEADERS.contains(&spec.header.to_ascii_lowercase().as_str())
                );
                let which = SecretRef::Setting(def.key.clone());
                let rule = TokenRule {
                    header: &spec.header,
                    hosts: &spec.hosts,
                };
                for host in &spec.hosts {
                    assert!(manifest.network.contains(host), "{host:?}");
                    let request = request_to(host, which.clone());
                    assert!(
                        net::plan(&manifest.network, &request, &[(which.clone(), rule)]).is_ok()
                    );
                }
            }
            (_, Some(value)) => assert_eq!(settings::validate(def, &value), Ok(()), "{def:?}"),
            (kind, None) => panic!("no default: {kind:?}"),
        }
    }
    let defaults = settings::defaults(&manifest.settings);
    assert_eq!(settings::check_total(&defaults), Ok(()));
    // A values file written from the defaults reads back as they are.
    let text = settings::serialize_values(&manifest.name, &defaults);
    let loaded = settings::parse_values(&text, &manifest.settings);
    assert_eq!(loaded.values, defaults);
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
}

/// What every accepted manifest promises.
fn check_manifest(manifest: &Manifest) {
    assert!(valid_name(&manifest.name), "name {:?}", manifest.name);
    assert!((1..=manifest::API).contains(&manifest.api));
    // API 1 has none of the stage-2 parts.
    if manifest.api == 1 {
        assert!(manifest.network.is_empty() && manifest.refresh_interval == 0);
        assert!(manifest.secret.is_none());
        assert!(manifest.channels.is_empty() && manifest.reads.is_empty());
        assert!(!manifest.rights.contains(&Right::ChannelPublish));
        assert!(!manifest.rights.contains(&Right::ChannelRead));
    } else {
        // A right comes with what it needs, and the other way round.
        let has = |right| manifest.rights.contains(&right);
        assert_eq!(has(Right::Network), !manifest.network.is_empty());
        assert_eq!(has(Right::ChannelPublish), !manifest.channels.is_empty());
        assert_eq!(has(Right::ChannelRead), !manifest.reads.is_empty());
    }
    // The servers are few, valid DNS names with a port, each once, and a plain request to each
    // of them passes the check of the requests.
    assert!(manifest.network.len() <= net::MAX_HOSTS);
    for (at, host) in manifest.network.iter().enumerate() {
        assert_eq!(net::parse_host_entry(&host.id()).as_ref(), Some(host));
        assert!(!manifest.network[..at].contains(host), "a server twice");
        assert!(host.port != 0);
        assert!(
            !host
                .id()
                .chars()
                .any(|c| "*@/?#%\\".contains(c) || c.is_whitespace() || c.is_control()),
            "{host:?}"
        );
        assert!(
            net::plan(&manifest.network, &request_to(host, SecretRef::None), &[]).is_ok(),
            "{host:?}"
        );
    }
    // The token goes in an allowed header, only to servers of [network].
    if let Some(spec) = &manifest.secret {
        assert!(!manifest.network.is_empty());
        check_text(&spec.label, manifest::MAX_SECRET_LABEL);
        if let Some(label) = &spec.label_de {
            check_text(label, manifest::MAX_SECRET_LABEL);
        }
        assert!(!spec.header.is_empty() && spec.header.len() <= net::MAX_HEADER_NAME);
        assert!(spec
            .header
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        assert!(
            !FORBIDDEN_SECRET_HEADERS.contains(&spec.header.to_ascii_lowercase().as_str()),
            "{:?}",
            spec.header
        );
        assert!(spec.prefix.len() <= manifest::MAX_SECRET_PREFIX);
        assert!(spec.prefix.bytes().all(|b| (0x20..=0x7e).contains(&b)));
        assert!(!spec.hosts.is_empty());
        let rule = TokenRule {
            header: &spec.header,
            hosts: &spec.hosts,
        };
        for (at, host) in spec.hosts.iter().enumerate() {
            assert!(manifest.network.contains(host), "{host:?}");
            assert!(!spec.hosts[..at].contains(host), "a token server twice");
            let request = request_to(host, SecretRef::Main);
            assert!(net::plan(&manifest.network, &request, &[(SecretRef::Main, rule)]).is_ok());
        }
    }
    check_settings(manifest);
    // API 4: menu entries are few, named, each once, and come with the right of their kind;
    // shortcuts are chords the user could set, with the right `shortcut`.
    use crate::plugin::extend::{On, MAX_MENUS};
    assert!(manifest.menus.len() <= MAX_MENUS);
    for (at, menu) in manifest.menus.iter().enumerate() {
        assert!(manifest.api >= 4);
        assert!(valid_name(&menu.id));
        assert!(!manifest.menus[..at].iter().any(|known| known.id == menu.id));
        check_text(&menu.title, manifest::MAX_TITLE);
        assert!(manifest.rights.contains(&menu.on.right()));
    }
    for on in On::ALL {
        if manifest.rights.contains(&on.right()) {
            assert!(manifest.menus.iter().any(|menu| menu.on == on));
        }
    }
    for command in &manifest.commands {
        if let Some(text) = &command.shortcut {
            assert!(manifest.api >= 4 && manifest.rights.contains(&Right::Shortcut));
            let chord = crate::keymap::Chord::parse(text).expect("a chord");
            assert!(chord.check_assignable().is_ok());
            assert_eq!(&chord.to_config_string(), text);
        }
    }
    assert!(manifest.panels.iter().all(|panel| panel.shortcut.is_none()));
    // Channels: few, named like plugins, each once, with a description.
    assert!(manifest.channels.len() <= manifest::MAX_CHANNELS);
    for (at, def) in manifest.channels.iter().enumerate() {
        assert!(valid_name(&def.name), "{:?}", def.name);
        assert!(!manifest.channels[..at]
            .iter()
            .any(|known| known.name == def.name));
        check_text(&def.description, manifest::MAX_CHANNEL_DESCRIPTION);
        if let Some(text) = &def.description_de {
            check_text(text, manifest::MAX_CHANNEL_DESCRIPTION);
        }
        let id = manifest.channel_id(def);
        assert_eq!(
            id.split_once('.'),
            Some((manifest.name.as_str(), def.name.as_str()))
        );
    }
    // Channels to read: few, `<plugin>.<channel>` of other plugins, each once.
    assert!(manifest.reads.len() <= manifest::MAX_READS);
    for (at, id) in manifest.reads.iter().enumerate() {
        let (plugin, channel) = id.split_once('.').expect("<plugin>.<channel>");
        assert!(valid_name(plugin) && valid_name(channel), "{id:?}");
        assert_ne!(plugin, manifest.name, "its own channel");
        assert!(!manifest.reads[..at].contains(id), "a channel twice");
    }
    assert!(
        manifest.refresh_interval == 0
            || manifest::REFRESH_INTERVAL.contains(&manifest.refresh_interval)
    );
    assert!(manifest.commands.len() <= manifest::MAX_COMMANDS);
    let mut ids = BTreeSet::new();
    for command in &manifest.commands {
        assert!(valid_name(&command.id), "command id {:?}", command.id);
        assert!(
            ids.insert(&command.id),
            "command id twice: {:?}",
            command.id
        );
        for title in std::iter::once(&command.title).chain(&command.title_de) {
            assert!(title.chars().count() <= manifest::MAX_TITLE);
            assert!(
                !title.chars().any(crate::cleantext::is_hidden),
                "hidden: {title:?}"
            );
        }
    }
    let rights: BTreeSet<Right> = manifest.rights.iter().copied().collect();
    assert_eq!(rights.len(), manifest.rights.len(), "a right twice");
    for text in [
        &manifest.title,
        &manifest.author,
        &manifest.description,
        &manifest.version,
    ]
    .into_iter()
    .chain(&manifest.title_de)
    .chain(&manifest.description_de)
    {
        assert!(!text.is_empty() && text.trim() == text.as_str());
        assert!(
            !text.chars().any(crate::cleantext::is_hidden),
            "hidden: {text:?}"
        );
        assert!(text.chars().count() <= manifest::MAX_DESCRIPTION);
    }
    assert!(
        manifest.status_interval == 0
            || manifest::STATUS_INTERVAL.contains(&manifest.status_interval)
    );
}

fn check_archive(archive: &Archive) {
    assert!(archive.manifest.len() <= archive::MAX_MANIFEST);
    assert!(archive.wasm.len() <= archive::MAX_WASM);
    assert!(archive.wasm.starts_with(archive::WASM_MAGIC));
    if let Some(sig) = &archive.signature {
        for text in [&sig.public_key, &sig.manifest_sig, &sig.wasm_sig] {
            assert!(text.len() <= archive::MAX_SMALL);
        }
    }
}

/// A plugin archive; on success its manifest is read too.
pub fn plugin_archive(data: &[u8]) {
    if let Ok(archive) = archive::parse(data) {
        check_archive(&archive);
        if let Ok(manifest) = manifest::parse(&archive.manifest) {
            check_manifest(&manifest);
        }
    }
}

/// `manifest.toml` on its own (UTF-8 only, like the archive member).
pub fn plugin_manifest(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(manifest) = manifest::parse(text) {
        check_manifest(&manifest);
        // The rights read back from their ids.
        for right in &manifest.rights {
            assert_eq!(Right::from_id(right.id()), Some(*right));
        }
        // The text read as a values file for its own fields: every field that is not a secret
        // gets a valid value, and nothing else.
        use crate::plugin::settings;
        let loaded = settings::parse_values(text, &manifest.settings);
        for def in &manifest.settings {
            match loaded.values.0.get(&def.key) {
                Some(value) => assert_eq!(settings::validate(def, value), Ok(())),
                None => assert!(def.is_secret()),
            }
        }
        assert!(loaded.values.0.len() <= manifest.settings.len());
    }
}

/// A fetch answer of a plugin (API 2) and the requests Patina makes for it, for two approved
/// servers and a token for one of them: each request goes to an approved server, as HTTPS, with
/// allowed headers only (never the token's header from the plugin), and a token goes only where
/// it may. The token never survives in a response the plugin gets.
pub fn plugin_fetch(data: &[u8]) {
    use crate::plugin::api;
    const TOKEN: &str = "tok3n-XYZ";
    let text = String::from_utf8_lossy(data);
    assert!(!net::scrub(&text, TOKEN).contains(TOKEN));
    let approved = [
        net::parse_host_entry("alarms.example.com").expect("a host"),
        net::parse_host_entry("x.test:8443").expect("a host"),
    ];
    let token_hosts = [approved[0].clone()];
    let ticket_hosts = [approved[1].clone()];
    let rules = [
        (
            SecretRef::Main,
            TokenRule {
                header: "Authorization",
                hosts: &token_hosts,
            },
        ),
        (
            SecretRef::Setting("ticket".into()),
            TokenRule {
                header: "X-Ticket",
                hosts: &ticket_hosts,
            },
        ),
    ];
    let Ok(Some(fetch)) = api::parse_fetch(data, 3) else {
        return;
    };
    assert!(!fetch.requests.is_empty() && fetch.requests.len() <= net::MAX_FETCHES);
    if let Some(state) = &fetch.state {
        assert!(state.len() <= net::MAX_STATE);
    }
    for (at, raw) in fetch.requests.iter().enumerate() {
        assert!(valid_name(&raw.id), "{:?}", raw.id);
        assert!(!fetch.requests[..at].iter().any(|known| known.id == raw.id));
        let Ok(plan) = net::plan(&approved, raw, &rules) else {
            continue;
        };
        let url = plan.url();
        let rest = url.strip_prefix("https://").expect("HTTPS");
        let authority = rest.split('/').next().unwrap_or_default();
        assert!(approved.contains(&plan.host), "{url}");
        assert_eq!(authority, plan.host.id(), "{url}");
        assert!(
            plan.path.starts_with('/') && plan.path.len() <= net::MAX_URL,
            "{url}"
        );
        assert!(
            !url.contains(['\\', '#']) && !url.chars().any(|c| c.is_whitespace() || c.is_control()),
            "{url}"
        );
        match plan.method {
            net::Method::Get => assert!(plan.body.is_none()),
            net::Method::Post => assert!(plan
                .body
                .as_ref()
                .is_some_and(|body| body.len() <= net::MAX_REQUEST_BODY)),
        }
        assert!(plan.headers.len() <= net::MAX_HEADERS);
        for (at, (name, value)) in plan.headers.iter().enumerate() {
            let allowed = matches!(
                name.as_str(),
                "accept"
                    | "accept-language"
                    | "content-type"
                    | "if-none-match"
                    | "if-modified-since"
            ) || (name.starts_with("x-") && name.len() > 2);
            assert!(
                allowed && name != "authorization" && name != "x-ticket",
                "{name:?}"
            );
            assert_eq!(*name, name.to_ascii_lowercase());
            assert!(value.len() <= net::MAX_HEADER_VALUE);
            assert!(
                value.bytes().all(|b| (0x20..=0x7e).contains(&b)),
                "{value:?}"
            );
            assert!(!plan.headers[..at].iter().any(|(known, _)| known == name));
        }
        match &plan.secret {
            SecretRef::None => {}
            SecretRef::Main => assert!(token_hosts.contains(&plan.host), "{url}"),
            SecretRef::Setting(key) => {
                assert_eq!(key, "ticket");
                assert!(ticket_hosts.contains(&plan.host), "{url}");
            }
        }
    }
}

/// A plugin's answer, for every kind of call: what is accepted keeps the rules the app relies on
/// (valid ssh targets, snippets that never press Enter, few actions, harmless text to send).
pub fn plugin_output(data: &[u8]) {
    use crate::plugin::api::{self, Action, Call, Output};
    use crate::plugin::display;
    let calls = [
        Call::Command {
            id: "x".into(),
            context: None,
        },
        Call::Hosts,
        Call::Snippets,
        Call::Status,
        Call::Refresh,
        Call::RuleEvent(Box::default()),
        Call::Rules,
        Call::Timer {
            name: "poll".into(),
        },
        Call::Start,
    ];
    // API 3: the timers of an answer keep to their names, count and the minimum asked for.
    if let Ok(specs) = crate::plugin::timer::parse(data, 5) {
        assert!(specs.len() <= crate::plugin::timer::MAX_TIMERS);
        for spec in &specs {
            assert!(valid_name(&spec.name), "{:?}", spec.name);
            assert!(
                spec.every == 0 || (5..=*crate::plugin::timer::SECS.end()).contains(&spec.every)
            );
        }
    }
    // API 4: badges name valid hosts in lower case with a text; a card has few lines; every
    // text is one line without hidden characters.
    use crate::plugin::display::RAW_FACTOR;
    use crate::plugin::extend;
    // API 5 adds colours and the buttons of a card; an API 4 answer with them is refused.
    for api in [4, 5] {
        if let Ok(Some(badges)) = extend::parse_badges(data, api) {
            assert!(api >= 5 || badges.iter().all(|badge| badge.color.is_none()));
            assert!(badges.len() <= extend::MAX_BADGES);
            for badge in &badges {
                assert!(crate::hosts::validate_host(&badge.host), "{:?}", badge.host);
                assert_eq!(badge.host, badge.host.to_ascii_lowercase());
                assert!(!badge.text.is_empty());
                assert!(badge.text.chars().count() <= extend::MAX_BADGE_CHARS * RAW_FACTOR);
                assert!(!badge
                    .text
                    .chars()
                    .any(|c| c.is_control() || crate::cleantext::is_hidden(c)));
            }
        }
        if let Ok(Some(entries)) = extend::parse_status_bar(data, api) {
            assert!(api >= 5 || entries.iter().all(|entry| entry.color.is_none()));
            assert!(entries.len() <= extend::MAX_STATUS);
            for entry in &entries {
                assert!(!entry.text.is_empty());
                assert!(entry.text.chars().count() <= extend::MAX_STATUS_CHARS * RAW_FACTOR);
                for text in std::iter::once(&entry.text).chain(&entry.tip) {
                    assert!(!text
                        .chars()
                        .any(|c| c.is_control() || crate::cleantext::is_hidden(c)));
                }
            }
        }
        if let Ok(Some(card)) = extend::parse_card(data, api) {
            assert!(card.lines.len() <= extend::MAX_CARD_LINES);
            assert!(card.title.chars().count() <= extend::MAX_CARD_TITLE * RAW_FACTOR);
            assert!(api >= 5 || (card.color.is_none() && card.actions.is_empty()));
            assert!(card.actions.len() <= extend::MAX_CARD_ACTIONS);
            for (index, button) in card.actions.iter().enumerate() {
                assert!(crate::plugin::ui::valid_id(&button.id));
                assert!(card.actions[..index]
                    .iter()
                    .all(|other| other.id != button.id));
                assert!(!button.label.is_empty());
            }
            let labels = card.actions.iter().map(|button| &button.label);
            for line in std::iter::once(&card.title)
                .chain(&card.lines)
                .chain(labels)
            {
                assert!(!line
                    .chars()
                    .any(|c| c.is_control() || crate::cleantext::is_hidden(c)));
            }
        }
    }
    for (call, plugin_api) in calls.iter().flat_map(|call| [(call, 2), (call, 3)]) {
        let Ok(output) = api::parse_output(call, data, "fuzz", "Fuzz", plugin_api) else {
            continue;
        };
        match output {
            Output::Hosts { hosts, .. } => {
                assert!(hosts.len() <= api::MAX_HOSTS);
                for host in &hosts {
                    assert!(crate::hosts::validate_host(&host.name), "{:?}", host.name);
                    assert!(!host.name.starts_with('-'));
                    if let Some(user) = &host.user {
                        assert!(crate::hosts::validate_user(user) && !user.starts_with('-'));
                    }
                }
            }
            Output::Snippets { snippets, .. } => {
                assert!(snippets.len() <= api::MAX_SNIPPETS);
                for snippet in &snippets {
                    assert!(!snippet.enter, "a plugin snippet presses Enter");
                    assert!(crate::snippets::check_text(&snippet.text).is_ok());
                    assert!(snippet.scope.check().is_ok());
                    assert!(!snippet.name.chars().any(crate::cleantext::is_hidden));
                }
            }
            Output::Rules { suggestions, .. } => {
                assert!(suggestions.len() <= crate::rules_suggest::MAX_SUGGESTIONS);
                for suggestion in &suggestions {
                    let rule = suggestion.rule();
                    assert!(!rule.automatic, "a suggested rule runs without asking");
                    assert_eq!(rule.origin, crate::rules::Origin::Plugin("fuzz".into()));
                    assert!(rule.plugin.is_empty() || rule.plugin == "fuzz");
                    assert!(crate::rules::check::check(&rule).is_ok());
                    assert!(!suggestion.description().chars().any(char::is_control));
                }
            }
            Output::Actions(actions) => {
                let most = if plugin_api >= 3 {
                    api::MAX_ACTIONS_V3
                } else {
                    api::MAX_ACTIONS
                };
                assert!(actions.len() <= most);
                for action in &actions {
                    match action {
                        Action::Send { text, .. } => {
                            assert!(call.may_send(), "a background call sends text");
                            assert!(api::send_text_ok(text));
                            assert!(text.len() <= api::MAX_SEND);
                            assert!(!text
                                .chars()
                                .any(|c| c.is_control() && c != '\n' && c != '\t'));
                        }
                        Action::Status { text, secs } => {
                            assert!(
                                !text.is_empty() && text.chars().count() <= api::MAX_STATUS_CHARS
                            );
                            assert!(!text.chars().any(crate::cleantext::is_hidden));
                            assert!(api::STATUS_SECS.contains(secs));
                        }
                        Action::Publish { channel, data } => {
                            assert!(call.may_publish(), "a command or rule event publishes");
                            assert!(!call.may_send(), "a call that publishes also sends");
                            assert!(crate::plugin::valid_name(channel), "{channel:?}");
                            let json = serde_json::to_vec(data).unwrap();
                            assert!(json.len() <= crate::plugin::channels::MAX_DATA);
                        }
                        Action::Notice(notice) => {
                            assert!(plugin_api >= 3, "a notice of API {plugin_api}");
                            assert!(!notice.text.is_empty());
                            assert!(
                                notice.text.chars().count()
                                    <= display::MAX_NOTICE_CHARS * display::RAW_FACTOR
                            );
                            assert!(!notice.text.chars().any(crate::cleantext::is_hidden));
                            assert!(display::NOTICE_SECS.contains(&notice.secs));
                            if let Some((label, click)) = &notice.action {
                                assert!(!label.is_empty());
                                assert!(label.chars().count() <= display::MAX_LABEL_CHARS);
                                check_click(click);
                            }
                        }
                        Action::Header(header) => {
                            assert!(plugin_api >= 3, "a header element of API {plugin_api}");
                            if let Some(header) = header {
                                assert!(!header.text.is_empty() || header.icon.is_some());
                                assert!(
                                    header.text.chars().count()
                                        <= display::MAX_HEADER_CHARS * display::RAW_FACTOR
                                );
                                assert!(!header.text.chars().any(crate::cleantext::is_hidden));
                                assert!(header
                                    .icon
                                    .is_none_or(|icon| display::ICONS.contains(&icon)));
                                if let Some(tip) = &header.tip {
                                    assert!(
                                        tip.chars().count()
                                            <= display::MAX_TIP_CHARS * display::RAW_FACTOR
                                    );
                                }
                                if let Some(click) = &header.click {
                                    check_click(click);
                                }
                            }
                        }
                        Action::Notify(desktop) => {
                            assert!(plugin_api >= 3, "a notification of API {plugin_api}");
                            assert!(!desktop.title.is_empty());
                            for part in [&desktop.title, &desktop.body] {
                                assert!(!part.contains(['<', '>', '&', '\n']));
                            }
                        }
                        Action::OpenPanel { id } => {
                            assert!(plugin_api >= 5, "open_panel of API {plugin_api}");
                            assert!(call.may_send(), "a background call opens a sidebar");
                            assert!(valid_name(id), "{id:?}");
                        }
                        Action::RefreshPanel { id } => {
                            assert!(plugin_api >= 5, "refresh_panel of API {plugin_api}");
                            assert!(valid_name(id), "{id:?}");
                        }
                        Action::SettingsFooter(footer) => {
                            assert!(plugin_api >= 5, "a settings footer of API {plugin_api}");
                            if let Some((text, _)) = footer {
                                assert!(!text.is_empty());
                                assert!(text.chars().count() <= display::MAX_FOOTER_CHARS);
                                assert!(!text.chars().any(crate::cleantext::is_hidden));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A click of a notice or header element names one command or panel with a valid name.
fn check_click(click: &crate::plugin::display::Click) {
    use crate::plugin::display::Click;
    match click {
        Click::Command(id) | Click::Panel(id) => assert!(valid_name(id), "{id:?}"),
    }
}

/// What every entry of an accepted plugin list promises (the rules of `plugin::repo`).
fn check_index_entry(entry: &repo::IndexEntry) {
    assert!(valid_name(&entry.name), "name {:?}", entry.name);
    assert!(crate::updater::parse_version(&entry.version).is_some());
    assert!(crate::updater::parse_version(&entry.min_patina).is_some());
    check_text(&entry.title, manifest::MAX_TITLE);
    check_text(&entry.description, manifest::MAX_DESCRIPTION);
    check_text(&entry.author, manifest::MAX_AUTHOR);
    if let Some(text) = &entry.title_de {
        check_text(text, manifest::MAX_TITLE);
    }
    if let Some(text) = &entry.description_de {
        check_text(text, manifest::MAX_DESCRIPTION);
    }
    assert!(entry.api >= 1);
    let rights: BTreeSet<Right> = entry.rights.iter().copied().collect();
    assert_eq!(rights.len(), entry.rights.len(), "a right twice");
    assert!(entry.network.len() <= net::MAX_HOSTS);
    for id in &entry.network {
        let host = net::parse_host_entry(id).expect("a server");
        assert_eq!(&host.id(), id);
    }
    assert!(repo::valid_file_path(&entry.file), "{:?}", entry.file);
    assert!(!entry.file.contains("..") && !entry.file.starts_with('/'));
    assert!((1..=archive::MAX_ARCHIVE).contains(&entry.size));
    assert!(entry.sha256.len() == 64 && entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(!entry.sha256.bytes().any(|b| b.is_ascii_uppercase()));
    assert!(repo::key_ok(&entry.key));
    // The address of the file stays below the repository.
    let base = repo::RepoUrl::parse("https://plugins.example.com/repo/").expect("an address");
    let url = base.join(&entry.file).expect("a file address");
    assert!(
        url.starts_with("https://plugins.example.com/repo/"),
        "{url}"
    );
    assert!(!url["https://".len()..].contains("//"), "{url}");
    let _ = repo::offer(&entry.clone(), Some("1.0.0"));
}

/// `index.json` of a plugin repository: an accepted list keeps every rule, is written back
/// (`index_json`) to a list that reads the same, and a signature check of anything never
/// panics. The same input as `plugin-repos.toml` (the user's repositories): what is read
/// writes back to the same.
pub fn plugin_index(data: &[u8]) {
    use crate::plugin::repo::RepoOrigin;
    if let Ok(index) = repo::parse_index(data) {
        assert!(index.entries.len() + index.skipped <= repo::MAX_ENTRIES);
        check_text(&index.name, repo::MAX_REPO_NAME);
        let mut names = BTreeSet::new();
        for entry in &index.entries {
            check_index_entry(entry);
            assert!(names.insert(entry.name.clone()), "{} twice", entry.name);
        }
        // Rights this Patina does not know are not written back: those entries are left out.
        let known: Vec<repo::IndexEntry> = index
            .entries
            .iter()
            .filter(|entry| !entry.unknown_rights)
            .cloned()
            .collect();
        let json = repo::index_json(&index.name, index.generated, &known);
        let again = repo::parse_index(json.as_bytes()).expect("a written list reads back");
        let mut sorted = known;
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(again.name, index.name);
        assert_eq!(again.generated, index.generated);
        assert_eq!(again.skipped, 0);
        assert_eq!(again.entries, sorted);
        assert_eq!(
            repo::index_json(&again.name, again.generated, &again.entries),
            json
        );
    }
    let text = String::from_utf8_lossy(data);
    // Never panics, whatever the signature and the key.
    let _ = repo::verify_index(data, &text, repo::official_key(), None);
    let _ = repo::verify_index(data, &text, &text, Some(u64::MAX));
    // The user's repository file.
    let file = repo::parse_repo_file(&text);
    assert!(file.repos.len() <= repo::MAX_USER_REPOS);
    for (at, def) in file.repos.iter().enumerate() {
        assert!(valid_name(&def.id) && def.id != repo::OFFICIAL_ID);
        assert!(!def.id.starts_with(repo::POLICY_PREFIX));
        assert_eq!(def.origin, RepoOrigin::User);
        assert!(repo::key_ok(&def.key));
        check_text(&def.name, repo::MAX_REPO_NAME);
        assert_eq!(
            repo::RepoUrl::parse(def.url.as_str()).as_ref(),
            Ok(&def.url)
        );
        assert!(!file.repos[..at]
            .iter()
            .any(|other| other.id == def.id || other.url == def.url));
    }
    let written = repo::serialize_repo_file(&file);
    assert_eq!(repo::parse_repo_file(&written), file);
    // Without a policy that allows them, none of them is used.
    let views = repo::effective_repos(&file, &crate::policy::Policy::strictest());
    assert!(views.iter().all(|view| view.blocked.is_some()));
}

/// Settings fields and their values file. The input is split at its first 0xFF byte: the first
/// part is appended to a valid API 2 manifest and to the same as API 4 (as `[[setting]]`
/// tables), the second is the values file. Accepted fields read a values file into valid values
/// (defaults where the file is wrong) that are written back to the same values and fit into a
/// request.
pub fn plugin_settings(data: &[u8]) {
    const HEADER: &str = "api = 2\nname = \"settings-test\"\nversion = \"1.0.0\"\nauthor = \"A\"\ndescription = \"D\"\nrights = [\"network\"]\n\n[network]\nhosts = [\"a.example.com\", \"b.example.com:8443\"]\n";
    let (fields, values) = match data.iter().position(|&b| b == 0xff) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (data, &[][..]),
    };
    let Ok(fields) = std::str::from_utf8(fields) else {
        return;
    };
    settings_of(&format!("{HEADER}\n{fields}"), values);
    settings_of(
        &format!("{}\n{fields}", HEADER.replace("api = 2", "api = 4")),
        values,
    );
}

/// Checks the settings of `manifest` (if it is accepted) with the values file `values`.
fn settings_of(manifest: &str, values: &[u8]) {
    use crate::plugin::settings;
    let Ok(manifest) = manifest::parse(manifest) else {
        return;
    };
    check_manifest(&manifest);
    let defs = &manifest.settings;
    assert!(defs.len() <= settings::max_settings(manifest.api));
    assert!(defs.iter().filter(|def| def.is_secret()).count() <= settings::MAX_SECRET_SETTINGS);
    let mut keys = BTreeSet::new();
    for def in defs {
        assert!(valid_name(&def.key), "{:?}", def.key);
        assert!(keys.insert(def.key.clone()), "{} twice", def.key);
        check_text(&def.label, settings::MAX_LABEL);
        for section in [&def.section, &def.section_de].into_iter().flatten() {
            check_text(section, settings::MAX_SECTION);
        }
        for unit in [&def.unit, &def.unit_de].into_iter().flatten() {
            check_text(unit, settings::MAX_UNIT);
        }
        match def.default_value() {
            Some(value) => assert_eq!(settings::validate(def, &value), Ok(())),
            None => assert!(def.is_secret()),
        }
    }
    // The defaults are valid and fit.
    let defaults = settings::defaults(defs);
    assert!(settings::check_total(&defaults).is_ok());
    let text = String::from_utf8_lossy(values);
    let loaded = settings::parse_values(&text, defs);
    let check = |values: &settings::Values| {
        for def in defs {
            match values.0.get(&def.key) {
                Some(value) => assert_eq!(settings::validate(def, value), Ok(()), "{}", def.key),
                None => assert!(def.is_secret(), "{} has no value", def.key),
            }
        }
        assert!(values.0.keys().all(|key| keys.contains(key)));
        assert!(settings::check_total(values).is_ok());
        let json = serde_json::to_vec(&settings::to_json(values)).expect("JSON");
        assert!(json.len() <= settings::MAX_SETTINGS_JSON);
    };
    check(&loaded.values);
    let written = settings::serialize_values(&manifest.name, &loaded.values);
    let again = settings::parse_values(&written, defs);
    assert_eq!(again.values, loaded.values);
    assert!(again.problems.is_empty(), "{:?}", again.problems);
    check(&again.values);
}

/// A plugin sidebar's answer (plugin API 3): what is accepted keeps the limits the view relies
/// on (element and row counts, one cell per column, texts without hidden characters, valid
/// ids), its actions are harmless (valid ssh targets, a line for the input without control
/// characters), and arranging any table by any column and filter shows each row at most once.
/// Read as the answer of an API 3 and of an API 4 plugin.
pub fn plugin_ui_tree(data: &[u8]) {
    for api in [3, 4] {
        plugin_ui_tree_of(data, api);
    }
}

fn plugin_ui_tree_of(data: &[u8], api: u32) {
    use crate::plugin::ui::{self, Element, Line, PanelAction, Sort};
    use std::collections::HashSet;
    let Ok(answer) = ui::parse_answer(data, api) else {
        return;
    };
    let clean_line = |text: &str| {
        assert!(
            !text
                .chars()
                .any(|c| c == '\n' || crate::cleantext::is_hidden(c)),
            "{text:?}"
        );
    };
    for action in &answer.actions {
        match action {
            PanelAction::OpenHost { name, user, .. } => {
                assert!(crate::hosts::validate_host(name) && !name.starts_with('-'));
                if let Some(user) = user {
                    assert!(crate::hosts::validate_user(user) && !user.starts_with('-'));
                }
            }
            PanelAction::Input(text) => {
                assert!(ui::input_text_ok(text));
                assert!(!text.contains('\n') && !text.contains('\r'));
            }
            PanelAction::Command(id) | PanelAction::OpenPanel(id) => {
                assert!(crate::plugin::valid_name(id))
            }
            // Shown texts are one line without hidden characters (`display.rs` cleans them).
            PanelAction::Notice(notice) => clean_line(&notice.text),
            PanelAction::Header(header) => {
                if let Some(header) = header {
                    clean_line(&header.text);
                }
            }
            PanelAction::Notify(desktop) => clean_line(&desktop.title),
            PanelAction::OpenSettings | PanelAction::Copy(_) | PanelAction::Publish { .. }
                if api < 4 =>
            {
                panic!("an action of API 4 in an older answer")
            }
            PanelAction::OpenSettings => {}
            PanelAction::SettingsFooter(_) if api < 5 => {
                panic!("an action of API 5 in an older answer")
            }
            PanelAction::SettingsFooter(footer) => {
                if let Some((text, _)) = footer {
                    clean_line(text);
                    assert!(text.chars().count() <= crate::plugin::display::MAX_FOOTER_CHARS);
                }
            }
            PanelAction::Copy(text) => assert!(ui::copy_text_ok(text)),
            PanelAction::Publish { channel, data } => {
                assert!(crate::plugin::valid_name(channel));
                assert!(
                    serde_json::to_vec(data).unwrap().len() <= crate::plugin::channels::MAX_DATA
                );
            }
        }
    }
    assert!(answer.actions.len() <= ui::MAX_ACTIONS);
    let Some(tree) = answer.tree else {
        return;
    };
    let clean = |text: &str, lines: bool| {
        assert!(
            !text
                .chars()
                .any(|c| crate::cleantext::is_hidden(c) && !(lines && c == '\n')),
            "{text:?}"
        );
        assert!(text.chars().filter(|c| *c != '\n').count() <= ui::MAX_TEXT);
    };
    fn count(elements: &[Element], depth: usize) -> usize {
        assert!(depth <= ui::MAX_DEPTH + 1);
        elements
            .iter()
            .map(|element| match element {
                Element::Row(children) | Element::Section { children, .. } => {
                    1 + count(children, depth + 1)
                }
                _ => 1,
            })
            .sum()
    }
    assert!(count(&tree.elements, 0) <= ui::MAX_ELEMENTS);
    let mut rows = 0;
    for table in tree.tables() {
        assert!(ui::valid_id(&table.id));
        assert!(!table.columns.is_empty() && table.columns.len() <= ui::MAX_COLUMNS);
        rows += table.rows.len();
        let mut keys = HashSet::new();
        for row in &table.rows {
            assert_eq!(row.cells.len(), table.columns.len());
            assert!(keys.insert(row.key.as_str()), "two rows with one key");
            for cell in &row.cells {
                clean(&cell.text, false);
                if let Some(sub) = &cell.sub {
                    assert!(api >= 4);
                    clean(sub, false);
                }
            }
            for action in table.actions_of(row) {
                assert!(ui::valid_id(&action.id));
            }
        }
        let filter = String::from_utf8_lossy(&data[..data.len().min(3)]).into_owned();
        let folded: HashSet<String> = table
            .rows
            .iter()
            .filter_map(|row| row.group.clone())
            .take(1)
            .collect();
        for column in 0..=table.columns.len() {
            for descending in [false, true] {
                let sort = Some(Sort { column, descending });
                for (filter, folded) in [("", &HashSet::new()), (filter.as_str(), &folded)] {
                    let lines = ui::arrange(table, sort, filter, folded);
                    let mut seen = HashSet::new();
                    for line in &lines {
                        if let Line::Row(index) = line {
                            assert!(*index < table.rows.len() && seen.insert(*index));
                        }
                    }
                    if filter.is_empty() && folded.is_empty() {
                        assert_eq!(seen.len(), table.rows.len());
                    }
                }
            }
        }
    }
    assert!(rows <= ui::MAX_ROWS);
}
