// SPDX-License-Identifier: GPL-3.0-or-later
//! Progress that programs report with `OSC 9 ; 4 ; state [; percent]` (as ConEmu and Windows
//! Terminal read it), shown as a thin bar in the tab by the extra "Progress in the tab".
//!
//! The scanner of the PTY tap (`osc133.rs`) collects the body after `9;4;` and hands it to
//! [`parse`]; nothing from the sequence is ever shown or executed, only the state and a number
//! from 0 to 100 are kept. Plain `OSC 9 ; text` (a notification in other terminals) is ignored.

/// Longest body (after `9;4;`) that is looked at; longer ones are ignored.
pub const MAX_BODY: usize = 16;

/// What the bar says besides the percentage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Running, with a percentage.
    Normal,
    /// Failed (`2`).
    Error,
    /// Running, without a known percentage (`3`).
    Indeterminate,
    /// Paused or with a warning (`4`).
    Paused,
}

impl State {
    /// How much attention the state needs: the tab shows the most urgent of its panes.
    fn urgency(self) -> u8 {
        match self {
            State::Error => 3,
            State::Paused => 2,
            State::Normal => 1,
            State::Indeterminate => 0,
        }
    }
}

/// The progress of a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub state: State,
    /// 0..=100.
    pub percent: u8,
}

/// What a sequence says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update {
    /// `0`: no progress any more.
    Clear,
    /// A state, with a percentage if the sequence carried one.
    Set(State, Option<u8>),
}

impl Update {
    /// The progress after this update, given the one before.
    pub fn apply(self, before: Option<Progress>) -> Option<Progress> {
        match self {
            Update::Clear => None,
            Update::Set(state, percent) => {
                // Error and paused keep the percentage they were given before; a new
                // normal progress starts at 0.
                let kept = match state {
                    State::Error | State::Paused => before.map_or(0, |p| p.percent),
                    State::Normal | State::Indeterminate => 0,
                };
                Some(Progress {
                    state,
                    percent: percent.unwrap_or(kept),
                })
            }
        }
    }
}

/// The update in a body (what follows `9;4;`): `state` or `state;percent`, digits only.
/// `None`: not one we use (unknown state, other characters, too long).
pub fn parse(body: &[u8]) -> Option<Update> {
    if body.len() > MAX_BODY {
        return None;
    }
    let mut params = body.split(|&byte| byte == b';');
    let state = match params.next()? {
        b"0" => return Some(Update::Clear),
        b"1" => State::Normal,
        b"2" => State::Error,
        b"3" => State::Indeterminate,
        b"4" => State::Paused,
        _ => return None,
    };
    let percent = match params.next() {
        None | Some(b"") => None,
        Some(digits) if digits.iter().all(u8::is_ascii_digit) => {
            let value = digits
                .iter()
                .fold(0u32, |value, digit| {
                    (value * 10 + u32::from(digit - b'0')).min(1000)
                })
                .min(100);
            Some(value as u8)
        }
        Some(_) => return None,
    };
    if params.next().is_some() {
        return None;
    }
    Some(Update::Set(state, percent))
}

/// What the tab shows for the progress of its panes: the most urgent state; among normal ones
/// the lowest percentage (the tab is done when all of them are).
pub fn of_tab(panes: impl IntoIterator<Item = Progress>) -> Option<Progress> {
    panes.into_iter().reduce(
        |shown, next| match next.state.urgency().cmp(&shown.state.urgency()) {
            std::cmp::Ordering::Greater => next,
            std::cmp::Ordering::Equal if next.percent < shown.percent => next,
            _ => shown,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_are_read_strictly() {
        use State::*;
        let cases: [(&[u8], Option<Update>); 16] = [
            (b"0", Some(Update::Clear)),
            (b"0;50", Some(Update::Clear)),
            (b"1;50", Some(Update::Set(Normal, Some(50)))),
            (b"1;150", Some(Update::Set(Normal, Some(100)))),
            (b"1;99999999999999", Some(Update::Set(Normal, Some(100)))),
            (b"1", Some(Update::Set(Normal, None))),
            (b"1;", Some(Update::Set(Normal, None))),
            (b"2", Some(Update::Set(Error, None))),
            (b"3", Some(Update::Set(Indeterminate, None))),
            (b"4;20", Some(Update::Set(Paused, Some(20)))),
            (b"5", None),
            (b"1;x", None),
            (b"1;-5", None),
            (b"1;5;6", None),
            (b"", None),
            (b"1;00000000000000050", None),
        ];
        for (body, want) in cases {
            assert_eq!(parse(body), want, "{:?}", String::from_utf8_lossy(body));
        }
    }

    #[test]
    fn error_and_paused_keep_the_percentage() {
        let normal = Update::Set(State::Normal, Some(40)).apply(None);
        assert_eq!(
            normal,
            Some(Progress {
                state: State::Normal,
                percent: 40
            })
        );
        let error = Update::Set(State::Error, None).apply(normal);
        assert_eq!(
            error.map(|p| (p.state, p.percent)),
            Some((State::Error, 40))
        );
        let paused = Update::Set(State::Paused, Some(70)).apply(error);
        assert_eq!(paused.map(|p| p.percent), Some(70));
        let fresh = Update::Set(State::Normal, None).apply(paused);
        assert_eq!(fresh.map(|p| p.percent), Some(0));
        assert_eq!(Update::Clear.apply(fresh), None);
    }

    #[test]
    fn the_tab_shows_the_most_urgent_progress() {
        let p = |state, percent| Progress { state, percent };
        assert_eq!(of_tab([]), None);
        assert_eq!(
            of_tab([p(State::Normal, 80), p(State::Normal, 30)]),
            Some(p(State::Normal, 30))
        );
        assert_eq!(
            of_tab([
                p(State::Indeterminate, 0),
                p(State::Normal, 80),
                p(State::Error, 10),
                p(State::Paused, 50),
            ]),
            Some(p(State::Error, 10))
        );
        assert_eq!(
            of_tab([p(State::Indeterminate, 0), p(State::Normal, 5)]),
            Some(p(State::Normal, 5))
        );
    }
}
