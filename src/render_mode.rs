// SPDX-License-Identifier: GPL-3.0-or-later
//! Which renderer draws: the graphics card (wgpu) or software (tiny-skia).
//!
//! iced picks by itself: the graphics card first, software when no usable graphics adapter
//! is found. Patina asks for software (`ICED_BACKEND=tiny-skia`, set in its own process before
//! any thread starts) when the setting `appearance.software_rendering` is on, or for one start
//! when the last start never drew its first picture (the run marker, see `recovery.rs`: a
//! driver that hangs or crashes). An `ICED_BACKEND` the user set is left as it is. Programs in
//! the panes get the user's value back (or an empty one, which iced treats as unset).
//!
//! wgpu on a CPU adapter (llvmpipe, lavapipe) counts as a graphics card: iced does not tell
//! which adapter it uses. The setting covers that case.

use std::ffi::{OsStr, OsString};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use crate::i18n::tr;

/// The variable iced reads to choose its renderers (a comma list).
pub const ENV: &str = "ICED_BACKEND";
const SOFTWARE: &str = "tiny-skia";

/// Why software rendering was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The setting `appearance.software_rendering`.
    Setting,
    /// The last start (which owned the session) never drew its first picture.
    LastStartDrewNothing,
    /// The user set `ICED_BACKEND` (to anything); iced follows it.
    UserEnv,
}

/// What this start asks for: `forced` is `None` when iced chooses by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub forced: Option<Reason>,
    /// The user's `ICED_BACKEND` at the start, if there was one.
    pub original_env: Option<OsString>,
}

/// The renderer that drew a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Gpu,
    Software,
}

/// What to use (pure). `setting`: `appearance.software_rendering`; `iced_backend`: the
/// user's `ICED_BACKEND` (empty counts as unset); `last_drew`: `Some(false)` when the run marker
/// of the last start says it drew nothing (only read by the Patina that will own the session).
pub fn choose(setting: bool, iced_backend: Option<&OsStr>, last_drew: Option<bool>) -> Choice {
    let original_env = iced_backend.map(OsStr::to_os_string);
    let forced = if iced_backend.is_some_and(|value| !value.is_empty()) {
        Some(Reason::UserEnv)
    } else if setting {
        Some(Reason::Setting)
    } else if last_drew == Some(false) {
        Some(Reason::LastStartDrewNothing)
    } else {
        None
    };
    Choice {
        forced,
        original_env,
    }
}

/// Whether `choice` makes Patina set `ICED_BACKEND` itself.
fn sets_env(choice: &Choice) -> bool {
    matches!(
        choice.forced,
        Some(Reason::Setting | Reason::LastStartDrewNothing)
    )
}

static CHOICE: OnceLock<Choice> = OnceLock::new();

/// `main()` only, before any other thread starts (like `session::clear_startup_env`): asks for
/// software rendering when `choice` says so and remembers the choice.
pub fn apply(choice: Choice) {
    if sets_env(&choice) {
        std::env::set_var(ENV, SOFTWARE);
        log::info!(
            "renderer: software requested ({})",
            match choice.forced {
                Some(Reason::Setting) => "setting",
                _ => "the last start drew nothing",
            }
        );
    }
    let _ = CHOICE.set(choice);
}

/// The choice of this start (`None` in tests and before `apply`).
pub fn choice() -> Option<&'static Choice> {
    CHOICE.get()
}

/// The `ICED_BACKEND` for programs in the panes when Patina set its own (the user's value, or
/// empty: iced takes empty as unset); `None` when Patina left it alone.
pub fn child_env() -> Option<(String, String)> {
    child_env_for(choice()?)
}

fn child_env_for(choice: &Choice) -> Option<(String, String)> {
    sets_env(choice).then(|| {
        let value = choice
            .original_env
            .as_deref()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        (ENV.to_owned(), value)
    })
}

/// The variable the session service (`persist_client::start_daemon`) is started without: the
/// `ICED_BACKEND` Patina set for itself, which the user never had (a forced start always began
/// without a value of the user's). `None` when Patina left it alone. The service runs for the
/// whole login: its kept shells would otherwise inherit software rendering for good.
pub fn service_unset() -> Option<&'static str> {
    service_unset_for(choice()?)
}

fn service_unset_for(choice: &Choice) -> Option<&'static str> {
    sets_env(choice).then_some(ENV)
}

/// 0: nothing drawn yet, 1: the graphics card, 2: software.
static OBSERVED: AtomicU8 = AtomicU8::new(0);

/// The terminal canvas tells which renderer draws it (every frame: one relaxed store).
pub fn observe(renderer: &iced::Renderer) {
    let value = match renderer {
        iced::Renderer::Primary(_) => 1,
        iced::Renderer::Secondary(_) => 2,
    };
    OBSERVED.store(value, Ordering::Relaxed);
}

/// The renderer that drew the terminal, once it did.
pub fn observed() -> Option<Backend> {
    match OBSERVED.load(Ordering::Relaxed) {
        1 => Some(Backend::Gpu),
        2 => Some(Backend::Software),
        _ => None,
    }
}

/// The notice to show once, if any (pure): software without being asked for (no usable
/// graphics driver), or the guard after a start that drew nothing.
pub fn notice(choice: &Choice, observed: Option<Backend>) -> Option<String> {
    match (choice.forced, observed) {
        (Some(Reason::LastStartDrewNothing), _) => Some(
            tr("Patina did not draw its first picture last time and now draws in software. If this keeps happening, turn on Settings › Advanced › System › Software rendering.")
                .to_owned(),
        ),
        (None, Some(Backend::Software)) => Some(
            tr("No usable graphics driver was found: Patina draws in software, which is slower.")
                .to_owned(),
        ),
        _ => None,
    }
}

/// The renderer in use and why, for the log (English, no adapter names or paths).
pub fn describe(choice: &Choice, observed: Backend) -> &'static str {
    match (observed, choice.forced) {
        (Backend::Gpu, _) => "graphics card (wgpu)",
        (Backend::Software, Some(Reason::Setting)) => "software (tiny-skia): setting",
        (Backend::Software, Some(Reason::LastStartDrewNothing)) => {
            "software (tiny-skia): the last start drew nothing"
        }
        (Backend::Software, Some(Reason::UserEnv)) => "software (tiny-skia): ICED_BACKEND",
        (Backend::Software, None) => "software (tiny-skia): no usable graphics adapter",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(value: &str) -> Option<&OsStr> {
        Some(OsStr::new(value))
    }

    #[test]
    fn the_choice_table() {
        let none = |forced| Choice {
            forced,
            original_env: None,
        };
        assert_eq!(choose(false, None, None), none(None));
        assert_eq!(choose(false, None, Some(true)), none(None));
        assert_eq!(
            choose(false, None, Some(false)),
            none(Some(Reason::LastStartDrewNothing))
        );
        assert_eq!(choose(true, None, None), none(Some(Reason::Setting)));
        assert_eq!(choose(true, None, Some(false)), none(Some(Reason::Setting)));
        // The user's variable wins over everything, whatever it says.
        let user = choose(true, os("wgpu"), Some(false));
        assert_eq!(user.forced, Some(Reason::UserEnv));
        assert_eq!(user.original_env.as_deref(), os("wgpu"));
        // Empty counts as unset (iced does the same).
        let empty = choose(true, os(""), None);
        assert_eq!(empty.forced, Some(Reason::Setting));
        assert_eq!(empty.original_env.as_deref(), os(""));
    }

    #[test]
    fn children_get_the_users_value_back() {
        assert_eq!(child_env_for(&choose(false, None, None)), None);
        assert_eq!(child_env_for(&choose(false, os("tiny-skia"), None)), None);
        assert_eq!(
            child_env_for(&choose(true, None, None)),
            Some(("ICED_BACKEND".to_owned(), String::new()))
        );
        assert_eq!(
            child_env_for(&choose(false, os(""), Some(false))),
            Some(("ICED_BACKEND".to_owned(), String::new()))
        );
        // Tests never call `apply`: nothing for the panes.
        assert_eq!(child_env(), None);
    }

    #[test]
    fn the_session_service_never_inherits_patinas_own_value() {
        // Forced by Patina: the service (and so every kept shell) starts without it.
        assert_eq!(
            service_unset_for(&choose(true, None, None)),
            Some("ICED_BACKEND")
        );
        assert_eq!(
            service_unset_for(&choose(true, os(""), None)),
            Some("ICED_BACKEND")
        );
        assert_eq!(
            service_unset_for(&choose(false, None, Some(false))),
            Some("ICED_BACKEND")
        );
        // The user's own value, or none set: left as it is.
        assert_eq!(service_unset_for(&choose(true, os("wgpu"), None)), None);
        assert_eq!(service_unset_for(&choose(false, None, None)), None);
        assert_eq!(service_unset(), None);
    }

    #[test]
    fn notices_and_log_texts() {
        let auto = choose(false, None, None);
        let setting = choose(true, None, None);
        let guard = choose(false, None, Some(false));
        let user = choose(false, os("tiny-skia"), None);
        assert!(notice(&auto, Some(Backend::Software))
            .unwrap()
            .starts_with("No usable graphics driver"));
        assert_eq!(notice(&auto, Some(Backend::Gpu)), None);
        assert_eq!(notice(&auto, None), None);
        assert_eq!(notice(&setting, Some(Backend::Software)), None);
        assert_eq!(notice(&user, Some(Backend::Software)), None);
        for observed in [None, Some(Backend::Software), Some(Backend::Gpu)] {
            assert!(notice(&guard, observed)
                .unwrap()
                .contains("did not draw its first picture"));
        }
        // The path to the switch: the System page of the Advanced section.
        use crate::settings_ui::{Category, Section};
        assert_eq!(Category::System.section(), Section::Advanced);
        assert!(notice(&guard, None)
            .unwrap()
            .contains("Settings › Advanced › System › Software rendering"));
        assert_eq!(describe(&auto, Backend::Gpu), "graphics card (wgpu)");
        assert_eq!(
            describe(&auto, Backend::Software),
            "software (tiny-skia): no usable graphics adapter"
        );
        assert_eq!(
            describe(&setting, Backend::Software),
            "software (tiny-skia): setting"
        );
        assert_eq!(
            describe(&guard, Backend::Software),
            "software (tiny-skia): the last start drew nothing"
        );
        assert_eq!(
            describe(&user, Backend::Software),
            "software (tiny-skia): ICED_BACKEND"
        );
    }

    #[test]
    fn the_software_renderer_is_seen_as_software() {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};

        use iced::advanced::renderer::Headless;

        let mut future = std::pin::pin!(<iced::Renderer as Headless>::new(
            crate::fonts::UI_FONT,
            iced::Pixels(14.0),
            Some("tiny-skia"),
        ));
        let Poll::Ready(Some(renderer)) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("the software renderer did not start at once");
        };
        observe(&renderer);
        assert_eq!(observed(), Some(Backend::Software));
    }
}
