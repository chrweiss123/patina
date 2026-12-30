// SPDX-License-Identifier: GPL-3.0-or-later
//! Lua patterns (the `string.find`, `match`, `gmatch` and `gsub` of the manual, §6.4.1) with a
//! step budget.
//!
//! The matcher of the C library backtracks without a bound (`("a"):rep(1e6):find(".-.-.-b")`
//! runs for years) and, being C, never returns to the instruction hook that ends runaway
//! scripts. This one counts steps and gives up when the budget is used or the time is over.
//! It follows `lstrlib.c` of Lua 5.4 rule by rule (the same syntax and results), but works on
//! byte slices with checked indexes.

/// The most captures of one pattern.
pub const MAX_CAPTURES: usize = 32;
/// The deepest recursion of the matcher (the C library's `MAXCCALLS`).
const MAX_DEPTH: usize = 200;
/// How many steps pass between two looks at the clock.
const CLOCK_EVERY: u64 = 1 << 14;

/// Why matching stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// A malformed pattern or a pattern that nests too deep: the message of Lua's error.
    Error(String),
    /// The step budget of the call is used up.
    Steps,
    /// The caller's clock said stop (`Meter::over`).
    Time,
}

fn error<T>(m: &str) -> Result<T, Stop> {
    Err(Stop::Error(m.to_owned()))
}

/// What a matcher spends: steps (counted by it), and a clock the owner looks at now and then.
pub trait Meter {
    /// True when the call must end (wall-clock limit, or the call is dead already).
    fn over(&mut self) -> bool;
}

/// A meter that never says stop (tests).
#[cfg(test)]
pub struct NoClock;

#[cfg(test)]
impl Meter for NoClock {
    fn over(&mut self) -> bool {
        false
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cap {
    Unfinished,
    Position,
    Len(usize),
}

/// A capture of a match: the bytes, or a position (1-based, as Lua shows it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Captured<'a> {
    Text(&'a [u8]),
    Position(usize),
}

pub struct Matcher<'a, M: Meter> {
    src: &'a [u8],
    pat: &'a [u8],
    level: usize,
    capture: [(usize, Cap); MAX_CAPTURES],
    depth: usize,
    /// Steps left for the whole call (all matches of a `gsub`).
    pub steps: u64,
    spent: u64,
    meter: M,
}

fn class_matches(c: u8, class: u8) -> bool {
    let res = match class.to_ascii_lowercase() {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c.is_ascii_control(),
        b'd' => c.is_ascii_digit(),
        b'g' => c.is_ascii_graphic(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'),
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        _ => return class == c,
    };
    if class.is_ascii_uppercase() {
        !res
    } else {
        res
    }
}

/// Whether the pattern has no magic characters (then `find` is a plain search).
pub fn no_specials(p: &[u8]) -> bool {
    !p.iter().any(|c| b"^$*+?.([%-".contains(c))
}

impl<'a, M: Meter> Matcher<'a, M> {
    pub fn new(src: &'a [u8], pat: &'a [u8], steps: u64, meter: M) -> Self {
        Matcher {
            src,
            pat,
            level: 0,
            capture: [(0, Cap::Unfinished); MAX_CAPTURES],
            depth: MAX_DEPTH,
            steps,
            spent: 0,
            meter,
        }
    }

    /// Steps used so far.
    pub fn spent(&self) -> u64 {
        self.spent
    }

    /// Clears the captures before a new attempt.
    pub fn reset(&mut self) {
        self.level = 0;
        self.depth = MAX_DEPTH;
    }

    fn p(&self, i: usize) -> u8 {
        self.pat.get(i).copied().unwrap_or(0)
    }

    fn tick(&mut self) -> Result<(), Stop> {
        if self.steps == 0 {
            return Err(Stop::Steps);
        }
        self.steps -= 1;
        self.spent += 1;
        if self.spent.is_multiple_of(CLOCK_EVERY) && self.meter.over() {
            return Err(Stop::Time);
        }
        Ok(())
    }

    fn class_end(&self, mut p: usize) -> Result<usize, Stop> {
        let c = self.p(p);
        p += 1;
        match c {
            b'%' => {
                if p >= self.pat.len() {
                    return error("malformed pattern (ends with '%')");
                }
                Ok(p + 1)
            }
            b'[' => {
                if self.p(p) == b'^' {
                    p += 1;
                }
                loop {
                    if p >= self.pat.len() {
                        return error("malformed pattern (missing ']')");
                    }
                    let c = self.p(p);
                    p += 1;
                    if c == b'%' && p < self.pat.len() {
                        p += 1;
                    }
                    if self.p(p) == b']' {
                        break;
                    }
                }
                Ok(p + 1)
            }
            _ => Ok(p),
        }
    }

    /// `p` points at the `[`, `ec` at the closing `]`.
    fn bracket_class(&self, c: u8, mut p: usize, ec: usize) -> bool {
        let mut sig = true;
        if self.p(p + 1) == b'^' {
            sig = false;
            p += 1;
        }
        loop {
            p += 1;
            if p >= ec {
                break;
            }
            if self.p(p) == b'%' {
                p += 1;
                if class_matches(c, self.p(p)) {
                    return sig;
                }
            } else if self.p(p + 1) == b'-' && p + 2 < ec {
                p += 2;
                if self.p(p - 2) <= c && c <= self.p(p) {
                    return sig;
                }
            } else if self.p(p) == c {
                return sig;
            }
        }
        !sig
    }

    fn single(&self, s: usize, p: usize, ep: usize) -> bool {
        let Some(&c) = self.src.get(s) else {
            return false;
        };
        match self.p(p) {
            b'.' => true,
            b'%' => class_matches(c, self.p(p + 1)),
            b'[' => self.bracket_class(c, p, ep - 1),
            pc => pc == c,
        }
    }

    fn balance(&self, s: usize, p: usize) -> Result<Option<usize>, Stop> {
        if p + 1 >= self.pat.len() {
            return error("malformed pattern (missing arguments to '%b')");
        }
        if self.src.get(s) != Some(&self.p(p)) {
            return Ok(None);
        }
        let (b, e) = (self.p(p), self.p(p + 1));
        let mut cont = 1usize;
        let mut s = s + 1;
        while s < self.src.len() {
            let c = self.src[s];
            if c == e {
                cont -= 1;
                if cont == 0 {
                    return Ok(Some(s + 1));
                }
            } else if c == b {
                cont += 1;
            }
            s += 1;
        }
        Ok(None)
    }

    fn max_expand(&mut self, s: usize, p: usize, ep: usize) -> Result<Option<usize>, Stop> {
        let mut i = 0usize;
        while self.single(s + i, p, ep) {
            self.tick()?;
            i += 1;
        }
        loop {
            if let Some(r) = self.run(s + i, ep + 1)? {
                return Ok(Some(r));
            }
            if i == 0 {
                return Ok(None);
            }
            i -= 1;
        }
    }

    fn min_expand(&mut self, mut s: usize, p: usize, ep: usize) -> Result<Option<usize>, Stop> {
        loop {
            if let Some(r) = self.run(s, ep + 1)? {
                return Ok(Some(r));
            }
            if self.single(s, p, ep) {
                self.tick()?;
                s += 1;
            } else {
                return Ok(None);
            }
        }
    }

    fn start_capture(&mut self, s: usize, p: usize, what: Cap) -> Result<Option<usize>, Stop> {
        if self.level >= MAX_CAPTURES {
            return error("too many captures");
        }
        self.capture[self.level] = (s, what);
        self.level += 1;
        let r = self.run(s, p)?;
        if r.is_none() {
            self.level -= 1;
        }
        Ok(r)
    }

    fn end_capture(&mut self, s: usize, p: usize) -> Result<Option<usize>, Stop> {
        let l = (0..self.level)
            .rev()
            .find(|&l| self.capture[l].1 == Cap::Unfinished);
        let Some(l) = l else {
            return error("invalid pattern capture");
        };
        self.capture[l].1 = Cap::Len(s - self.capture[l].0);
        let r = self.run(s, p)?;
        if r.is_none() {
            self.capture[l].1 = Cap::Unfinished;
        }
        Ok(r)
    }

    fn match_capture(&self, s: usize, l: u8) -> Result<Option<usize>, Stop> {
        let l = usize::from(l.wrapping_sub(b'1'));
        if l >= self.level || self.capture[l].1 == Cap::Unfinished {
            return Err(Stop::Error(format!("invalid capture index %{}", l + 1)));
        }
        let (init, cap) = self.capture[l];
        // A position capture has no text (the C library compares with a huge length: no match).
        let Cap::Len(len) = cap else {
            return Ok(None);
        };
        let text = &self.src[init..init + len];
        Ok(self.src[s..].starts_with(text).then_some(s + len))
    }

    /// Matches the pattern from `p` against the subject from `s`; the end of the match.
    pub fn run(&mut self, mut s: usize, mut p: usize) -> Result<Option<usize>, Stop> {
        if self.depth == 0 {
            return error("pattern too complex");
        }
        self.depth -= 1;
        let r = loop {
            self.tick()?;
            if p >= self.pat.len() {
                break Some(s);
            }
            let c = self.p(p);
            match c {
                b'(' => {
                    break if self.p(p + 1) == b')' {
                        self.start_capture(s, p + 2, Cap::Position)?
                    } else {
                        self.start_capture(s, p + 1, Cap::Unfinished)?
                    };
                }
                b')' => break self.end_capture(s, p + 1)?,
                b'$' if p + 1 == self.pat.len() => {
                    break (s == self.src.len()).then_some(s);
                }
                b'%' if self.p(p + 1) == b'b' => match self.balance(s, p + 2)? {
                    Some(e) => {
                        s = e;
                        p += 4;
                        continue;
                    }
                    None => break None,
                },
                b'%' if self.p(p + 1) == b'f' => {
                    p += 2;
                    if self.p(p) != b'[' {
                        return error("missing '[' after '%f' in pattern");
                    }
                    let ep = self.class_end(p)?;
                    let prev = if s == 0 { 0 } else { self.src[s - 1] };
                    let cur = self.src.get(s).copied().unwrap_or(0);
                    if !self.bracket_class(prev, p, ep - 1) && self.bracket_class(cur, p, ep - 1) {
                        p = ep;
                        continue;
                    }
                    break None;
                }
                b'%' if self.p(p + 1).is_ascii_digit() => {
                    match self.match_capture(s, self.p(p + 1))? {
                        Some(e) => {
                            s = e;
                            p += 2;
                            continue;
                        }
                        None => break None,
                    }
                }
                _ => {
                    let ep = self.class_end(p)?;
                    let suffix = self.p(ep);
                    if !self.single(s, p, ep) {
                        if matches!(suffix, b'*' | b'?' | b'-') {
                            p = ep + 1;
                            continue;
                        }
                        break None;
                    }
                    match suffix {
                        b'?' => {
                            if let Some(r) = self.run(s + 1, ep + 1)? {
                                break Some(r);
                            }
                            p = ep + 1;
                        }
                        b'+' => break self.max_expand(s + 1, p, ep)?,
                        b'*' => break self.max_expand(s, p, ep)?,
                        b'-' => break self.min_expand(s, p, ep)?,
                        _ => {
                            s += 1;
                            p = ep;
                        }
                    }
                }
            }
        };
        self.depth += 1;
        Ok(r)
    }

    /// The text of a match `s..e`.
    pub fn whole(&self, s: usize, e: usize) -> &'a [u8] {
        &self.src[s..e]
    }

    /// How many captures a match has (the whole match when there is none and `whole`).
    pub fn count(&self, whole: bool) -> usize {
        if self.level == 0 && whole {
            1
        } else {
            self.level
        }
    }

    /// Capture `i` of a match `s..e` (the whole match for 0 when there are no captures).
    pub fn get(&self, i: usize, s: usize, e: usize) -> Result<Captured<'a>, Stop> {
        if i >= self.level {
            if i == 0 {
                return Ok(Captured::Text(&self.src[s..e]));
            }
            return Err(Stop::Error(format!("invalid capture index %{}", i + 1)));
        }
        let (init, cap) = self.capture[i];
        match cap {
            Cap::Unfinished => error("unfinished capture"),
            Cap::Position => Ok(Captured::Position(init + 1)),
            Cap::Len(n) => Ok(Captured::Text(&self.src[init..init + n])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(s: &str, p: &str) -> Option<(usize, usize)> {
        let mut m = Matcher::new(s.as_bytes(), p.as_bytes(), 10_000_000, NoClock);
        let (anchor, pat) = match p.strip_prefix('^') {
            Some(rest) => (true, rest),
            None => (false, p),
        };
        m.pat = pat.as_bytes();
        let mut i = 0;
        loop {
            m.reset();
            if let Some(e) = m.run(i, 0).unwrap() {
                return Some((i, e));
            }
            i += 1;
            if anchor || i > s.len() {
                return None;
            }
        }
    }

    #[test]
    fn the_manual_examples() {
        assert_eq!(find("hello world", "o w"), Some((4, 7)));
        assert_eq!(find("hello", "l+"), Some((2, 4)));
        assert_eq!(find("key = value", "%s*=%s*"), Some((3, 6)));
        assert_eq!(find("abc", "^b"), None);
        assert_eq!(find("abc", "c$"), Some((2, 3)));
        assert_eq!(find("f(a(b)c)d", "%b()"), Some((1, 8)));
        assert_eq!(find("THE (quick) fox", "%f[%a]%a+%f[%A]"), Some((0, 3)));
        assert_eq!(find("aaab", "a-b"), Some((0, 4)));
    }

    #[test]
    fn captures_and_back_references() {
        let mut m = Matcher::new(b"say 'hi' now", b"(['\"])(.-)%1", 1000, NoClock);
        let e = m.run(4, 0).unwrap().unwrap();
        assert_eq!(e, 8);
        assert_eq!(m.get(1, 4, e), Ok(Captured::Text(b"hi")));
        let mut m = Matcher::new(b"abc", b"()b()", 1000, NoClock);
        let e = m.run(1, 0).unwrap().unwrap();
        assert_eq!(m.get(0, 1, e), Ok(Captured::Position(2)));
        assert_eq!(m.get(1, 1, e), Ok(Captured::Position(3)));
    }

    #[test]
    fn malformed_patterns_are_errors_not_panics() {
        for p in [
            "[a", "%", "(", ")", "%b", "%f", "(()", "%1", "[%", "[]", "[^]",
        ] {
            let mut m = Matcher::new(b"abc", p.as_bytes(), 1000, NoClock);
            for i in 0..=3 {
                m.reset();
                let _ = m.run(i, 0);
            }
        }
    }

    #[test]
    fn a_runaway_pattern_ends_by_the_step_budget() {
        let subject = "a".repeat(1_000_000);
        let mut m = Matcher::new(subject.as_bytes(), b".-.-.-b", 5_000_000, NoClock);
        assert_eq!(m.run(0, 0), Err(Stop::Steps));
    }

    #[test]
    fn deep_nesting_is_refused() {
        let pat = "(".repeat(300) + &")".repeat(300);
        let mut m = Matcher::new(b"a", pat.as_bytes(), 1_000_000, NoClock);
        assert!(matches!(m.run(0, 0), Err(Stop::Error(_))));
    }
}
