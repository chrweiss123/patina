// SPDX-License-Identifier: GPL-3.0-or-later
//! The texts of the built-in modules for code that has no `App` at hand (a pure function that
//! labels something, a widget). The catalogue is built once from the modules' own
//! `locales/{en,de}.ftl`; [`mt`] gives a message without arguments as a `&'static str` (cached for
//! each language, so a call on every redraw costs a lookup), [`mtf`] one with arguments.
//!
//! Texts a module shows in the shown language and that go through `present_view::text`
//! (presentation mode masks them) keep doing so: this only replaces the central table.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use patina_fluent::{Args, Catalog, Locale};
use patina_ids::ModuleId;

use super::BUILTINS;
use crate::i18n::{language, Lang};

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut catalog = Catalog::new(Locale::new("en"));
        for builtin in BUILTINS {
            for (tag, ftl) in [("en", builtin.en), ("de", builtin.de)] {
                // A bad file is reported by `ModulesApp::open`; here the module just has no text.
                let _ = catalog.add(&builtin.module_id(), &Locale::new(tag), ftl);
            }
        }
        catalog
    })
}

fn tag(lang: Lang) -> Locale {
    Locale::new(if lang == Lang::De { "de" } else { "en" })
}

/// The message `id` of `module` in the shown language; the id itself when there is none.
pub(crate) fn mt(module: &'static str, id: &'static str) -> &'static str {
    mt_in(language(), module, id)
}

/// [`mt`] in a given language (the palette also searches the other one).
pub(crate) fn mt_in(lang: Lang, module: &'static str, id: &'static str) -> &'static str {
    type Cache = Mutex<HashMap<(bool, &'static str, &'static str), &'static str>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Leaked once per message and language: the set of ids is fixed in the source.
    *cache
        .entry((lang == Lang::De, module, id))
        .or_insert_with(|| {
            let text = catalog().tr(&tag(lang), &ModuleId(module.to_owned()), id, &Args::new());
            Box::leak(text.into_boxed_str())
        })
}

/// A message with arguments: `text` values and numbers (a number picks the plural form).
pub(crate) fn mtf(module: &str, id: &str, args: Args) -> String {
    catalog().tr(&tag(language()), &ModuleId(module.to_owned()), id, &args)
}

/// A message with text arguments (`{ $name }` in the file): `mta("soc", "id", &[("name", x)])`.
pub(crate) fn mta(module: &str, id: &str, args: &[(&str, &str)]) -> String {
    let args = args
        .iter()
        .fold(Args::new(), |args, (name, value)| args.text(name, *value));
    mtf(module, id, args)
}

/// A message with one count `$count`, which also picks the plural form.
pub(crate) fn mtn(module: &str, id: &str, count: usize) -> String {
    mtf(module, id, Args::new().number("count", count as f64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_text_comes_in_both_languages_and_unknown_ids_fall_back_to_the_id() {
        assert_eq!(
            mt_in(Lang::En, "clipboard", "menu-history"),
            "Clipboard history…"
        );
        assert_eq!(
            mt_in(Lang::De, "clipboard", "menu-history"),
            "Zwischenablage-Verlauf …"
        );
        assert_eq!(mt_in(Lang::De, "clipboard", "no-such-id"), "no-such-id");
        assert_eq!(mt_in(Lang::De, "nomodule", "x"), "x");
    }
}
