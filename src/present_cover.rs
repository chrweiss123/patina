// SPDX-License-Identifier: GPL-3.0-or-later
//! Test: presentation mode masks every card, panel, menu, bar and notice.
//!
//! Each surface is opened with sample data that holds an address, host names, a user name, an
//! e-mail address and a token, the window is rendered with the mode off (the data must show,
//! so the test sees the right thing) and on (none of it may show). What a view shows is
//! collected twice: every text the widgets of `present_view` were given, and every text and
//! input field found by walking the laid-out widget tree (that also finds a text built
//! around `present_view`).
//!
//! Every `Modal` and every sidebar `Panel` must be covered: the matches below have no
//! catch-all arm, so a new one does not compile until it is opened here. A source check
//! keeps iced's own text widgets (which do not mask) out of every module.

use iced::advanced::layout::{Layout, Limits};
use iced::advanced::renderer::Headless;
use iced::advanced::widget::operation::{Operation, TextInput};
use iced::advanced::widget::{Id, Tree};
use iced::{Font, Pixels, Rectangle, Size};

use crate::blocks;
use crate::menu::BlockRef;
use crate::modal::Modal;
use crate::modules::case::evidence::redact::Category;
use crate::present::MASK;
use crate::present_view::{start_recording, take_shown};
use crate::sidebar::Panel;
use crate::App;

/// A user, a host alias (both known to the masking), an address, a host name, an e-mail
/// address and a token.
const SAMPLE: &str =
    "alice bastion 10.20.30.40 db-prod-7.example.net bob@example.org token=hunter2";
/// What must never show while the mode is on.
const SECRETS: [&str; 6] = [
    "alice",
    "bastion",
    "10.20.30.40",
    "db-prod-7",
    "bob@example.org",
    "hunter2",
];

/// Every panel of the sidebar.
const PANELS: [Panel; 8] = [
    Panel::Runbooks,
    Panel::Hosts,
    Panel::Files,
    Panel::Ai,
    Panel::Agent,
    Panel::Search,
    Panel::Plugin,
    Panel::Remote,
];

/// The texts of a laid-out widget tree.
#[derive(Default)]
struct Texts(Vec<String>);

impl Operation for Texts {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn text(&mut self, _id: Option<&Id>, _bounds: Rectangle, text: &str) {
        self.0.push(text.to_owned());
    }

    fn text_input(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn TextInput) {
        self.0.push(state.text().to_owned());
    }
}

/// Everything the window of `app` shows as text.
fn shown(app: &App) -> Vec<String> {
    let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        Font::DEFAULT,
        Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    start_recording();
    let mut element = app.view();
    let mut tree = Tree::new(&element);
    let limits = Limits::new(Size::ZERO, Size::new(1400.0, 900.0));
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    let mut texts = Texts::default();
    element
        .as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
    let mut shown = take_shown();
    shown.extend(texts.0);
    shown
}

/// The secrets found in `texts`.
fn leaks(texts: &[String]) -> Vec<String> {
    texts
        .iter()
        // Patina's own example in a field (the tunnel form's host), not the sample.
        .filter(|text| *text != "db-bastion")
        .filter(|text| SECRETS.iter().any(|secret| text.contains(secret)))
        .cloned()
        .collect()
}

/// An app with one pane whose command block printed [`SAMPLE`], the masking built with the
/// alias and the user known (as the host lists would give them), the mode still off.
fn app_with_sample() -> (App, BlockRef) {
    let shell = crate::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
    let mut app = App::with_shell(Some(shell)).0;
    let text =
        blocks::tests::command_output(&format!("echo {SAMPLE}"), &format!("{SAMPLE}\r\n"), 0);
    blocks::tests::feed_session(&app.focused().session, &text);
    blocks::tests::feed_session(&app.focused().session, "\x1b]133;A\x07$ \x1b]133;B\x07");
    let pane = app.focused().id;
    let block = blocks::lock(app.focused().session.blocks())
        .iter()
        .next()
        .expect("a block")
        .id;
    app.settings.presentation.mask = Category::ALL.to_vec();
    (app, BlockRef { pane, block })
}

/// Switches the mode on or off, with `alice` and `bastion` known.
fn presenting(app: &mut App, on: bool) {
    if app.present.on != on {
        // A notice that is shown stays (the switch's own notice would replace it).
        let notice = app.w.toast.take();
        // The same palette rendered both ways (switching on closes an open one, see
        // `App::present_toggle`).
        let palette = app.w.palette.take();
        let _ = app.present_toggle();
        app.w.palette = palette;
        if notice.is_some() {
            app.w.toast = notice;
        }
    }
    if on {
        app.present_know(&["bastion"], &["alice"]);
    }
}

/// Renders `app` off and on: off, the sample must show (`data`: the surface shows sample
/// data at all); on, nothing of it.
fn check(app: &mut App, what: &str, data: bool) {
    presenting(app, false);
    let off = shown(app);
    if data {
        assert!(
            !leaks(&off).is_empty(),
            "{what}: the sample does not show: {off:#?}"
        );
    }
    presenting(app, true);
    let on = shown(app);
    let leaked = leaks(&on);
    assert!(
        leaked.is_empty(),
        "{what} shows while presenting: {leaked:#?}"
    );
    if data {
        assert!(
            on.iter().any(|text| text.contains(MASK)),
            "{what}: nothing masked"
        );
    }
    presenting(app, false);
}

/// A host of a host source with the sample's names.
fn host(name: &str, user: Option<&str>) -> crate::hosts::Host {
    crate::hosts::Host {
        name: name.to_owned(),
        user: user.map(str::to_owned),
        source: crate::hosts::SourceId::SshConfig,
        connect: crate::hosts::Connect::Ssh,
    }
}

/// What a load finds: a host of a plugin with a subtitle holding [`SAMPLE`] and a badge naming
/// the alias (plugin API 3).
fn plugin_host() -> crate::picker::Found {
    use crate::hosts::extra::{Extra, Extras, Severity};
    let host = crate::hosts::Host {
        source: crate::hosts::SourceId::Other {
            id: "plugin:alarms".into(),
            label: "Alarms".into(),
        },
        ..host("alarm-7", None)
    };
    let mut extras = Extras::new();
    extras.insert(
        host.clone(),
        Extra::new(Some(SAMPLE), Severity::Critical, Some("bastion")).expect("extras"),
    );
    (vec![host], Vec::new(), std::sync::Arc::new(extras))
}

/// A tunnel to the sample's hosts.
fn tunnel() -> crate::tunnels::Tunnel {
    crate::tunnels::Tunnel {
        name: "db".to_owned(),
        host: "bastion".to_owned(),
        user: Some("alice".to_owned()),
        bind: "127.0.0.1".to_owned(),
        listen: 15432,
        target: Some("db-prod-7.example.net".to_owned()),
        target_port: Some(5432),
        ..crate::tunnels::Tunnel::default()
    }
}

/// A snippet that holds the sample.
fn vpn_profile() -> crate::vpn::Profile {
    crate::vpn::Profile {
        name: "alice bastion".to_owned(),
        addresses: Vec::new(),
        dns: Vec::new(),
        search: Vec::new(),
        mtu: None,
        peers: Vec::new(),
    }
}

fn snippet() -> crate::snippets::Snippet {
    crate::snippets::Snippet {
        name: "connect alice".to_owned(),
        description: SAMPLE.to_owned(),
        text: format!("ssh {SAMPLE} {{{{port}}}}"),
        enter: false,
        scope: crate::snippet_scope::Scope::default(),
    }
}

/// Opens variant `variant` of `modal` with the sample: whether it shows sample data (some
/// only show fixed texts); `None` once there are no more variants.
fn open_modal(app: &mut App, target: BlockRef, modal: Modal, variant: usize) -> Option<bool> {
    use crate::modules::broadcast::ring as broadcast;
    use crate::{guard, linkcard, snippet_scope, tabmenu};
    let pane = target.pane;
    let tab = app.tab().id;
    let single = |data: bool| (variant == 0).then_some(data);
    match modal {
        Modal::CloseConfirm => {
            let pending =
                tabmenu::PendingClose::new(vec![tab], tabmenu::CloseWhy::Tab(SAMPLE.into()))
                    .running(vec![format!("ssh {SAMPLE}")]);
            app.w.pending_close = Some(pending);
            single(true)
        }
        Modal::GroupConfirm => {
            app.w.pending_group = Some(crate::group::PendingGroup {
                action: crate::group::GroupAction::DisconnectAll,
                panes: vec![pane],
                running: 1,
                live: 0,
                focus: crate::focus::Ring::default(),
                end_master: Some(crate::connection::Launch {
                    host: "db-prod-7.example.net".into(),
                    user: Some("alice".into()),
                    connect: crate::hosts::Connect::Ssh,
                }),
                tmux: Some("alice@bastion".into()),
            });
            single(true)
        }
        Modal::Settings => {
            let category = *crate::settings_ui::Category::ALL.get(variant)?;
            app.settings.tunnels.list.push(tunnel());
            app.settings.snippets.list.push(snippet());
            app.vpn.profiles.push(vpn_profile());
            app.library.libraries.push(crate::library::store::Library {
                id: "ops".to_owned(),
                name: "alice bastion".to_owned(),
                url: "ssh://alice@db-prod-7.example.net/ops.git".to_owned(),
                branch: "main".to_owned(),
                ..Default::default()
            });
            app.open_settings();
            let _ = app.settings_message(crate::settings_ui::Message::Select(category));
            Some(matches!(
                category,
                crate::settings_ui::Category::Tunnels
                    | crate::settings_ui::Category::Snippets
                    | crate::settings_ui::Category::Vpn
                    | crate::settings_ui::Category::Library
            ))
        }
        // The AI agent's command: the rule's question with the agent's text.
        Modal::RunConfirm if variant == 1 => {
            app.w.pending_run = Some(guard::PendingRun {
                origin: broadcast::Origin::Snippet(pane, true),
                bytes: format!("grep {SAMPLE} app.log").into_bytes(),
                targets: vec![pane],
                warning: guard::LiveWarning {
                    line: format!("grep {SAMPLE} app.log"),
                    rule: String::new(),
                    hosts: vec!["db-prod-7.example.net".into()],
                    uncertain: false,
                    plugin: None,
                    from_rule: Some(Box::new(crate::rules::ask::Ask {
                        rule: String::new(),
                        pane,
                        pane_label: "alice@bastion".into(),
                        host: Some("db-prod-7.example.net".into()),
                        live: true,
                        broadcast: false,
                        parts: vec![crate::rules::template::Part::Text(format!(
                            "grep {SAMPLE} app.log"
                        ))],
                        changed: false,
                        unusual: false,
                        depth: 0,
                        why: None,
                        agent: Some(crate::modules::ai::agent::StepRef { run: 0, step: 1 }),
                    })),
                    after_rule: None,
                },
            });
            Some(true)
        }
        Modal::RunConfirm => {
            app.w.pending_run = Some(guard::PendingRun {
                origin: broadcast::Origin::InputLine(tab),
                bytes: format!("reboot {SAMPLE}\r").into_bytes(),
                targets: vec![pane],
                warning: guard::LiveWarning {
                    line: format!("reboot {SAMPLE}"),
                    rule: "reboot".into(),
                    hosts: vec!["db-prod-7.example.net".into(), "bastion".into()],
                    uncertain: false,
                    plugin: None,
                    from_rule: None,
                    after_rule: None,
                },
            });
            single(true)
        }
        Modal::LinkConfirm => {
            app.w.link_confirm = Some(linkcard::Pending::new(
                "https://db-prod-7.example.net/alice",
                "https://alice:hunter2@10.20.30.40/bob@example.org",
                crate::hyperlinks::Why::TextDiffers,
            ));
            single(true)
        }
        Modal::RemoteConfirm => {
            app.remote_devices.asked = Some(crate::remote::devices::access::Question {
                id: crate::remote::devices::access::ConnectionId(1),
                name: SAMPLE.into(),
                fingerprint: patina_link::Fingerprint([0x5A; 32]),
                level: patina_link::TrustLevel::Trusted,
                rights: patina_link::Rights::VIEW,
                expires_at: None,
                route: "relay db-prod-7.example.net".into(),
                touch: false,
            });
            single(true)
        }
        // The approval card asking (0) and asking for the vault password first (1).
        Modal::SecretAccess => (variant < 2).then(|| {
            crate::modules::secrets::access::tests::show_card(app, SAMPLE, variant == 1);
            true
        }),
        // A plugin asking for the network (0) and the AI asking to type into a pane (1).
        Modal::RightsPrompt => (variant < 2).then(|| {
            use patina_rights::{Request, Subject};
            crate::rights_app::end_session();
            let (subject, right) = if variant == 0 {
                (
                    Subject::Plugin(patina_ids::PluginId("alarm-list".to_owned())),
                    "net.fetch",
                )
            } else {
                (
                    Subject::Ai {
                        agent: "agent".to_owned(),
                    },
                    "ai.agent.confirm",
                )
            };
            let mut request = Request::new(subject, right);
            request.resource = Some(SAMPLE.to_owned());
            crate::rights_app::request(&request);
            true
        }),
        Modal::SnippetScope => {
            app.w.snippet_scope_confirm = Some(snippet_scope::Pending {
                name: "connect alice".into(),
                scope: "bastion, 10.20.30.40".into(),
                misses: vec!["db-prod-7.example.net".into(), "alice@bastion".into()],
                total: 2,
                plugin: None,
                enter: true,
            });
            single(true)
        }
        Modal::WhatsNew => {
            let _ = app.open_whats_new();
            single(false)
        }
        Modal::Failures => {
            app.failures.record(crate::failures::Failure {
                at: 1_798_156_800,
                pane,
                target: "alice@db-prod-7.example.net".into(),
                end: crate::failures::End::NotStarted(format!("ssh: connect to host {SAMPLE}")),
                tail: vec![SAMPLE.into()],
                group: None,
            });
            let _ = app.open_failures(None);
            single(true)
        }
        Modal::Tunnels => {
            app.settings.tunnels.list.push(tunnel());
            let _ = app.open_tunnel_list(None);
            single(true)
        }
        Modal::EvidenceLogs => {
            let _ = app.open_evidence_logs();
            let card = app.w.evidence_logs.as_mut().expect("open");
            card.host = "bastion".into();
            card.listing =
                crate::modules::case::evidence_list::Listing::Ready(std::sync::Arc::new(vec![
                    crate::modules::case::evidence::store::Summary {
                        path: "/logs/alice-bastion.log".into(),
                        kind: crate::modules::case::evidence::format::LogKind::Evidence,
                        header: crate::modules::case::evidence::format::Header {
                            started: Some(1_798_156_800_000),
                            pane: Some(SAMPLE.into()),
                            host: Some("db-prod-7.example.net".into()),
                            user: Some("alice".into()),
                            patina: None,
                        },
                        ended: None,
                        size: 2048,
                        modified: 1_798_156_800_000,
                        running: false,
                    },
                ]));
            single(true)
        }
        Modal::Table => {
            let output = "user,host,mail\r\nalice,db-prod-7.example.net,bob@example.org\r\n\
                          carol,bastion,token=hunter2\r\n";
            let text = blocks::tests::command_output("who --long", output, 0);
            blocks::tests::feed_session(&app.focused().session, &text);
            blocks::tests::feed_session(&app.focused().session, "\x1b]133;A\x07$ \x1b]133;B\x07");
            let finished = app.focused().session.take_finished();
            let block = finished.last().expect("a block").block.id;
            let _ = app.open_table(BlockRef { pane, block });
            single(true)
        }
        Modal::SecretCard => {
            use crate::modules::secrets::vault::{
                Approval, NewEntry, SecondFactor, SecretName, SecretValue,
            };
            let dir = crate::test_dir::TempDir::new();
            let path = dir.join("vault");
            let password = SecretValue::new(b"correct horse battery");
            let vault =
                crate::modules::secrets::vault::Vault::create(&path, &password, SecondFactor::None)
                    .expect("a vault");
            app.secrets = crate::modules::secrets::vault::Secrets::new(Some(path));
            app.secrets.opened(vault);
            let entry = NewEntry {
                value: SecretValue::new(b"token=hunter2"),
                user: Some("alice".into()),
                note: SAMPLE.into(),
                approval: Approval::Confirm,
                used_in: vec![
                    "bob@example.org".into(),
                    "10.20.30.40".into(),
                    "bastion".into(),
                ],
            };
            let name = SecretName::new("db-prod-7.example.net").expect("a name");
            app.secrets.vault_mut().unwrap().put(name, entry).unwrap();
            let _ = app.run_palette_command(crate::palette_entries::Command::Secrets(
                crate::modules::secrets::app::Cmd::Show("db-prod-7.example.net".into()),
            ));
            single(true)
        }
        Modal::OutDiff => {
            use crate::outdiff_card::{Source, State};
            let source = |line: &str| Source {
                command: format!("ssh {SAMPLE}"),
                pane: SAMPLE.into(),
                host: Some("db-prod-7.example.net".into()),
                text: format!("same\n{line} {SAMPLE}\n"),
                cut: false,
            };
            app.w.outdiff = Some(State::new(source("left"), source("right")));
            single(true)
        }
        Modal::Decoder => {
            use crate::modules::soc::decoder::Decoder;
            use crate::modules::soc::decoder_card::{Msg, State};
            use crate::plugin::file::encode_base64;
            let (input, decoder) = match variant {
                // The sample in base64, decoded.
                0 => (encode_base64(SAMPLE.as_bytes()), Some(Decoder::Base64)),
                // The sample in a JWT's payload.
                1 => (
                    format!(
                        "{}.{}.c2ln",
                        encode_base64(br#"{"alg":"HS256"}"#).trim_end_matches('='),
                        encode_base64(format!("{{\"sub\":\"{SAMPLE}\"}}").as_bytes())
                            .trim_end_matches('=')
                            .replace('+', "-")
                            .replace('/', "_")
                    ),
                    Some(Decoder::Jwt),
                ),
                // The sample itself, not decoded yet.
                2 => (SAMPLE.to_owned(), None),
                _ => return None,
            };
            let mut state = State::new(&input);
            if let Some(decoder) = decoder {
                state.apply(&Msg::Decode(decoder));
                assert_eq!(state.error, None, "{variant}");
            }
            app.w.decoder = Some(state);
            Some(true)
        }
        Modal::Iocs => {
            use crate::modules::soc::iocs_card::{Enricher, Msg, State};
            use crate::plugin::enrich::{Enrichment, Verdict};
            if variant > 2 {
                return None;
            }
            // Scanning, then the sample's values (defanged in variant 2) with a plugin's text.
            let mut state = State::scanning(SAMPLE.to_owned(), 1, format!("~/{SAMPLE}.txt"));
            if variant > 0 {
                state.apply(&Msg::Scanned(
                    1,
                    std::sync::Arc::new(crate::modules::soc::iocs::find(SAMPLE)),
                ));
                state.apply(&Msg::Defang(variant == 2));
                state.apply(&Msg::TickAll(true));
                state.enrichers = vec![Enricher {
                    name: "intel".into(),
                    title: SAMPLE.to_owned(),
                }];
                state.enriched.insert(
                    "10.20.30.40".into(),
                    (
                        SAMPLE.to_owned(),
                        Enrichment {
                            value: "10.20.30.40".into(),
                            verdict: Verdict::Suspicious,
                            text: Some(SAMPLE.to_owned()),
                            link: Some("https://intel.example.com/x".into()),
                        },
                    ),
                );
                state.note = Some((SAMPLE.to_owned(), false));
            }
            app.w.iocs = Some(state);
            Some(true)
        }
        Modal::Case => open_case(app, variant),
        Modal::Timeline => {
            use crate::modules::soc::timeline::{Event, Kind, Source};
            if variant > 0 {
                return None;
            }
            let _ = app.open_timeline();
            let card = app.w.timeline.as_mut().expect("open");
            let event = Event {
                at: 1_798_192_800_000,
                kind: Kind::Command,
                label: SAMPLE.into(),
                pane: SAMPLE.into(),
                host: "db-prod-7.example.net".into(),
                user: "alice".into(),
                text: format!("ssh {SAMPLE}"),
                exit: Some(1),
                millis: Some(10),
                source: Source::Block { pane, block: 1 },
                logged: true,
            };
            card.set_events(std::sync::Arc::new(vec![event]), std::sync::Arc::default());
            card.in_case = vec![true];
            card.cursor = Some(0);
            card.notice = Some((SAMPLE.into(), true));
            Some(true)
        }
        Modal::Triage => {
            use crate::modules::soc::triage::{self, Loaded, Problem, Refused};
            use crate::modules::soc::triage_card::{Run, Stage, State, Status, Target};
            let text = format!(
                "name = \"{SAMPLE}\"\ndescription = \"{SAMPLE}\"\ncommands = [\"ls /home/alice\", \"ss -tn dst 10.20.30.40\"]"
            );
            let set = triage::parse("sample", &text, false, &[]).expect("set");
            let loaded = Loaded {
                sets: vec![set.clone()],
                refused: vec![Refused {
                    file: format!("{SAMPLE}.toml"),
                    problems: vec![Problem::NoName],
                }],
            };
            let target = Target {
                pane,
                label: SAMPLE.into(),
                host: "db-prod-7.example.net".into(),
                live: true,
                recording: false,
            };
            let mut card = State::new(loaded, vec![target.clone()], 0);
            card.case = Some(SAMPLE.into());
            match variant {
                0 => {}
                1 => {
                    card.stage = Stage::Approve;
                    card.notice = Some(SAMPLE.into());
                }
                2 => {
                    card.stage = Stage::Running;
                    card.run = Some(Run {
                        id: 1,
                        set,
                        target,
                        steps: vec![
                            Status::Done {
                                exit: Some(0),
                                millis: Some(5),
                                bytes: 10,
                                cut: false,
                            },
                            Status::Running,
                        ],
                        current: Some(1),
                        block: Some(1),
                        waits: 1,
                        to_case: 2,
                        ended: Some(SAMPLE.into()),
                    });
                }
                _ => return None,
            }
            app.w.triage = Some(card);
            Some(true)
        }
        Modal::DropCard => {
            use crate::dnd_app::{Card, Item, Outcome, Stage};
            let stage = match variant {
                0 => Stage::Ready,
                1 => Stage::Uploading,
                2 => Stage::Asking,
                _ => return None,
            };
            let item = |name: String, outcome| Item {
                upload: crate::dnd::Upload {
                    path: format!("/home/alice/{name}").into(),
                    name,
                    size: 1234,
                },
                outcome,
            };
            let mut card = Card::sample(
                pane,
                crate::connection::Launch {
                    host: "db-prod-7.example.net".into(),
                    user: Some("alice".into()),
                    connect: crate::hosts::Connect::Ssh,
                },
                vec![
                    item(format!("{SAMPLE}.log"), None),
                    item(format!("{SAMPLE}.txt"), Some(Outcome::Exists)),
                    item(
                        format!("notes {SAMPLE}"),
                        Some(Outcome::Failed(format!("no space on {SAMPLE}"))),
                    ),
                ],
                stage,
            );
            card.folder = format!("/srv/{SAMPLE}");
            card.error = Some(format!("cannot reach {SAMPLE}"));
            app.w.dnd.card = Some(card);
            Some(true)
        }
        Modal::PluginFile => {
            use crate::plugin::file::{Ask, Request};
            let ask = match variant {
                0 => Ask::Save {
                    name: format!("{SAMPLE}.json"),
                    content: vec![b'x'; 10],
                },
                1 => Ask::Open {
                    extensions: vec!["json".into()],
                    max_bytes: 1 << 20,
                    binary: false,
                },
                _ => return None,
            };
            let mut dialog = crate::plugin_app::file::Dialog::new(
                "demo",
                Default::default(),
                "Demo",
                None,
                Request { ask, state: None },
            );
            dialog.typed = format!("/home/{SAMPLE}/x.json");
            dialog.error = Some(format!("cannot write {SAMPLE}"));
            dialog.entries = vec![(SAMPLE.to_owned(), true), (format!("{SAMPLE}.json"), false)];
            app.w.plugin_file = Some(dialog);
            Some(true)
        }
        Modal::Docs => {
            use crate::modules::ai::docs_card::{Ask, Msg, Setup, Stage};
            if variant > 3 {
                return None;
            }
            let _ = app.update(crate::Message::Docs(Msg::Open(Some(target))));
            let _ = app.update(crate::Message::Docs(Msg::ShowSent(true)));
            let card = app.w.docs.as_deref_mut().expect("open");
            card.title = SAMPLE.into();
            match variant {
                0 => {}
                1 => {
                    card.set_result(&format!("# Log in to {SAMPLE}\n\n```sh\nssh {SAMPLE}\n"));
                    card.path = format!("/home/alice/{SAMPLE}.md");
                    card.setup = Some(Setup {
                        url: "https://db-prod-7.example.net".into(),
                        book: "7".into(),
                        token_id: "alice".into(),
                        ..Setup::default()
                    });
                    card.ask = Some(Ask::Upload {
                        base: "https://db-prod-7.example.net".into(),
                        title: SAMPLE.into(),
                    });
                }
                3 => {
                    card.set_result(&format!("# Log in to {SAMPLE}\n\n```sh\nssh {SAMPLE}\n"));
                    card.path = format!("/home/alice/{SAMPLE}.xhtml");
                    card.confluence_setup = Some(crate::modules::ai::docs_confluence::Setup {
                        url: "https://db-prod-7.example.net/wiki".into(),
                        space: SAMPLE.into(),
                        parent: "7".into(),
                        email: "alice@db-prod-7.example.net".into(),
                        ..Default::default()
                    });
                    card.ask = Some(Ask::ConfluenceUpload {
                        base: "https://db-prod-7.example.net/wiki".into(),
                        space: SAMPLE.into(),
                        title: SAMPLE.into(),
                    });
                }
                _ => {
                    card.stage = Stage::Waiting(format!("# Log in to {SAMPLE}"));
                    card.provider = "alice".into();
                }
            }
            Some(true)
        }
        Modal::HostDialog => {
            let list = crate::hosts::lists::HostList {
                name: "alice".into(),
                user: crate::hosts::lists::ListUser::Other("alice".into()),
                hosts: vec![
                    crate::hosts::lists::ListHost::from_entry("db-prod-7.example.net"),
                    crate::hosts::lists::ListHost::from_entry("alice@10.20.30.40"),
                ],
                device_only: false,
            };
            app.w.host_dialog = Some(crate::hostdialog::State::with_list(
                vec!["alice".into()],
                &list,
            ));
            single(true)
        }
        Modal::SnippetCard => {
            let mut values = std::collections::HashMap::new();
            values.insert("port".to_owned(), "10.20.30.40".to_owned());
            app.w.snippet_card = Some(crate::snippet_card::State::new(snippet(), Some(&values)));
            single(true)
        }
        Modal::Watch => match variant {
            0 => {
                let _ = app.open_watch(pane);
                Some(true)
            }
            1 => {
                let now = std::time::Instant::now();
                let mut watch = crate::watch::Watch::new(
                    format!("ping {SAMPLE}"),
                    std::time::Duration::from_secs(2),
                    false,
                    None,
                    now,
                );
                for output in [format!("{SAMPLE}\n"), format!("{SAMPLE} again\n")] {
                    watch.sent(1, now);
                    watch.finished(Some(0), output, false, std::time::SystemTime::now());
                }
                app.watches.insert(pane, watch);
                let _ = app.watch_message(crate::watch_app::Msg::Show(pane));
                Some(true)
            }
            _ => None,
        },
        Modal::RunbookCard => {
            let mut remembered = std::collections::BTreeMap::new();
            remembered.insert("host".to_owned(), "bastion".to_owned());
            app.w.runbooks.card = Some(crate::runbook_card::State::new(
                "alice".into(),
                (1, 1),
                crate::runbook::Step {
                    code: format!("ssh {SAMPLE} {{{{host}}}}"),
                    lang: "sh".into(),
                    variables: vec!["host".into()],
                },
                &remembered,
                vec![crate::runbook_card::Target {
                    pane,
                    label: "alice@bastion".into(),
                    reach: 1,
                }],
                0,
            ));
            single(true)
        }
        Modal::BroadcastCard => match variant {
            0 => {
                app.w.broadcast_card = Some(crate::modules::broadcast::app::Card::Save(
                    crate::modules::broadcast::save::SaveCard::new(
                        &["db-prod-7.example.net".into(), "alice@bastion".into()],
                        &["10.20.30.*".into()],
                        0,
                        vec!["alice".into()],
                    ),
                ));
                Some(true)
            }
            1 => {
                use crate::compare::{Group, Member, Outcome};
                let member = Member {
                    pane,
                    label: "alice@bastion".into(),
                };
                app.compare.outcome = Some(std::sync::Arc::new(Outcome {
                    run: 1,
                    command: format!("ping {SAMPLE}"),
                    at_unix: 1_798_156_800,
                    options: crate::compare::Options::default(),
                    panes: Vec::new(),
                    groups: vec![Group {
                        letter: "A".into(),
                        members: vec![member],
                        excerpt: vec![SAMPLE.into()],
                        lines: 1,
                        first_diff: None,
                        truncated: false,
                    }],
                    special: Vec::new(),
                }));
                app.w.broadcast_card = Some(crate::modules::broadcast::app::Card::Result(
                    crate::compare_card::State::at(None, false),
                ));
                Some(true)
            }
            _ => None,
        },
        Modal::ClickMode => {
            app.focused_mut().name = Some(SAMPLE.into());
            app.start_click_mode(crate::modules::broadcast::pick::Clicks {
                chosen: [pane].into(),
                editing: None,
            });
            single(true)
        }
        Modal::Picker => {
            let mut picker = crate::picker::Picker::new();
            let load = picker.load_id;
            let (mut hosts, _, extras) = plugin_host();
            hosts.extend([
                host("bastion", Some("alice")),
                host("db-prod-7.example.net", None),
                host("10.20.30.40", None),
            ]);
            picker.loaded(load, Ok((hosts, Vec::new(), extras)));
            app.w.picker = Some(picker);
            single(true)
        }
        Modal::BroadcastPick => {
            app.w.broadcast_pick = Some(crate::modules::broadcast::pick::State::new(
                vec![crate::modules::broadcast::pick::PickRow {
                    pane,
                    place: "1: alice".into(),
                    name: SAMPLE.into(),
                    user_host: "alice@bastion".into(),
                    facts: crate::modules::broadcast::filter::Facts {
                        name: SAMPLE.into(),
                        hosts: vec!["bastion".into()],
                        live: false,
                        labels: Vec::new(),
                    },
                    checked: true,
                }],
                None,
            ));
            single(true)
        }
        Modal::Palette => {
            app.settings.tunnels.list.push(tunnel());
            app.settings.snippets.list.push(snippet());
            let _ = app.open_palette(None);
            if let Some(palette) = app.w.palette.as_mut() {
                palette.set_query("alice".into());
            }
            single(true)
        }
        Modal::AllSearch => {
            let _ = app.toggle_all_search();
            let state = app.w.all_search.as_mut().expect("open");
            let generation = state.set_query("bastion").expect("a search");
            let latest = std::sync::Arc::clone(&state.generation);
            let results = crate::allsearch::search(
                app.all_search_targets(),
                "bastion",
                false,
                generation,
                &latest,
            )
            .expect("results");
            app.all_search_done(Some(std::sync::Arc::new(results)));
            single(true)
        }
        Modal::Jobs => {
            app.w.jobs = Some(crate::jobs::State::new(
                vec![crate::jobs::Job {
                    pane,
                    started: std::time::Instant::now(),
                    command: format!("ping {SAMPLE}"),
                    place: "1: alice".into(),
                    host: Some("db-prod-7.example.net".into()),
                }],
                std::time::Duration::ZERO,
            ));
            single(true)
        }
        Modal::PasteConfirm => {
            app.w.pending_paste = Some(broadcast::PendingPaste {
                source: pane,
                text: format!("{SAMPLE}\n{SAMPLE}\n"),
                targets: vec![pane],
                snippet: None,
                editor: false,
            });
            // It counts the lines and panes; the text itself is not shown.
            single(false)
        }
    }
}

/// The case card: its list of case files, the fields of a new case, an open case.
fn open_case(app: &mut App, variant: usize) -> Option<bool> {
    use crate::modules::case::app::Event;
    use crate::modules::case::card::Mode;
    use crate::modules::case::file::{store, Draft, Kind};
    let dir = crate::test_dir::TempDir::new();
    app.settings.recording.folder = dir.path().display().to_string();
    let folder = store::folder(dir.path());
    let (path, case) = store::create(
        &folder,
        "INC-7",
        &format!("Login of {SAMPLE}"),
        1_798_192_800_000,
    )
    .expect("created");
    match variant {
        0 => {
            let _ = app.open_case_card(Some(Mode::List));
            let summaries = store::list(&folder).expect("listed");
            let card = app.w.case_card.as_mut().expect("open");
            card.listing =
                crate::modules::case::card::Listing::Ready(std::sync::Arc::new(summaries));
        }
        1 => {
            let _ = app.open_case_card(Some(Mode::New));
            let card = app.w.case_card.as_mut().expect("open");
            card.title = SAMPLE.into();
            card.id = "alice".into();
        }
        2 => {
            let _ = app.open_case_card(None);
            let _ = app.case_event(Event::Created(Ok((
                path.clone(),
                std::sync::Arc::new(case),
            ))));
            let draft = Draft {
                kind: Some(Kind::Note),
                text: SAMPLE.into(),
                ..Draft::default()
            };
            let case = store::append(&path, &draft, 1_798_192_900_000).expect("added");
            let _ = app.case_event(Event::Appended {
                path,
                added: 1,
                case: Some(std::sync::Arc::new(case)),
                error: None,
            });
        }
        _ => return None,
    }
    // The folder goes with the test (the card only shows what it read).
    std::mem::forget(dir);
    Some(true)
}

/// Opens variant `variant` of `panel` with the sample; `None` once there are no more.
fn open_panel(app: &mut App, panel: Panel, variant: usize) -> Option<()> {
    use crate::sidebar::Msg as Sidebar;
    let launch = crate::connection::Launch {
        host: "db-prod-7.example.net".into(),
        user: Some("alice".into()),
        connect: crate::hosts::Connect::Ssh,
    };
    match (panel, variant) {
        (Panel::Runbooks, 0) => {
            let _ = app.toggle_sidebar(panel);
            app.w.runbooks.entries = vec![crate::runbook::Entry {
                name: "alice on bastion".into(),
                path: "/runbooks/alice.md".into(),
            }];
        }
        (Panel::Runbooks, 1) => {
            let _ = app.toggle_sidebar(panel);
            let text = format!("# Restart {SAMPLE}\n\nLog in:\n\n```sh\nssh {SAMPLE}\n```\n");
            app.w.runbooks.open = Some(crate::runbooks_app::Open {
                entry: crate::runbook::Entry {
                    name: "alice".into(),
                    path: "/runbooks/alice.md".into(),
                },
                book: crate::runbook::parse(&text),
                values: std::collections::BTreeMap::new(),
            });
        }
        (Panel::Hosts, 0) => {
            let _ = app.toggle_sidebar(panel);
            let id = app.w.cockpit.loading.expect("a load runs");
            let (mut hosts, _, extras) = plugin_host();
            hosts.extend([
                host("bastion", Some("alice")),
                host("db-prod-7.example.net", None),
                host("10.20.30.40", Some("alice")),
            ]);
            let message = crate::cockpit_app::Msg::Loaded(id, Ok((hosts, Vec::new(), extras)));
            let _ = app.update(crate::Message::Sidebar(Sidebar::Hosts(message)));
        }
        (Panel::Files, 0) => {
            app.focused_mut().launch = Some(launch);
            let _ = app.toggle_sidebar(panel);
        }
        (Panel::Files, 1) => {
            let _ = app.toggle_sidebar(panel);
            let files = &mut app.w.files;
            files.at = Some(crate::modules::files::app::At {
                launch: Some(launch),
                dir: "/home/alice/10.20.30.40".into(),
            });
            files.listing.entries = vec![crate::sftp::Entry {
                name: "bob@example.org.txt".into(),
                kind: crate::sftp::Kind::File,
                size: Some(12),
            }];
        }
        (Panel::Ai, 0 | 1) => {
            use crate::modules::ai::context::{Attachment, Source, Turn, TurnState};
            let _ = app.toggle_sidebar(panel);
            let pane = app.focused().id;
            let attachment = |text: String| Attachment {
                pane,
                source: Source::Selection,
                text,
                cut: false,
                level: None,
                suspicious: false,
            };
            app.w.ai.question = format!("why does {SAMPLE} fail?");
            app.w.ai.chat.pending = vec![attachment(format!("ping {SAMPLE}"))];
            app.w.ai.chat.turns = vec![Turn {
                question: format!("what is {SAMPLE}?"),
                attachments: vec![attachment(format!("ssh {SAMPLE}"))],
                pane: Some(pane),
                answer: format!("Try:\n\n```sh\nssh {SAMPLE}\n```\n"),
                state: TurnState::Answered {
                    commands: vec![format!("ssh {SAMPLE}")],
                    refused: 0,
                    cut: false,
                },
                level: Some("secret".into()),
                redacted: 2,
            }];
            if variant == 1 {
                // Classification levels on: the panel offers the pane's level.
                app.ai.levels.on = true;
                app.ai.pane_levels.insert(pane, "internal".into());
                app.w.ai.level_pane = Some(pane);
            }
        }
        (Panel::Agent, 0) => {
            app.w.agent.folder = "/home/alice/10.20.30.40".into();
            app.w.agent.input = format!("why does {SAMPLE} fail?");
            // The panes to tick show their names.
            app.w.agent.reach = crate::modules::ai::agent::Reach::Several;
            app.w.agent.chosen = vec![app.focused().id];
            let _ = app.toggle_sidebar(panel);
        }
        (Panel::Agent, 1) => {
            use crate::modules::ai::agent::{
                folder, readonly, Output, Phase, Proposal, ProposalState,
            };
            use crate::modules::ai::agent::{ReplyState, Run, Step, Target};
            let _ = app.toggle_sidebar(panel);
            let dir = crate::test_dir::TempDir::new();
            let root = dir.join("10.20.30.40");
            std::fs::create_dir_all(&root).expect("a folder");
            let proposal = |command: String, verdict, state| {
                Step::Proposal(Proposal {
                    command,
                    verdict,
                    state,
                    target: 1,
                    auto: false,
                    block: None,
                })
            };
            app.w.agent.input = format!("and {SAMPLE}?");
            app.w.agent.notice = Some(format!("Not sent: {SAMPLE}"));
            app.w.agent.run = Some(Run {
                id: 0,
                task: format!("analyse {SAMPLE}"),
                folder: Some(folder::Folder::open(&root.to_string_lossy()).expect("open")),
                targets: vec![
                    Target {
                        pane: app.focused().id,
                        label: "alice@bastion".into(),
                        remote: true,
                    },
                    Target {
                        pane: app.focused().id,
                        label: format!("{SAMPLE}.example.org"),
                        remote: true,
                    },
                ],
                provider: "p1".into(),
                provider_label: "bastion/llama3".into(),
                messages: Vec::new(),
                steps: vec![
                    Step::Listed {
                        files: 3,
                        cut: true,
                    },
                    Step::Read {
                        path: format!("{SAMPLE}.log"),
                        result: Ok((12, 40)),
                    },
                    Step::Read {
                        path: format!("{SAMPLE}.txt"),
                        result: Err(format!("missing {SAMPLE}")),
                    },
                    Step::Sent { bytes: 1234 },
                    Step::Reply {
                        text: format!("Look at {SAMPLE}"),
                        state: ReplyState::Done,
                    },
                    Step::Reply {
                        text: String::new(),
                        state: ReplyState::Failed(format!("refused by {SAMPLE}")),
                    },
                    proposal(format!("grep {SAMPLE} a.log"), Ok(()), ProposalState::Open),
                    proposal(
                        format!("rm {SAMPLE}"),
                        Err(readonly::Refusal::NotListed(SAMPLE.into())),
                        ProposalState::Open,
                    ),
                    proposal(
                        format!("cat {SAMPLE}"),
                        Ok(()),
                        ProposalState::Ran {
                            output: Some(Output {
                                text: SAMPLE.into(),
                                exit: Some(0),
                                level: None,
                            }),
                        },
                    ),
                    proposal(
                        format!("ls {SAMPLE}"),
                        Ok(()),
                        ProposalState::NotSent(format!("gone {SAMPLE}")),
                    ),
                    Step::Message(format!("check {SAMPLE}")),
                    Step::Note(format!("note {SAMPLE}")),
                ],
                phase: Phase::Idle,
                rounds: 1,
                files_read: 1,
                file_bytes: 12,
                sent: 1200,
                received: 300,
                suspect: false,
                levels: Vec::new(),
            });
            // The folder goes with the test (the panel only shows its path).
            std::mem::forget(dir);
        }
        (Panel::Search, 0) => {
            use crate::search_index::Kind;
            use crate::semsearch::{Hit, Target};
            let _ = app.toggle_sidebar(panel);
            let hit = |kind, source: &str, text: String| Hit {
                kind,
                source: source.to_owned(),
                at: 1_798_156_800_000,
                score: 0.9,
                text,
                target: Target::History(format!("ssh {SAMPLE}")),
                hosts: Vec::new(),
                users: Vec::new(),
            };
            let search = &mut app.w.search;
            search.query = format!("when did {SAMPLE} fail?");
            search.notice = Some(format!("no answer from {SAMPLE}"));
            search.results = vec![
                hit(
                    Kind::History,
                    "db-prod-7.example.net",
                    format!("ssh {SAMPLE}"),
                ),
                hit(
                    Kind::Evidence,
                    "db-prod-7.example.net",
                    format!("$ ping {SAMPLE}\n{SAMPLE}"),
                ),
                hit(Kind::Case, "INC-1 · alice on bastion", SAMPLE.to_owned()),
            ];
        }
        (Panel::Plugin, 0) => crate::plugin_panel_app::tests::show_sample(app, SAMPLE),
        (Panel::Plugin, 1) => crate::plugin_panel_app::tests::show_sample_4(app, SAMPLE),
        (Panel::Plugin, 2) => crate::plugin_layout_view::tests::show_sample(app, SAMPLE),
        (Panel::Remote, 0) => crate::remote::share::app::tests::show_sample(app, SAMPLE),
        _ => return None,
    }
    Some(())
}

#[test]
fn presentation_mode_masks_every_card_and_panel() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    // The window alone shows none of the sample: what shows below comes from what is open.
    let (app, _) = app_with_sample();
    let base = shown(&app);
    assert!(leaks(&base).is_empty(), "{:#?}", leaks(&base));
    for modal in Modal::KEY_ORDER {
        for variant in 0.. {
            let (mut app, target) = app_with_sample();
            let Some(data) = open_modal(&mut app, target, modal, variant) else {
                assert!(variant > 0, "{modal:?} is not opened here");
                break;
            };
            assert!(app.is_open(modal), "{modal:?} {variant} did not open");
            check(&mut app, &format!("{modal:?} {variant}"), data);
        }
    }
    for panel in PANELS {
        // A new panel does not compile here until it is listed in `PANELS`.
        match panel {
            Panel::Runbooks
            | Panel::Hosts
            | Panel::Files
            | Panel::Ai
            | Panel::Agent
            | Panel::Search
            | Panel::Plugin
            | Panel::Remote => {}
        }
        for variant in 0.. {
            let (mut app, _) = app_with_sample();
            if open_panel(&mut app, panel, variant).is_none() {
                assert!(variant > 0, "{panel:?} is not opened here");
                break;
            }
            assert!(
                app.w.sidebar.shows(panel),
                "{panel:?} {variant} did not open"
            );
            check(&mut app, &format!("{panel:?} {variant}"), true);
        }
    }
}

/// A surface outside the cards: how it is opened, whether it shows sample data.
type Surface = (&'static str, fn(&mut App, BlockRef) -> bool);

#[test]
fn presentation_mode_masks_bars_headers_menus_and_notices() {
    use crate::view::ViewEvent;
    crate::i18n::set_language(crate::i18n::Lang::En);
    let surfaces: [Surface; 20] = [
        ("notice", |app, _| {
            app.show_toast(format!("Command finished in {SAMPLE}"));
            true
        }),
        ("notice bar", |app, _| {
            app.notices.push(format!("Config: {SAMPLE}"));
            true
        }),
        ("plugin notice", |app, _| {
            app.w.toast = Some(crate::toast::Toast {
                text: format!("Alarm on {SAMPLE}"),
                until: std::time::Instant::now() + std::time::Duration::from_secs(60),
                action: None,
                plugin: Some(Box::new(crate::plugin_display::ToastNotice {
                    plugin: "alarms".into(),
                    title: SAMPLE.into(),
                    level: crate::plugin::display::Level::Warning,
                    action: Some((
                        "Show".into(),
                        crate::plugin::display::Click::Command("show".into()),
                    )),
                })),
            });
            true
        }),
        ("plugin header element", |app, _| {
            app.w.window_width = 3000.0;
            app.w.plugin_items = vec![crate::plugin_display::HeaderItem {
                plugin: "alarms".into(),
                text: SAMPLE.into(),
                text_chars: crate::plugin_display::ITEM_CHARS,
                icon: Some(crate::icons::Glyph::Bell),
                tone: crate::plugin::display::Tone::Error,
                tip: format!("Plugin: Alarms\n{SAMPLE}"),
                tip_chars: crate::plugin::display::MAX_TIP_CHARS,
                clickable: true,
                counters: Vec::new(),
                color: None,
            }];
            true
        }),
        ("plugin header bar entry", |app, _| {
            app.w.window_width = 3000.0;
            app.w.plugin_items = vec![crate::plugin_display::HeaderItem {
                plugin: "alarms".into(),
                text: SAMPLE.into(),
                text_chars: crate::plugin::extend::MAX_STATUS_CHARS,
                icon: None,
                tone: crate::plugin::display::Tone::Warning,
                tip: format!("Plugin: Alarms\n{SAMPLE}"),
                tip_chars: crate::plugin::display::MAX_TIP_CHARS,
                clickable: false,
                counters: Vec::new(),
                color: None,
            }];
            true
        }),
        ("crash notice", |app, _| {
            app.crash_hint = Some("/home/alice/bastion/crash.txt".into());
            true
        }),
        ("pane header", |app, _| {
            app.focused_mut().name = Some(SAMPLE.into());
            true
        }),
        ("VPN pill", |app, _| {
            app.focused_mut().vpn = Some(crate::vpn_app::PaneVpn::failed(
                "alice bastion",
                &format!("no answer from {SAMPLE}"),
            ));
            true
        }),
        ("connection bar", |app, _| {
            let pane = app.focused_mut();
            pane.launch = Some(crate::connection::Launch {
                host: "db-prod-7.example.net".into(),
                user: Some("alice".into()),
                connect: crate::hosts::Connect::Ssh,
            });
            pane.status = crate::connection::Status::Disconnected;
            true
        }),
        ("watch bar", |app, target| {
            let watch = crate::watch::Watch::new(
                format!("ping {SAMPLE}"),
                std::time::Duration::from_secs(2),
                false,
                None,
                std::time::Instant::now(),
            );
            app.watches.insert(target.pane, watch);
            true
        }),
        ("block header", |app, target| {
            app.focused_mut().blocks.hover = Some(target.block);
            // Its time, duration and exit code; the command is the terminal's.
            false
        }),
        ("input line", |app, _| {
            let _ = app.toggle_input_line();
            if let Some(line) = app.tab_mut().input_line.as_mut() {
                line.value = format!("ssh {SAMPLE}");
            }
            true
        }),
        ("search bar", |app, _| {
            let _ = app.open_search();
            if let Some(search) = app.focused_mut().search.as_mut() {
                search.query = "bob@example.org".into();
            }
            true
        }),
        ("input editor", |app, target| {
            let _ = app.toggle_editor(target.pane);
            // Its field draws what is masked invisible (see `present_view::Hide`); the walk
            // does not see an editor's text, so only the rest of the bar counts here.
            false
        }),
        ("context menu", |app, target| {
            let _ = app.update(crate::Message::View(
                target.pane,
                ViewEvent::ContextMenu {
                    position: iced::Point::new(10.0, 20.0),
                    block: Some(target.block),
                },
            ));
            false
        }),
        ("tab menu", |app, _| {
            let first = app.w.key;
            let _ = app.open_window_for_test();
            app.w.tabs[0].name = Some(SAMPLE.into());
            app.make_acting(first);
            let tab = app.tab().id;
            app.open_tab_menu(tab);
            true
        }),
        ("profile menu", |app, _| {
            app.open_profile_menu();
            false
        }),
        ("broadcast menu", |app, _| {
            let _ = app.open_broadcast_menu();
            false
        }),
        ("presentation menu", |app, _| {
            let _ = app.present_open_menu();
            false
        }),
        ("plugin view in a pane", |app, _| {
            crate::plugin_view_app::tests::show_sample_in_pane(app, SAMPLE);
            true
        }),
    ];
    for (what, open) in surfaces {
        let (mut app, target) = app_with_sample();
        let data = open(&mut app, target);
        check(&mut app, what, data);
    }
}

/// The items of a `use` list (`a, b::{c, d}, e`) at its top level.
fn use_items(list: &str) -> Vec<String> {
    let (mut items, mut depth, mut item) = (Vec::new(), 0, String::new());
    for c in list.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                items.push(std::mem::take(&mut item).trim().to_owned());
                continue;
            }
            _ => {}
        }
        item.push(c);
    }
    items.push(item.trim().to_owned());
    items
}

/// The direct uses of iced's text widgets in `code` (they would show unmasked text).
fn direct_uses(code: &str) -> Vec<String> {
    const NAMES: [&str; 3] = ["text", "text_input", "span"];
    let mut found = Vec::new();
    for (at, _) in code.match_indices("use iced::widget::") {
        let rest = &code[at + "use iced::widget::".len()..];
        let list = &rest[..rest.find(';').unwrap_or(rest.len())];
        let list = list
            .strip_prefix('{')
            .and_then(|l| l.strip_suffix('}'))
            .unwrap_or(list);
        found.extend(
            use_items(list)
                .into_iter()
                .filter(|item| NAMES.contains(&item.as_str())),
        );
    }
    for name in NAMES {
        let call = format!("widget::{name}(");
        for (at, _) in code.match_indices(&call) {
            let before = &code[..at];
            if !before.ends_with("present_view::") {
                found.push(call.clone());
            }
        }
    }
    found
}

#[test]
fn every_view_takes_its_text_widgets_from_here() {
    // A text built with iced's own widgets would show what presentation mode hides.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut folders = vec![root];
    let mut files = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("the sources") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs")
                || path
                    .file_name()
                    .is_some_and(|name| name == "present_view.rs" || name == "present_cover.rs")
            {
                continue;
            }
            files += 1;
            let source = std::fs::read_to_string(&path).expect("a source");
            let code = source
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or(&source);
            let found = direct_uses(code);
            assert!(
                found.is_empty(),
                "{}: {found:?} (take them from crate::present_view)",
                path.display()
            );
        }
    }
    assert!(files > 100);
    assert_eq!(
        direct_uses("use iced::widget::{button, text, text::Wrapping};\nwidget::span(x)"),
        ["text", "widget::span("]
    );
    assert!(direct_uses("crate::present_view::text(x); use iced::widget::text_editor;").is_empty());
}

/// A picture can show as much as any text: while the mode is on, the preview of an image in the
/// file browser is a box with a label instead.
#[test]
fn presentation_mode_hides_the_image_preview_of_the_file_browser() {
    crate::i18n::set_language(crate::i18n::Lang::En);
    let (mut app, _) = app_with_sample();
    let _ = app.toggle_sidebar(Panel::Files);
    app.w.files.at = Some(crate::modules::files::app::At {
        launch: None,
        dir: "/home/user".into(),
    });
    app.w.files.preview = Some(crate::modules::files::app::Shown::new(
        "photo.png".into(),
        crate::modules::files::browser::Preview::Image(crate::graphics::decode::Rgba {
            width: 2,
            height: 2,
            pixels: vec![200; 16],
        }),
    ));
    let label = crate::graphics::paint::HIDDEN_LABEL;
    assert!(crate::i18n::tests::has_german(label));
    presenting(&mut app, false);
    assert!(!shown(&app).iter().any(|text| text == label));
    presenting(&mut app, true);
    assert!(shown(&app).iter().any(|text| text == label));
    presenting(&mut app, false);
    assert!(!shown(&app).iter().any(|text| text == label));
}

/// The images in a pane (kitty graphics, Sixel) are drawn as a placeholder while the mode is
/// on, also those that came before it was turned on; turned off, they show again.
#[test]
fn presentation_mode_hides_the_images_in_the_terminal() {
    use std::time::{Duration, Instant};
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("image");
    // One colour, 64 × 64 pixels: (200, 100, 50).
    std::fs::write(&path, crate::stress::payload::kitty_zlib_image(1, 64, 64)).unwrap();
    let shell = crate::Shell::new(
        "/bin/sh".to_owned(),
        vec![
            "-c".to_owned(),
            "cat \"$0\"; exec sleep 600".to_owned(),
            path.display().to_string(),
        ],
    );
    let mut app = App::with_shell(Some(shell)).0;
    let mut painter = crate::stress::draw::Painter::new(Size::new(800.0, 600.0));
    let mut image_pixels = |app: &App| {
        app.focused().cache.clear();
        painter
            .raster(app)
            .chunks_exact(4)
            .filter(|pixel| {
                pixel[0].abs_diff(200) <= 2
                    && pixel[1].abs_diff(100) <= 2
                    && pixel[2].abs_diff(50) <= 2
            })
            .count()
    };
    // The image is decoded on its own thread.
    let until = Instant::now() + Duration::from_secs(10);
    while image_pixels(&app) == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(image_pixels(&app) > 500, "the image is drawn");
    presenting(&mut app, true);
    assert_eq!(image_pixels(&app), 0, "the image shows while presenting");
    presenting(&mut app, false);
    assert!(image_pixels(&app) > 500, "the image is drawn again");
}

/// Names only the open case file or a workspace holds (a pane closed since, a host typed into
/// a workspace) are masked too: in the case card's timeline, the workspace's host field and
/// the "Open hosts" dialog it fills.
#[test]
fn names_of_the_open_case_and_of_workspaces_are_masked() {
    use crate::modules::case::file::{store, Draft, Kind};
    crate::i18n::set_language(crate::i18n::Lang::En);
    let (mut app, _) = app_with_sample();
    let dir = crate::test_dir::TempDir::new();
    app.settings.recording.folder = dir.path().display().to_string();
    let (path, _) = store::create(
        &store::folder(dir.path()),
        "INC-9",
        "Outage",
        1_798_192_800_000,
    )
    .expect("created");
    let draft = Draft {
        kind: Some(Kind::Pane),
        pane: "pg-seven".into(),
        host: "pg-seven".into(),
        user: "carol".into(),
        ..Draft::default()
    };
    let case = store::append(&path, &draft, 1_798_192_801_000).expect("added");
    app.case = Some(crate::modules::case::card::Open {
        path,
        case: std::sync::Arc::new(case),
    });
    app.settings
        .workspaces
        .list
        .push(crate::workspaces::Workspace {
            name: "Lab".into(),
            hosts: vec!["ops@ws-gate".into()],
            ..Default::default()
        });
    let _ = app.open_case_card(None);
    let has = |app: &App, name: &str| shown(app).iter().any(|text| text.contains(name));
    presenting(&mut app, false);
    assert!(has(&app, "pg-seven"), "the timeline shows the host");
    presenting(&mut app, true);
    assert!(!has(&app, "pg-seven"), "the timeline masks the host");
    let masker = app.present_masker().expect("on");
    for name in ["pg-seven", "carol", "ws-gate", "ops"] {
        assert!(masker.text(name).contains(MASK), "{name} is masked");
    }
    presenting(&mut app, false);
}
