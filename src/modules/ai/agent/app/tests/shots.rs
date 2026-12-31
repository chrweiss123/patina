// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: the AI bar and the AI settings page in every state, both languages and both colour
//! schemes, drawn with the software renderer into `PATINA_SCREENS_DIR` (to look at; not compared).

use super::tools::no_folder;
use super::*;
use crate::i18n::Lang;
use crate::schemes::Scheme;
use crate::shots::{shot, terminal_lines};
use iced::Size;

const SIZE: Size = Size::new(1100.0, 900.0);

fn variants() -> Vec<(Lang, Scheme, String)> {
    let mut all = Vec::new();
    for (lang, l) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, s) in [(Scheme::PatinaDark, "dark"), (Scheme::PatinaLight, "light")] {
            all.push((lang, scheme, format!("{l}-{s}")));
        }
    }
    all
}

fn apply(lang: Lang, scheme: Scheme) {
    crate::i18n::set_language(lang);
    crate::colors::set_scheme(scheme);
}

fn fresh(server: &Server, dir: &TempDir, lang: Lang, scheme: Scheme) -> App {
    let mut app = app_with(server, &dir.join("state"));
    app.w.window_width = SIZE.width;
    app.w.window_height = SIZE.height;
    apply(lang, scheme);
    terminal_lines(&app);
    app
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn the_ai_bar_and_page() {
    let Some(out) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let _ = crate::view::measure_cell(14.0);
    for (lang, scheme, tag) in variants() {
        let server = Server::start();
        let dir = TempDir::new();

        // Idle: the panel before a run.
        let mut app = fresh(&server, &dir, lang, scheme);
        ui(&mut app, Msg::Open);
        ui(&mut app, Msg::Folder("/home/user/project".into()));
        shot(&app, SIZE, &out, &format!("bar-idle-{tag}"));
        ui(&mut app, Msg::Reach(Reach::Several));
        shot(&app, SIZE, &out, &format!("bar-reach-{tag}"));

        // Approval cards (reads ask first, a credential refused), a hint, a note.
        reads_ask();
        server.set_reply(PROPOSING);
        let mut app = fresh(&server, &dir, lang, scheme);
        prompt(&mut app, "make", "build-error-42\r\n");
        start(&mut app, "why is the disk full?");
        run_once(&mut app);
        if let Some(run) = app.w.agent.run.as_mut() {
            run.steps
                .push(Step::Hint("make failed in the pane (exit 2)".into()));
        }
        shot(&app, SIZE, &out, &format!("bar-approval-{tag}"));
        // Narrow bar (320 px) and the largest scale.
        app.bars.stored.width[crate::bars_store::Side::Right.index()] = Some(320);
        shot(&app, SIZE, &out, &format!("bar-approval-narrow-{tag}"));
        crate::theme::dim::with_ui_scale(200, || {
            shot(
                &app,
                Size::new(2200.0, 1800.0),
                &out,
                &format!("bar-approval-200-{tag}"),
            );
        });
        crate::theme::dim::with_ui_scale(70, || {
            shot(&app, SIZE, &out, &format!("bar-approval-70-{tag}"));
        });
        app.bars.stored.width[crate::bars_store::Side::Right.index()] = None;

        // The approval dialog of the first command.
        let df = proposal_steps(&app)[0];
        ui(&mut app, Msg::Review(df));
        shot(&app, SIZE, &out, &format!("bar-approval-dialog-{tag}"));
        key(&mut app, Named::Escape, Modifiers::empty());

        // A command ran: its output folds open.
        if let Some(proposal) = app
            .w
            .agent
            .run
            .as_mut()
            .and_then(|run| run.proposal_mut(df))
        {
            proposal.state = ProposalState::Ran {
                output: Some(Output {
                    text: "Filesystem  Size  Used Avail\n/dev/sda1    50G   48G  2G\n".into(),
                    exit: Some(0),
                    level: None,
                }),
            };
        }
        ui(&mut app, Msg::Toggle(df));
        shot(&app, SIZE, &out, &format!("bar-output-{tag}"));

        // The warning before autonomous mode, then autonomous (banner, frame, timer).
        ui(&mut app, Msg::Rights(Rights::Autonomous));
        shot(&app, SIZE, &out, &format!("bar-autonomous-warning-{tag}"));
        ui(&mut app, Msg::Autonomous(true));
        app.w.agent.autonomous_since =
            Some(std::time::SystemTime::now() - Duration::from_secs(754));
        shot(&app, SIZE, &out, &format!("bar-autonomous-{tag}"));

        // A command runs beside the pane: the running strip (reading is free again).
        crate::policy::set_text_for_test("version = 3\n");
        server.set_reply("```tool\n{\"tool\":\"run\",\"command\":\"journalctl -u nginx\"}\n```\n");
        let mut app = fresh(&server, &dir, lang, scheme);
        app.settings.agent.place = ExecPlace::Channel;
        no_folder(&mut app);
        start(&mut app, "what does nginx say?");
        run_io(&mut app);
        let jobs = std::mem::take(&mut app.ai.jobs);
        run_jobs(&mut app, jobs);
        shot(&app, SIZE, &out, &format!("bar-running-{tag}"));

        // A draft of a runbook and the offer to keep the history, as cards.
        let mut app = fresh(&server, &dir, lang, scheme);
        app.config_file.path = Some(dir.join("config").join("config.toml"));
        server.set_reply("```tool\n{\"tool\":\"write_runbook\",\"title\":\"Free disk space\",\"steps\":[{\"text\":\"Find the big directories.\",\"command\":\"du -xh /var | sort -h | tail\"}],\"tags\":[\"disk\"]}\n```\n");
        no_folder(&mut app);
        start(&mut app, "why is the disk full?");
        run_once(&mut app);
        app.ai.session_docs.offer = Some(crate::modules::ai::agent::session::Offer {
            title: "Session".into(),
            text: "text".into(),
            messages: 6,
        });
        shot(&app, SIZE, &out, &format!("bar-draft-{tag}"));
        let mut app = fresh(&server, &dir, lang, scheme);
        app.settings.agent.place = ExecPlace::Channel;
        no_folder(&mut app);
        server.set_reply("```tool\n{\"tool\":\"run\",\"command\":\"journalctl -u nginx\"}\n```\n");
        start(&mut app, "what does nginx say?");
        run_io(&mut app);
        let jobs = std::mem::take(&mut app.ai.jobs);
        run_jobs(&mut app, jobs);

        // After panic: the report stays.
        ui(&mut app, Msg::Panic);
        shot(&app, SIZE, &out, &format!("bar-panic-{tag}"));
        crate::i18n::set_language(Lang::En);
        crate::colors::set_scheme(Scheme::PatinaDark);
    }
    crate::i18n::set_language(Lang::En);
    crate::colors::set_scheme(Scheme::PatinaDark);
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn the_ai_settings_page() {
    use crate::settings_ui::{Category, State};
    let Some(out) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let _ = crate::view::measure_cell(14.0);
    for (lang, scheme, tag) in variants() {
        for (w, h) in [(1180.0, 900.0), (760.0, 700.0)] {
            let mut app = crate::test_env::app();
            apply(lang, scheme);
            app.w.window_width = w;
            app.w.window_height = h;
            let _ = app.update(crate::Message::Title(crate::titlebar::Event::OpenSettings));
            let mut dialog =
                State::with_hosts(crate::settings_hosts::State::with_paths(None, None));
            dialog.category = Category::Ai;
            // Two providers (one approved, one not yet) so the agent's cards show.
            let provider = |id: &str, name: &str, approved: bool| Provider {
                id: id.into(),
                name: name.into(),
                kind: Kind::Ollama,
                url: "http://127.0.0.1:11434".into(),
                model: "llama3:8b".into(),
                approved: approved.then(|| "http://127.0.0.1:11434".to_owned()),
            };
            dialog.modules.set_rows(app.modules.rows());
            app.settings_dialog = Some(dialog);
            app.ai.config = Config {
                enabled: true,
                providers: vec![
                    provider("p1", "Local", true),
                    provider("p2", "Bastion", false),
                ],
            };
            app.ai_page_refresh();
            app.w.anims.settle(|_| true);
            shot(
                &app,
                Size::new(w, h),
                &out,
                &format!("settings-{tag}-{w}x{h}"),
            );
            if w > 1000.0 {
                // A change waits on the confirm bar.
                let _ = app.update(crate::Message::Settings(crate::settings_ui::Message::Set(
                    crate::settings_ui::Change::AgentAutonomous(true),
                )));
                let _ = app.update(crate::Message::Settings(crate::settings_ui::Message::Set(
                    crate::settings_ui::Change::AgentReach(
                        crate::modules::ai::rights::AgentReach::All,
                    ),
                )));
                app.w.anims.settle(|_| true);
                shot(
                    &app,
                    Size::new(w, h),
                    &out,
                    &format!("settings-pending-{tag}-{w}x{h}"),
                );
            }
        }
    }
    crate::i18n::set_language(Lang::En);
    crate::colors::set_scheme(Scheme::PatinaDark);
}
