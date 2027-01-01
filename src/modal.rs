// SPDX-License-Identifier: GPL-3.0-or-later
//! The questions, dialogs and cards that take every key while they are open, in one list.
//!
//! Each of them is named once here with what it is: whether Enter and Space operate its buttons
//! (`is_dialog`), whether a paste waits for it (`blocks_paste`), its appearance animation
//! (`anim_key`). The key routing (`App::top_modal`, `App::modal_key`), `App::dialog_open`, the
//! paste guard and the animations read these instead of keeping lists of their own.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::anim;
use crate::{App, Message};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Modal {
    /// The question before protected tabs close.
    CloseConfirm,
    /// The question before a group action ends connections.
    GroupConfirm,
    /// The settings dialog (in this window).
    Settings,
    /// The file dialog of a plugin.
    FileDialog,
    /// The live host confirmation.
    RunConfirm,
    /// The question before a program's link is opened.
    LinkConfirm,
    /// The question whether a paired device may connect (remote access).
    RemoteConfirm,
    /// The approval card of a script's request for secrets.
    SecretAccess,
    /// The question card of the rights engine (a plugin, the AI or a script asks).
    RightsPrompt,
    /// The question before a snippet goes to panes it is not meant for.
    SnippetScope,
    /// The "What's new" card.
    WhatsNew,
    /// The overview of failed connections.
    Failures,
    /// The list of SSH tunnels.
    Tunnels,
    /// The card "Evidence logs".
    EvidenceLogs,
    /// The table view of a command block's output.
    Table,
    /// The secret card ("Secret details…").
    SecretCard,
    /// The comparison of two outputs.
    OutDiff,
    /// The decoder card (SOC tools).
    Decoder,
    /// The IOC card (SOC tools).
    Iocs,
    /// The card "Case file".
    Case,
    /// The card "Timeline".
    Timeline,
    /// The card "Triage sets" (approval and run).
    Triage,
    /// The card "Documentation from command blocks".
    Docs,
    /// The "Open hosts" dialog.
    HostDialog,
    /// The editor of a host's note.
    HostNote,
    /// The snippet card (placeholders).
    SnippetCard,
    /// The card of watch mode (its form or its runs).
    Watch,
    /// The confirmation before a runbook step runs.
    RunbookCard,
    /// The card of an upload of dropped files.
    DropCard,
    /// A broadcast card.
    BroadcastCard,
    /// Click mode of the broadcast selection.
    ClickMode,
    /// The host picker.
    Picker,
    /// The card that chooses the panes of a broadcast.
    BroadcastPick,
    /// The command palette.
    Palette,
    /// The search in all panes.
    AllSearch,
    /// The job overview.
    Jobs,
    /// The paste confirmation.
    PasteConfirm,
}

impl Modal {
    /// The order in which a pressed key looks for an open one (the first open one gets it).
    pub(crate) const KEY_ORDER: [Modal; 37] = [
        Modal::CloseConfirm,
        Modal::GroupConfirm,
        Modal::Settings,
        Modal::FileDialog,
        Modal::RunConfirm,
        Modal::LinkConfirm,
        Modal::RemoteConfirm,
        Modal::SecretAccess,
        Modal::RightsPrompt,
        Modal::SnippetScope,
        Modal::WhatsNew,
        Modal::Failures,
        Modal::Tunnels,
        Modal::EvidenceLogs,
        Modal::Table,
        Modal::SecretCard,
        Modal::OutDiff,
        Modal::Decoder,
        Modal::Iocs,
        Modal::Case,
        Modal::Timeline,
        Modal::Triage,
        Modal::Docs,
        Modal::HostDialog,
        Modal::HostNote,
        Modal::SnippetCard,
        Modal::Watch,
        Modal::RunbookCard,
        Modal::DropCard,
        Modal::BroadcastCard,
        Modal::ClickMode,
        Modal::Picker,
        Modal::BroadcastPick,
        Modal::Palette,
        Modal::AllSearch,
        Modal::Jobs,
        Modal::PasteConfirm,
    ];

    /// The same for a key a text field captured: the fields of the picker and the pane choice
    /// come before click mode.
    pub(crate) const FIELD_ORDER: [Modal; 37] = [
        Modal::CloseConfirm,
        Modal::GroupConfirm,
        Modal::Settings,
        Modal::FileDialog,
        Modal::RunConfirm,
        Modal::LinkConfirm,
        Modal::RemoteConfirm,
        Modal::SecretAccess,
        Modal::RightsPrompt,
        Modal::SnippetScope,
        Modal::WhatsNew,
        Modal::Failures,
        Modal::Tunnels,
        Modal::EvidenceLogs,
        Modal::Table,
        Modal::SecretCard,
        Modal::OutDiff,
        Modal::Decoder,
        Modal::Iocs,
        Modal::Case,
        Modal::Timeline,
        Modal::Triage,
        Modal::Docs,
        Modal::HostDialog,
        Modal::HostNote,
        Modal::SnippetCard,
        Modal::Watch,
        Modal::RunbookCard,
        Modal::DropCard,
        Modal::BroadcastCard,
        Modal::Picker,
        Modal::BroadcastPick,
        Modal::ClickMode,
        Modal::Palette,
        Modal::AllSearch,
        Modal::Jobs,
        Modal::PasteConfirm,
    ];

    /// A dialog or card with buttons that Enter and Space operate.
    pub(crate) fn is_dialog(self) -> bool {
        !matches!(
            self,
            Modal::ClickMode
                | Modal::Picker
                | Modal::BroadcastPick
                | Modal::Palette
                | Modal::AllSearch
                | Modal::Jobs
        )
    }

    /// While it is open, a paste reaches no shell.
    pub(crate) fn blocks_paste(self) -> bool {
        !matches!(
            self,
            Modal::Settings | Modal::RunConfirm | Modal::PasteConfirm
        )
    }

    /// The animation of its card appearing.
    pub(crate) fn anim_key(self) -> Option<anim::Key> {
        Some(match self {
            Modal::CloseConfirm => anim::Key::CloseConfirm,
            Modal::GroupConfirm => anim::Key::GroupConfirm,
            Modal::Settings => anim::Key::Settings,
            Modal::FileDialog => anim::Key::FileDialog,
            Modal::RunConfirm => anim::Key::RunConfirm,
            Modal::LinkConfirm => anim::Key::LinkConfirm,
            Modal::RemoteConfirm => anim::Key::RemoteConfirm,
            Modal::SecretAccess => anim::Key::SecretAccess,
            Modal::RightsPrompt => anim::Key::RightsPrompt,
            Modal::SnippetScope => anim::Key::SnippetScopeConfirm,
            Modal::WhatsNew => anim::Key::WhatsNew,
            Modal::Failures => anim::Key::Failures,
            Modal::Tunnels => anim::Key::Tunnels,
            Modal::EvidenceLogs => anim::Key::EvidenceLogs,
            Modal::Table => anim::Key::Table,
            Modal::SecretCard => anim::Key::SecretCard,
            Modal::OutDiff => anim::Key::OutDiff,
            Modal::Decoder => anim::Key::Decoder,
            Modal::Iocs => anim::Key::Iocs,
            Modal::Case => anim::Key::Case,
            Modal::Timeline => anim::Key::Timeline,
            Modal::Triage => anim::Key::Triage,
            Modal::Docs => anim::Key::Docs,
            Modal::HostDialog => anim::Key::HostDialog,
            Modal::HostNote => return None,
            Modal::SnippetCard => anim::Key::SnippetCard,
            Modal::Watch => anim::Key::Watch,
            Modal::RunbookCard => anim::Key::RunbookCard,
            Modal::DropCard => anim::Key::DropCard,
            Modal::BroadcastCard => anim::Key::BroadcastCard,
            Modal::ClickMode => return None,
            Modal::Picker => anim::Key::Picker,
            Modal::BroadcastPick => anim::Key::BroadcastPick,
            Modal::Palette => anim::Key::Palette,
            Modal::AllSearch => anim::Key::AllSearch,
            Modal::Jobs => anim::Key::Jobs,
            Modal::PasteConfirm => anim::Key::PasteConfirm,
        })
    }
}

impl App {
    /// Whether `modal` is open in the acting window.
    pub(crate) fn is_open(&self, modal: Modal) -> bool {
        let w = &self.w;
        match modal {
            Modal::CloseConfirm => w.pending_close.is_some(),
            Modal::GroupConfirm => w.pending_group.is_some(),
            Modal::Settings => self.settings_here(),
            Modal::FileDialog => w.file_dialog.is_some(),
            Modal::RunConfirm => w.pending_run.is_some(),
            Modal::LinkConfirm => w.link_confirm.is_some(),
            Modal::RemoteConfirm => self.remote_devices.asked.is_some(),
            Modal::SecretAccess => self.secret_access.is_open(),
            Modal::RightsPrompt => self.rights_asking(),
            Modal::SnippetScope => w.snippet_scope_confirm.is_some(),
            Modal::WhatsNew => w.whats_new.is_some(),
            Modal::Failures => w.failures.is_some(),
            Modal::Tunnels => w.tunnel_list.is_some(),
            Modal::EvidenceLogs => w.evidence_logs.is_some(),
            Modal::Table => w.table.is_some(),
            Modal::SecretCard => w.secret_card.is_some(),
            Modal::OutDiff => w.outdiff.is_some(),
            Modal::Decoder => w.decoder.is_some(),
            Modal::Iocs => w.iocs.is_some(),
            Modal::Case => w.case_card.is_some(),
            Modal::Timeline => w.timeline.is_some(),
            Modal::Triage => w.triage.is_some(),
            Modal::Docs => w.docs.is_some(),
            Modal::HostDialog => w.host_dialog.is_some(),
            Modal::HostNote => w.host_note.is_some(),
            Modal::SnippetCard => w.snippet_card.is_some(),
            Modal::Watch => w.watch_card.is_some(),
            Modal::RunbookCard => w.runbooks.card.is_some(),
            Modal::DropCard => w.dnd.card.is_some(),
            Modal::BroadcastCard => w.broadcast_card.is_some(),
            Modal::ClickMode => self.pick_click.is_some(),
            Modal::Picker => w.picker.is_some(),
            Modal::BroadcastPick => w.broadcast_pick.is_some(),
            Modal::Palette => w.palette.is_some(),
            Modal::AllSearch => w.all_search.is_some(),
            Modal::Jobs => w.jobs.is_some(),
            Modal::PasteConfirm => w.pending_paste.is_some(),
        }
    }

    /// The open one that gets a pressed key (`captured`: a key a text field took).
    pub(crate) fn top_modal(&self, captured: bool) -> Option<Modal> {
        let order = if captured {
            &Modal::FIELD_ORDER
        } else {
            &Modal::KEY_ORDER
        };
        order.iter().copied().find(|modal| self.is_open(*modal))
    }

    /// Whether any open one has `property`.
    pub(crate) fn any_open(&self, property: fn(Modal) -> bool) -> bool {
        Modal::KEY_ORDER
            .iter()
            .any(|modal| property(*modal) && self.is_open(*modal))
    }

    /// A key for `modal` (`captured`: a text field took it already; the settings dialog, the
    /// "Open hosts" dialog and the snippet card then only take Escape).
    pub(crate) fn modal_key(
        &mut self,
        modal: Modal,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
        captured: bool,
    ) -> Task<Message> {
        let escape = matches!(key, Key::Named(Named::Escape));
        match modal {
            // Enter and Escape keep the tabs.
            Modal::CloseConfirm => self.close_confirm_key(key, modifiers),
            // Enter and Escape cancel.
            Modal::GroupConfirm => self.group_confirm_key(key, modifiers),
            // Input of the dialog's own fields (including the Escape that only leaves a
            // field); nothing for the terminal behind it.
            Modal::Settings if captured => {
                if crate::settings_ui::State::is_search_chord(key, modifiers) {
                    return self.focus_settings_search();
                }
                if let (true, Some(dialog)) = (escape, &mut self.settings_dialog) {
                    if dialog.escape_in_field() {
                        return iced::widget::operation::focus(iced::widget::Id::from(
                            crate::settings_ui::SEARCH_FIELD,
                        ));
                    }
                }
                Task::none()
            }
            Modal::Settings => self.dialog_key(key, modifiers, text),
            // Escape cancels (also from its field); Tab moves, Enter and Space press.
            Modal::FileDialog if captured => {
                if escape {
                    self.file_dialog_key(key, modifiers)
                } else {
                    Task::none()
                }
            }
            Modal::FileDialog => self.file_dialog_key(key, modifiers),
            // Ctrl+Enter runs, Enter and Escape cancel.
            Modal::RunConfirm => self.run_confirmation_key(key, modifiers),
            Modal::LinkConfirm => self.link_confirmation_key(key, modifiers),
            Modal::RemoteConfirm => self.remote_confirm_key(key, modifiers),
            Modal::SecretAccess => self.secret_access_key(key, modifiers, captured),
            Modal::RightsPrompt => self.rights_key(key, modifiers),
            Modal::SnippetScope => self.snippet_scope_key(key, modifiers),
            // Esc and Enter close it, the arrow keys scroll it.
            Modal::WhatsNew => self.whats_new_key(key, modifiers),
            Modal::Failures => self.failures_key(key, modifiers),
            Modal::Tunnels => self.tunnel_list_key(key, modifiers),
            // Its fields take the keys; Escape (which a text field captures) still goes back
            // or closes it.
            Modal::EvidenceLogs if captured => {
                if escape {
                    self.evidence_logs_key(key, modifiers)
                } else {
                    Task::none()
                }
            }
            Modal::EvidenceLogs => self.evidence_logs_key(key, modifiers),
            // Its filter field takes the keys; Escape (which the field captures) still closes.
            Modal::Table if captured => {
                if escape {
                    self.table_key(key, modifiers)
                } else {
                    Task::none()
                }
            }
            // Its fields take the keys; Escape (which a text field captures) still goes back
            // or closes it.
            Modal::Case if captured => {
                if escape {
                    self.case_key(key, modifiers)
                } else {
                    Task::none()
                }
            }
            Modal::Table => self.table_key(key, modifiers),
            // No field: Escape closes, Tab, Enter and Space operate its buttons.
            Modal::SecretCard => self.secret_card_key(key, modifiers),
            // No field: every key is its own (Escape closes, the arrows scroll).
            Modal::OutDiff => self.outdiff_key(key, modifiers),
            // No field: Escape closes, Tab moves through the buttons.
            Modal::Decoder => self.decoder_key(key, modifiers),
            // Its path field takes the keys; Escape (which the field captures) still closes.
            Modal::Iocs if captured => {
                if escape {
                    self.iocs_key(key, modifiers)
                } else {
                    Task::none()
                }
            }
            Modal::Iocs => self.iocs_key(key, modifiers),
            // Its fields and editor take the keys; Escape (which they capture) still takes back
            // a question or closes it.
            Modal::Docs => self.docs_key(key, modifiers, captured),
            Modal::Case => self.case_key(key, modifiers),
            // Its fields take the keys; Escape (which a text field captures) still closes it.
            Modal::Timeline if captured => {
                if escape {
                    self.timeline_key(key, modifiers)
                } else {
                    Task::none()
                }
            }
            Modal::Timeline => self.timeline_key(key, modifiers),
            // Escape goes back, closes or stops a run; Ctrl+Enter runs an approved set.
            Modal::Triage => self.triage_key(key, modifiers, captured),
            // Its fields take the keys; Escape (which a text field captures) still cancels.
            Modal::HostDialog if captured => {
                if escape {
                    self.w.host_dialog = None;
                }
                Task::none()
            }
            Modal::HostDialog => self.host_dialog_key(key, modifiers),
            // Its editor takes the keys it uses; Escape, Ctrl+S and Tab are the card's.
            Modal::HostNote if captured => Task::none(),
            Modal::HostNote => self.host_note_key(key, modifiers),
            // Enter or Ctrl+Enter inserts (a field's Enter did already), Escape cancels.
            Modal::SnippetCard if captured => {
                if escape {
                    self.w.snippet_card = None;
                }
                Task::none()
            }
            Modal::SnippetCard => self.snippet_card_key(key, modifiers),
            // Its fields take the keys; Escape closes; Tab, Enter and Space operate the controls.
            Modal::Watch => self.watch_card_key(key, modifiers, captured),
            // Ctrl+Enter runs, Escape cancels (also from a field); Enter presses the button
            // with the focus (Cancel at first).
            Modal::RunbookCard => self.runbook_card_key(key, modifiers, captured),
            // Escape cancels (also from its field), Ctrl+Enter uploads or replaces.
            Modal::DropCard => self.dnd_key(key, modifiers, captured),
            // Escape cancels, Tab moves between its fields.
            Modal::BroadcastCard => self.broadcast_card_key(key, modifiers),
            // Enter applies, Escape cancels, the tabs can be switched; no key reaches a shell.
            Modal::ClickMode => self.click_mode_key(key, modifiers, text),
            Modal::Picker => self.picker_key(key, modifiers, text, captured),
            Modal::BroadcastPick => self.broadcast_pick_key(key, modifiers, text, captured),
            Modal::Palette => self.palette_key(key, modifiers, text, captured),
            Modal::AllSearch => self.all_search_key(key, modifiers, text, captured),
            // Enter goes to the selected job's pane, Escape closes; no key reaches a shell.
            Modal::Jobs => self.jobs_key(key, modifiers, text),
            // Enter pastes, Escape cancels, nothing else counts.
            Modal::PasteConfirm => self.paste_confirmation_key(key, modifiers),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_orders_hold_every_modal_once() {
        for order in [Modal::KEY_ORDER, Modal::FIELD_ORDER] {
            for modal in Modal::KEY_ORDER {
                assert_eq!(
                    order.iter().filter(|m| **m == modal).count(),
                    1,
                    "{modal:?}"
                );
            }
        }
    }

    #[test]
    fn the_subsets_are_the_ones_the_routing_had() {
        let dialogs: Vec<_> = Modal::KEY_ORDER
            .into_iter()
            .filter(|m| !m.is_dialog())
            .collect();
        assert_eq!(
            dialogs,
            [
                Modal::ClickMode,
                Modal::Picker,
                Modal::BroadcastPick,
                Modal::Palette,
                Modal::AllSearch,
                Modal::Jobs
            ]
        );
        let paste_passes: Vec<_> = Modal::KEY_ORDER
            .into_iter()
            .filter(|m| !m.blocks_paste())
            .collect();
        assert_eq!(
            paste_passes,
            [Modal::Settings, Modal::RunConfirm, Modal::PasteConfirm]
        );
        let unanimated: Vec<_> = Modal::KEY_ORDER
            .into_iter()
            .filter(|m| m.anim_key().is_none())
            .collect();
        // The note editor is a dialog frame of the UI foundation: it has no fade of its own.
        assert_eq!(unanimated, [Modal::HostNote, Modal::ClickMode]);
    }

    #[test]
    fn escape_in_the_settings_search_with_text_keeps_the_field() {
        use iced::keyboard::{key::Named, Key, Modifiers};
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = crate::App::with_shell(Some(shell)).0;
        app.open_settings();
        let settings = app.settings.clone();
        let keymap = app.keymap.clone();
        if let Some(dialog) = &app.settings_dialog {
            dialog.rebuild(&settings, &keymap);
        }
        let _ = app.focus_settings_search();
        if let Some(dialog) = &mut app.settings_dialog {
            let _ = dialog.update(
                crate::settings_ui::Message::SearchInput("jump".into()),
                &settings,
                &keymap,
            );
        }
        let escape = Key::Named(Named::Escape);
        // The text field took Escape (and dropped its focus): the search empties, and the
        // field gets its keyboard focus back.
        let task = app.modal_key(Modal::Settings, &escape, Modifiers::empty(), None, true);
        assert!(task.units() > 0);
        let dialog = app.settings_dialog.as_ref().expect("still open");
        assert!(dialog.search.is_empty());
        assert!(dialog.focus.in_text());
        assert!(app.settings_dialog.is_some());
        // The next Escape leaves the field (the dialog stays open).
        let task = app.modal_key(Modal::Settings, &escape, Modifiers::empty(), None, true);
        assert_eq!(task.units(), 0);
        assert!(app.settings_dialog.is_some());
    }
}
