// SPDX-License-Identifier: GPL-3.0-or-later
//! Test rig: an app with a Lua plugin installed (consent given) and running, in a temporary data
//! folder. No network, no keyring, no real home: the rights engine allows what the consent
//! allows. The same plugin layer as `plugin_app/tests.rs`, written out here because that
//! module's helpers are private to it.

use std::collections::BTreeSet;
use std::sync::Arc;

use patina_plugin_host::Gate;

use crate::plugin::archive;
use crate::plugin::install;
use crate::plugin_app::{Deps, Plugins};
use crate::rights_gate::Engine;
use crate::test_dir::TempDir;
use crate::App;

struct AllowAll;

impl Engine for AllowAll {
    fn check(&self, _: &patina_rights::Subject, _: &str, _: Option<&str>) -> Gate {
        Gate::Allow
    }
    fn grant_session(&self, _: &patina_rights::Subject, _: &str, _: Option<&str>) {}
    fn revoke(&self, _: &patina_rights::Subject, _: &str, _: Option<&str>) {}
    fn permits(&self, _: &patina_rights::Subject, _: &str) -> bool {
        true
    }
}

/// What a demo plugin asks for: its id, rights, the `[docks]` lines, the Lua script and the
/// English texts.
pub struct Demo<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub rights: &'a [&'a str],
    pub docks: &'a str,
    pub script: &'a str,
    pub ftl: &'a str,
}

fn manifest(d: &Demo<'_>) -> String {
    let mut m = format!(
        "id = \"{}\"\nname = \"{}\"\nversion = \"1.0.0\"\napi = 7\nauthors = [\"Jane Doe\"]\nlicense = \"MIT\"\ndescription = \"A demo plugin.\"\nscript = \"main.lua\"\n",
        d.id, d.name
    );
    for r in d.rights {
        m += &format!("\n[[rights]]\nid = \"{r}\"\nwhy = \"Because.\"\n");
    }
    m += &format!(
        "\n[docks]\n{}\n\n[l10n]\nfiles = [\"l10n/en.ftl\"]\n",
        d.docks
    );
    m
}

/// `app` with `demo` installed and running (its `init` has run, its requests are taken up).
pub fn install_and_start(app: &mut App, data: &TempDir, demo: &Demo<'_>) {
    let files = [
        ("main.lua".to_owned(), demo.script.as_bytes().to_vec()),
        ("l10n/en.ftl".to_owned(), demo.ftl.as_bytes().to_vec()),
    ]
    .into();
    let bytes = archive::pack(&manifest(demo), files, None)
        .expect("a package")
        .to_bytes()
        .expect("bytes");
    let mut deps = Deps::production();
    deps.engine = Arc::new(AllowAll);
    app.plugins = Plugins::new(Some(data.path().to_path_buf()), false, deps);
    let review = install::inspect(&bytes, data.path()).expect("a package to review");
    let granted: BTreeSet<String> = demo.rights.iter().map(|r| (*r).to_owned()).collect();
    install::commit(
        &review,
        Some(&granted),
        Some(&BTreeSet::new()),
        true,
        data.path(),
        100,
    )
    .expect("installed");
    let (list, problems) = install::list(data.path());
    assert!(problems.is_empty(), "{problems:?}");
    app.plugins.set_listed(list, problems);
    let job = app.plugins.prepare_load(demo.id).expect("it loads");
    let result = job.run();
    app.plugins.finish_load(demo.id, result);
    assert!(
        app.plugins.find(demo.id).expect("listed").running(),
        "the plugin runs"
    );
    for request in app.plugins.take_requests() {
        let _ = app.plugin_request_handle(request);
    }
    app.plugin_sync_bars();
    app.bars_refresh();
}
