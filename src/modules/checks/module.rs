// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `checks` module. It has no command of its own: the checks run by a timer
//! for the hosts the user opted in (the settings section `checks`, which the module owns). Off,
//! the timer stops, runs under way end, and badges and cards go; the settings stay.

use patina_docks::Contributions;

use super::ID;
use crate::modules::Builtin;

pub(crate) const MODULE: Builtin = Builtin {
    id: ID,
    needs: &[],
    default_on: true,
    en: include_str!("locales/en.ftl"),
    de: include_str!("locales/de.ftl"),
    contributes: Contributions::default,
    on_enable: |_| {},
    on_disable: |app| app.checks_stop_all(),
    run: |_, _| None,
};
