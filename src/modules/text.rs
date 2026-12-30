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
    let text: &'static str = cache
        .entry((lang == Lang::De, module, id))
        .or_insert_with(|| {
            let text = catalog().tr(&tag(lang), &ModuleId(module.to_owned()), id, &Args::new());
            Box::leak(text.into_boxed_str())
        });
    text
}

/// A message that has `{ $name }` places, as the old `{name}` template: each place reads `{name}`,
/// to fill in with `i18n::fill` later (where a text is chosen first and filled in afterwards).
pub(crate) fn mtt(module: &'static str, id: &'static str) -> &'static str {
    type Cache = Mutex<HashMap<(bool, &'static str, &'static str), &'static str>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let lang = language();
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let text: &'static str = cache
        .entry((lang == Lang::De, module, id))
        .or_insert_with(|| {
            let names = BUILTINS
                .iter()
                .filter(|b| b.id == module)
                .flat_map(|b| [b.en, b.de])
                .flat_map(|ftl| ftl.split('$').skip(1))
                .map(|rest| {
                    rest.chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                        .collect::<String>()
                })
                .filter(|name| !name.is_empty())
                .collect::<std::collections::BTreeSet<_>>();
            let args = names.iter().fold(Args::new(), |args, name| {
                args.text(name, format!("{{{name}}}"))
            });
            let text = catalog().tr(&tag(lang), &ModuleId(module.to_owned()), id, &args);
            Box::leak(text.into_boxed_str())
        });
    text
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

    /// Every text a source file asks of a module's catalogue (`mt("module", "id")` and its
    /// relatives) is in the catalogue, in both languages.
    #[test]
    fn every_module_text_the_code_asks_for_exists() {
        let calls = ["mt(", "mtt(", "mta(", "mtn(", "mtf(", "mt_in("];
        let mut asked = 0;
        for (path, source) in crate::i18n::tests::tree() {
            // This file's own tests ask for ids that do not exist, on purpose.
            if path.ends_with("modules/text.rs") {
                continue;
            }
            let literals = crate::i18n::tests::string_literals(&source);
            for (index, (at, module)) in literals.iter().enumerate() {
                let before = source[..*at].trim_end();
                let before = before
                    .strip_suffix("Lang::En,")
                    .or_else(|| before.strip_suffix("Lang::De,"));
                let head = before.map_or(source[..*at].trim_end(), str::trim_end);
                if !calls.iter().any(|call| head.ends_with(call)) {
                    continue;
                }
                let Some((next, id)) = literals.get(index + 1) else {
                    continue;
                };
                let between = &source[*at + module.len() + 2..*next];
                if between.trim() != "," || !module.chars().all(|c| c.is_ascii_lowercase()) {
                    continue;
                }
                asked += 1;
                let module_id = ModuleId(module.clone());
                assert!(
                    catalog().has(&module_id, id),
                    "{}: {module}/{id} is in no catalogue",
                    path.display()
                );
                assert!(
                    catalog().missing(&module_id, &Locale::new("de")).is_empty(),
                    "{module}: German lacks messages"
                );
            }
        }
        assert!(asked > 20, "the scan found only {asked} texts");
    }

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
