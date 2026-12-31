// SPDX-License-Identifier: GPL-3.0-or-later
//! Subtle animations (fades and slides of 120 to 180 ms) as a small, pure core.
//!
//! iced has no transitions of its own, so the app keeps a registry of the
//! transitions in flight ([`Anims`]). The view reads the current value of a
//! transition for the instant it is built; while the registry is not empty a
//! ~16 ms tick message makes the view run again and removes finished
//! transitions. With nothing in flight there is no tick, so an idle Patina
//! costs no CPU.
//!
//! Everything here takes the time as a parameter (`Instant`), so it is testable
//! without waiting. A disabled registry never starts anything: every value is
//! then the resting value the caller passes in, i.e. the target state.

use iced::Color;
use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

/// Appearance of an overlay (scrim, card, search bar, menu).
pub const OVERLAY_DURATION: Duration = Duration::from_millis(140);
/// Hover and selection of a tab.
pub const TAB_DURATION: Duration = Duration::from_millis(150);
/// Interval of the frame ticks while something animates (about 60 frames per second).
pub const TICK_INTERVAL: Duration = Duration::from_millis(16);
/// The system setting is asked again at most this often.
pub const SYSTEM_CHECK_INTERVAL: Duration = Duration::from_secs(60);
/// How far (design pixels) a modal card slides in from.
pub const SLIDE_PX: f32 = 6.0;

/// Ease-out cubic: fast start, gentle stop. `t` is clamped to 0..=1; 0 maps to 0 and 1 to 1.
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Linear interpolation.
pub fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// A colour between `a` (at 0) and `b` (at 1), interpolated with premultiplied
/// alpha so a transparent end does not tint the way (its RGB is meaningless).
/// The ends are returned unchanged.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let alpha = lerp(a.a, b.a, t);
    if alpha <= f32::EPSILON {
        return Color { a: 0.0, ..b };
    }
    let channel = |x: f32, y: f32| lerp(x * a.a, y * b.a, t) / alpha;
    Color {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    }
}

/// `color` with its alpha multiplied by `factor` (0..=1); 1 returns it unchanged.
pub fn scale_alpha(color: Color, factor: f32) -> Color {
    if factor >= 1.0 {
        color
    } else {
        Color {
            a: color.a * factor.clamp(0.0, 1.0),
            ..color
        }
    }
}

/// One value moving from `from` to `to` with an ease-out curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    pub start: Instant,
    pub duration: Duration,
    pub from: f32,
    pub to: f32,
}

impl Transition {
    /// The value at `now` (before the start: `from`; after the end: `to`).
    pub fn value(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32();
        lerp(
            self.from,
            self.to,
            ease_out_cubic(elapsed / self.duration.as_secs_f32()),
        )
    }

    pub fn finished(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= self.duration
    }
}

/// What animates. Ids are the app's pane and tab ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Settings,
    /// The file dialog of a plugin.
    FileDialog,
    HostDialog,
    Picker,
    Palette,
    /// The "Search in all panes" card.
    AllSearch,
    /// The job overview.
    Jobs,
    PasteConfirm,
    RunConfirm,
    LinkConfirm,
    /// The question whether a paired device may connect.
    RemoteConfirm,
    /// The approval card of a script's request for secrets.
    SecretAccess,
    /// The question card of the rights engine.
    RightsPrompt,
    /// The question before a snippet goes to panes it is not meant for.
    SnippetScopeConfirm,
    /// The question before protected tabs are closed.
    CloseConfirm,
    /// The question before a group action ends running connections.
    GroupConfirm,
    /// The overview of failed connections.
    Failures,
    /// The list of SSH tunnels.
    Tunnels,
    /// The card "Evidence logs".
    EvidenceLogs,
    /// The table view of a command block's output.
    Table,
    /// The secret card.
    SecretCard,
    /// The comparison of two outputs.
    OutDiff,
    /// The decoder card (SOC tools).
    Decoder,
    /// The IOC card (SOC tools).
    Iocs,
    /// The card "Documentation from command blocks".
    Docs,
    /// The card "Case file".
    Case,
    /// The card "Timeline".
    Timeline,
    /// The card "Triage sets".
    Triage,
    WhatsNew,
    SnippetCard,
    /// The card of watch mode.
    Watch,
    /// The confirmation before a runbook step runs.
    RunbookCard,
    /// The card of an upload of dropped files.
    DropCard,
    /// The card that chooses the panes of a broadcast.
    BroadcastPick,
    /// A card of the broadcast ("Save selection…").
    BroadcastCard,
    Menu,
    /// The short hint at the bottom of the window.
    Toast,
    /// The search bar of a pane.
    Search(u64),
    /// How much a tab is hovered (0..1).
    TabHover(u64),
    /// How much a tab is the active one (0..1).
    TabSelect(u64),
    /// How far (pixels) a tab still has to slide to its slot in the strip.
    TabShift(u64),
}

/// The transitions in flight.
#[derive(Debug)]
pub struct Anims<K> {
    enabled: bool,
    running: HashMap<K, Transition>,
}

/// Animations off, nothing in flight.
impl<K: Hash + Eq + Copy> Default for Anims<K> {
    fn default() -> Self {
        Self::new(false)
    }
}

impl<K: Hash + Eq + Copy> Anims<K> {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            running: HashMap::new(),
        }
    }

    /// Switching off drops everything in flight: the values jump to their targets.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.running.clear();
        }
    }

    /// Moves `key` to `to`, starting from where it is now (or from `resting`
    /// if nothing is in flight for it). Does nothing while disabled.
    pub fn animate_to(&mut self, key: K, now: Instant, duration: Duration, to: f32, resting: f32) {
        if !self.enabled {
            return;
        }
        let from = self.value(key, now, resting);
        self.running.insert(
            key,
            Transition {
                start: now,
                duration,
                from,
                to,
            },
        );
    }

    /// Moves `key` from `from` to `to` (whatever it was before). Does nothing while disabled.
    pub fn animate_from(&mut self, key: K, now: Instant, duration: Duration, from: f32, to: f32) {
        if !self.enabled {
            return;
        }
        self.running.insert(
            key,
            Transition {
                start: now,
                duration,
                from,
                to,
            },
        );
    }

    /// The value of `key` at `now`; `resting` when nothing is in flight for it.
    pub fn value(&self, key: K, now: Instant, resting: f32) -> f32 {
        self.running
            .get(&key)
            .map_or(resting, |transition| transition.value(now))
    }

    /// Ends the transitions in flight whose key matches at once: their values jump to the
    /// resting value the caller passes.
    pub fn settle(&mut self, mut matches: impl FnMut(&K) -> bool) {
        self.running.retain(|key, _| !matches(key));
    }

    /// Forgets the transitions that have finished.
    pub fn prune(&mut self, now: Instant) {
        self.running
            .retain(|_, transition| !transition.finished(now));
    }

    /// Something is in flight: the frame ticks are needed.
    pub fn is_active(&self) -> bool {
        self.enabled && !self.running.is_empty()
    }
}

/// The overlays that are open now but were not in `before`: their appearance starts.
pub fn newly_opened(before: &[Key], now: &[Key]) -> Vec<Key> {
    now.iter()
        .copied()
        .filter(|key| !before.contains(key))
        .collect()
}

/// `PATINA_NO_ANIMATIONS=1` switches animations off.
pub fn env_disabled(variable: Option<&str>) -> bool {
    variable == Some("1")
}

/// `gsettings get org.gnome.desktop.interface enable-animations` → the answer.
/// Anything but `true`/`false` is no answer.
pub fn parse_gsettings_bool(output: &str) -> Option<bool> {
    match output.trim().trim_matches(['\'', '"']) {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Animations run if the setting wants them, the environment does not forbid
/// them and the system does not switch them off (no answer: they run).
pub fn effective(setting: bool, env_disabled: bool, system: Option<bool>) -> bool {
    setting && !env_disabled && system.unwrap_or(true)
}

/// The system setting may be asked again: never asked, or the last time was a minute ago.
pub fn recheck_due(last_check: Option<Instant>, now: Instant) -> bool {
    last_check.is_none_or(|last| now.saturating_duration_since(last) >= SYSTEM_CHECK_INTERVAL)
}

/// Asks the desktop whether animations are allowed (a local `gsettings` call
/// with a time limit; call from a background thread). `None`: no answer.
pub fn read_system_setting() -> Option<bool> {
    crate::colors::gsettings_get("enable-animations")
        .as_deref()
        .and_then(parse_gsettings_bool)
}

/// How far a modal card still has to slide (design pixels) at progress `anim`.
pub fn slide_offset(anim: f32) -> f32 {
    SLIDE_PX * crate::theme::dim::ui_scale() * (1.0 - anim.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn easing_has_fixed_ends_and_rises_monotonically() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(-3.0), 0.0);
        assert_eq!(ease_out_cubic(7.0), 1.0);
        let mut last = 0.0;
        for step in 1..=100 {
            let value = ease_out_cubic(step as f32 / 100.0);
            assert!(value >= last, "step {step}");
            last = value;
        }
        // Ease-out: more than half of the way at half the time.
        assert!(ease_out_cubic(0.5) > 0.5);
    }

    #[test]
    fn transition_follows_the_injected_time() {
        let base = Instant::now();
        let transition = Transition {
            start: base,
            duration: Duration::from_millis(100),
            from: 2.0,
            to: 4.0,
        };
        assert_eq!(transition.value(base), 2.0);
        assert_eq!(
            transition.value(base - Duration::from_millis(5)),
            2.0,
            "before the start"
        );
        let middle = transition.value(at(base, 50));
        assert!(middle > 3.0 && middle < 4.0);
        assert_eq!(transition.value(at(base, 100)), 4.0);
        assert_eq!(transition.value(at(base, 5_000)), 4.0);
        assert!(!transition.finished(at(base, 99)));
        assert!(transition.finished(at(base, 100)));
        let instant = Transition {
            duration: Duration::ZERO,
            ..transition
        };
        assert_eq!(instant.value(base), 4.0);
    }

    #[test]
    fn disabled_registry_jumps_to_the_target() {
        let now = Instant::now();
        let mut anims = Anims::<Key>::new(false);
        anims.animate_to(Key::Picker, now, OVERLAY_DURATION, 1.0, 0.0);
        // Nothing in flight: the value is the resting one the caller passes (the target state).
        assert_eq!(anims.value(Key::Picker, now, 1.0), 1.0);
        assert!(!anims.is_active());
        // Switching off drops what was running.
        let mut anims = Anims::<Key>::new(true);
        anims.animate_to(Key::Picker, now, OVERLAY_DURATION, 1.0, 0.0);
        assert!(anims.is_active());
        anims.set_enabled(false);
        assert!(!anims.is_active());
        assert_eq!(anims.value(Key::Picker, now, 1.0), 1.0);
    }

    #[test]
    fn registry_removes_finished_animations() {
        let base = Instant::now();
        let mut anims = Anims::<Key>::new(true);
        anims.animate_to(Key::Menu, base, Duration::from_millis(100), 1.0, 0.0);
        anims.animate_to(Key::TabHover(3), base, Duration::from_millis(150), 1.0, 0.0);
        assert!(anims.is_active());
        anims.prune(at(base, 120));
        assert!(anims.is_active(), "the tab animation is still running");
        assert_eq!(
            anims.value(Key::Menu, at(base, 120), 1.0),
            1.0,
            "finished: back to the resting value"
        );
        anims.prune(at(base, 150));
        assert!(!anims.is_active(), "nothing left: no ticks");
    }

    #[test]
    fn retargeting_continues_from_the_current_value() {
        let base = Instant::now();
        let mut anims = Anims::<Key>::new(true);
        anims.animate_to(Key::TabHover(1), base, Duration::from_millis(100), 1.0, 0.0);
        let halfway = anims.value(Key::TabHover(1), at(base, 40), 0.0);
        assert!(halfway > 0.0 && halfway < 1.0);
        anims.animate_to(
            Key::TabHover(1),
            at(base, 40),
            Duration::from_millis(100),
            0.0,
            1.0,
        );
        assert!(
            (anims.value(Key::TabHover(1), at(base, 40), 1.0) - halfway).abs() < 1e-6,
            "no jump when reversing"
        );
        assert_eq!(anims.value(Key::TabHover(1), at(base, 140), 0.0), 0.0);
    }

    #[test]
    fn settling_ends_only_the_matching_transitions() {
        let base = Instant::now();
        let mut anims = Anims::<Key>::new(true);
        anims.animate_to(Key::TabHover(1), base, TAB_DURATION, 1.0, 0.0);
        anims.animate_to(Key::Menu, base, OVERLAY_DURATION, 1.0, 0.0);
        anims.settle(|key| matches!(key, Key::TabHover(_)));
        assert_eq!(
            anims.value(Key::TabHover(1), base, 1.0),
            1.0,
            "jumps to rest"
        );
        assert!(
            anims.value(Key::Menu, base, 1.0) < 1.0,
            "the menu still fades"
        );
        anims.settle(|_| true);
        assert!(!anims.is_active());
    }

    #[test]
    fn ticks_are_wanted_only_while_something_runs() {
        let base = Instant::now();
        let mut anims = Anims::<Key>::new(true);
        assert!(!anims.is_active(), "idle: no subscription");
        anims.animate_to(Key::Settings, base, OVERLAY_DURATION, 1.0, 0.0);
        assert!(anims.is_active());
        anims.prune(at(base, 141));
        assert!(!anims.is_active());
    }

    #[test]
    fn only_new_overlays_start() {
        let before = [Key::Picker, Key::Menu];
        let now = [Key::Menu, Key::Settings, Key::Search(2)];
        assert_eq!(
            newly_opened(&before, &now),
            vec![Key::Settings, Key::Search(2)]
        );
        assert!(newly_opened(&now, &now).is_empty());
        assert!(newly_opened(&now, &[]).is_empty());
    }

    #[test]
    fn gsettings_answers() {
        assert_eq!(parse_gsettings_bool("true\n"), Some(true));
        assert_eq!(parse_gsettings_bool("false\n"), Some(false));
        assert_eq!(parse_gsettings_bool("  false  "), Some(false));
        assert_eq!(parse_gsettings_bool("'true'"), Some(true));
        assert_eq!(parse_gsettings_bool(""), None);
        assert_eq!(parse_gsettings_bool("No such schema"), None);
        assert_eq!(parse_gsettings_bool("TRUE"), None);
        assert_eq!(parse_gsettings_bool("1"), None);
    }

    #[test]
    fn effective_value_combines_setting_environment_and_system() {
        assert!(effective(true, false, Some(true)));
        assert!(
            effective(true, false, None),
            "no answer from the system: enabled"
        );
        assert!(!effective(false, false, Some(true)));
        assert!(!effective(true, true, Some(true)));
        assert!(!effective(true, false, Some(false)));
        assert!(env_disabled(Some("1")));
        assert!(!env_disabled(Some("0")));
        assert!(!env_disabled(None));
    }

    #[test]
    fn system_check_is_rate_limited() {
        let base = Instant::now();
        assert!(recheck_due(None, base));
        assert!(!recheck_due(Some(base), at(base, 59_000)));
        assert!(recheck_due(Some(base), at(base, 60_000)));
    }

    #[test]
    fn colour_helpers_keep_the_ends() {
        let a = Color::from_rgba(0.1, 0.2, 0.3, 0.0);
        let b = Color::from_rgba(0.9, 0.8, 0.7, 1.0);
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        // A transparent start does not tint the way: the colour is b's, only the alpha grows.
        let half = mix(a, b, 0.5);
        assert!((half.a - 0.5).abs() < 1e-6);
        assert!((half.r - 0.9).abs() < 1e-6 && (half.b - 0.7).abs() < 1e-6);
        assert_eq!(scale_alpha(b, 1.0), b);
        assert_eq!(scale_alpha(b, 0.5).a, 0.5);
        assert_eq!(scale_alpha(b, 0.0).a, 0.0);
        assert_eq!(slide_offset(1.0), 0.0);
        assert_eq!(slide_offset(0.0), SLIDE_PX);
    }
}
