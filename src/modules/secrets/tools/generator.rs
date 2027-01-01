// SPDX-License-Identifier: GPL-3.0-or-later
//! The password generator: random passwords and passphrases from the operating system's random
//! numbers (`getrandom(2)`, through `vault2::crypto::random`), with an estimate of the entropy.
//!
//! * **Passwords**: a length of 8 to 128, any of four classes (lower case, upper case, digits,
//!   symbols), optionally without look-alike characters (`0 O o 1 l I |` and the like). Every
//!   chosen class appears at least once, the characters are drawn uniformly by rejection
//!   (no modulo bias) and the positions are shuffled with the same unbiased draw.
//! * **Passphrases**: 3 to 12 words from [`WORDS`], a separator, optionally a capital first
//!   letter and a digit at the end.
//!
//! **The word list** (`wordlist.txt`, 2048 words of 3 to 8 letters, one per line) was written
//! for Patina and belongs to the project (GPL-3.0-or-later). It is not the EFF "large wordlist":
//! that list is CC BY 3.0 US, which keeps the list under its own licence and asks for an
//! attribution; putting it into a GPL-3.0-or-later program would need a second licence notice
//! and a legal reading of how the two combine, which an own list does not. Nor is it a
//! diceware list of unknown origin. A list of 2048 words gives 11 bits per word; the default of
//! six words is 66 bits. The safety of a passphrase is in the random choice, not in the list
//! being secret: the list is public.
//!
//! Results are [`SecretValue`]s (locked memory, wiped on drop); working buffers are wiped.

use zeroize::Zeroizing;

use super::super::vault::SecretValue;
use super::super::vault2::crypto::random;

pub const WORDS_TEXT: &str = include_str!("wordlist.txt");

pub const MIN_LENGTH: usize = 8;
pub const MAX_LENGTH: usize = 128;
pub const MIN_WORDS: usize = 3;
pub const MAX_WORDS: usize = 12;

const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";
const SYMBOLS: &str = "!#$%&*+-.:;<=>?@^_~";
/// Characters that are easy to mistake for each other in print or on screen.
const AMBIGUOUS: &str = "0Oo1lI|5S2Z8B";

/// Why nothing was generated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenError {
    /// The length or the number of words is outside its range, or shorter than the number of
    /// classes.
    Length,
    /// No class chosen.
    NoClass,
    /// The system gave no random numbers.
    Random,
}

impl std::fmt::Display for GenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::i18n::tr;
        f.write_str(match self {
            GenError::Length => tr("The length is outside the allowed range."),
            GenError::NoClass => tr("Choose at least one kind of character."),
            GenError::Random => tr("The system could not give random numbers."),
        })
    }
}

/// What a random password is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasswordSpec {
    pub length: usize,
    pub lower: bool,
    pub upper: bool,
    pub digits: bool,
    pub symbols: bool,
    /// Leave out characters that look alike (`0 O 1 l I |` and some more).
    pub no_ambiguous: bool,
}

impl Default for PasswordSpec {
    fn default() -> Self {
        PasswordSpec {
            length: 20,
            lower: true,
            upper: true,
            digits: true,
            symbols: true,
            no_ambiguous: false,
        }
    }
}

impl PasswordSpec {
    /// The alphabets of the chosen classes (after the ambiguous ones are taken out).
    fn classes(&self) -> Vec<Vec<u8>> {
        [
            (self.lower, LOWER),
            (self.upper, UPPER),
            (self.digits, DIGITS),
            (self.symbols, SYMBOLS),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, set)| {
            set.bytes()
                .filter(|byte| !self.no_ambiguous || !AMBIGUOUS.as_bytes().contains(byte))
                .collect()
        })
        .collect()
    }

    fn check(&self) -> Result<Vec<Vec<u8>>, GenError> {
        let classes = self.classes();
        if classes.is_empty() {
            return Err(GenError::NoClass);
        }
        if !(MIN_LENGTH..=MAX_LENGTH).contains(&self.length) || self.length < classes.len() {
            return Err(GenError::Length);
        }
        Ok(classes)
    }

    /// The entropy of the result in bits, as an estimate: the length times the size of the
    /// alphabet, less what "every class at least once" takes away (a lower bound within a bit
    /// or two for any length of 8 or more).
    pub fn entropy_bits(&self) -> f64 {
        let Ok(classes) = self.check() else {
            return 0.0;
        };
        let alphabet: usize = classes.iter().map(Vec::len).sum();
        let all = self.length as f64 * (alphabet as f64).log2();
        // The share of strings that miss a class: at most the sum over the classes of
        // (1 - class/alphabet)^length; take the log of what is left.
        let miss: f64 = classes
            .iter()
            .map(|class| (1.0 - class.len() as f64 / alphabet as f64).powi(self.length as i32))
            .sum();
        all + (1.0 - miss.min(0.5)).log2()
    }
}

/// What a passphrase is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassphraseSpec {
    pub words: usize,
    pub separator: String,
    pub capitalize: bool,
    /// A digit after the last word.
    pub number: bool,
}

impl Default for PassphraseSpec {
    fn default() -> Self {
        PassphraseSpec {
            words: 6,
            separator: "-".to_owned(),
            capitalize: false,
            number: false,
        }
    }
}

impl PassphraseSpec {
    /// The entropy in bits: the words drawn from the list, and the digit if there is one. The
    /// separator and the capital letters are fixed, they add nothing.
    pub fn entropy_bits(&self) -> f64 {
        let per_word = (words().len() as f64).log2();
        self.words as f64 * per_word + if self.number { 10f64.log2() } else { 0.0 }
    }
}

/// The word list.
pub fn words() -> Vec<&'static str> {
    WORDS_TEXT.lines().filter(|word| !word.is_empty()).collect()
}

/// A uniform number below `bound` (1 to 2^32), by rejection: no modulo bias.
fn below(bound: usize) -> Result<usize, GenError> {
    debug_assert!((1..=1 << 32).contains(&bound));
    let bound = bound as u64;
    // The largest multiple of `bound` that fits 2^32; draws above it are thrown away.
    let limit = (1u64 << 32) / bound * bound;
    loop {
        let bytes = Zeroizing::new(random::<4>().map_err(|_| GenError::Random)?);
        let draw = u64::from(u32::from_be_bytes(*bytes));
        if draw < limit {
            return Ok((draw % bound) as usize);
        }
    }
}

/// A random password.
pub fn password(spec: &PasswordSpec) -> Result<SecretValue, GenError> {
    let classes = spec.check()?;
    let alphabet: Vec<u8> = classes.iter().flatten().copied().collect();
    let mut out: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::with_capacity(spec.length));
    // One of each class first, then the rest from everything; shuffled below.
    for class in &classes {
        out.push(class[below(class.len())?]);
    }
    while out.len() < spec.length {
        out.push(alphabet[below(alphabet.len())?]);
    }
    // Fisher-Yates.
    for i in (1..out.len()).rev() {
        let j = below(i + 1)?;
        out.swap(i, j);
    }
    Ok(SecretValue::new(&out))
}

/// A random passphrase.
pub fn passphrase(spec: &PassphraseSpec) -> Result<SecretValue, GenError> {
    if !(MIN_WORDS..=MAX_WORDS).contains(&spec.words) {
        return Err(GenError::Length);
    }
    // The separator is one short piece of text from the user: no control characters, so a
    // passphrase never carries a line break into a terminal or a file.
    if spec.separator.chars().count() > 3 || spec.separator.chars().any(char::is_control) {
        return Err(GenError::Length);
    }
    let list = words();
    // Room for the longest result at once: a growing String leaves its old buffers (parts of
    // the passphrase) unwiped on the heap. A capital takes at most 3 bytes more (`to_uppercase`).
    let longest = list.iter().map(|word| word.len()).max().unwrap_or(0) + 3;
    let capacity = spec.words * longest + (spec.words - 1) * spec.separator.len() + 1;
    let mut out: Zeroizing<String> = Zeroizing::new(String::with_capacity(capacity));
    let reserved = out.capacity();
    for index in 0..spec.words {
        if index > 0 {
            out.push_str(&spec.separator);
        }
        let word = list[below(list.len())?];
        if spec.capitalize {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                out.extend(first.to_uppercase());
                out.push_str(chars.as_str());
            }
        } else {
            out.push_str(word);
        }
    }
    if spec.number {
        out.push(char::from(b'0' + below(10)? as u8));
    }
    debug_assert!(out.capacity() == reserved, "the passphrase buffer grew");
    Ok(SecretValue::new(out.as_bytes()))
}

/// A rough estimate in bits for a password someone typed: the length times the size of the
/// character classes used. It overstates words and patterns (it is no cracker); the page shows
/// it as a hint for passwords the user made, and the exact figure for generated ones.
pub fn typed_estimate_bits(text: &str) -> f64 {
    let mut size = 0usize;
    if text.chars().any(|c| c.is_ascii_lowercase()) {
        size += 26;
    }
    if text.chars().any(|c| c.is_ascii_uppercase()) {
        size += 26;
    }
    if text.chars().any(|c| c.is_ascii_digit()) {
        size += 10;
    }
    if text.chars().any(|c| c.is_ascii_punctuation() || c == ' ') {
        size += 33;
    }
    if !text.is_ascii() {
        size += 100;
    }
    if size == 0 {
        return 0.0;
    }
    // Repeated characters count once: "aaaaaaaa" is not eight draws.
    let mut distinct: Vec<char> = text.chars().collect();
    distinct.sort_unstable();
    distinct.dedup();
    distinct.len() as f64 * (size as f64).log2()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &SecretValue) -> String {
        value.as_str().unwrap().to_owned()
    }

    #[test]
    fn the_word_list_is_clean_unique_and_2048_long() {
        let list = words();
        assert_eq!(list.len(), 2048);
        let mut sorted = list.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 2048, "duplicates");
        assert!(list
            .iter()
            .all(|w| (3..=8).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_lowercase())));
        assert_eq!(PassphraseSpec::default().entropy_bits(), 66.0);
    }

    #[test]
    fn a_password_has_the_length_and_every_chosen_class() {
        for _ in 0..200 {
            let spec = PasswordSpec {
                length: 8,
                ..PasswordSpec::default()
            };
            let value = text(&password(&spec).unwrap());
            assert_eq!(value.len(), 8);
            assert!(value.bytes().any(|b| b.is_ascii_lowercase()));
            assert!(value.bytes().any(|b| b.is_ascii_uppercase()));
            assert!(value.bytes().any(|b| b.is_ascii_digit()));
            assert!(value.bytes().any(|b| SYMBOLS.as_bytes().contains(&b)));
        }
    }

    #[test]
    fn only_the_chosen_classes_and_never_an_ambiguous_character_when_asked() {
        let spec = PasswordSpec {
            length: 128,
            lower: true,
            upper: false,
            digits: true,
            symbols: false,
            no_ambiguous: true,
        };
        for _ in 0..50 {
            let value = text(&password(&spec).unwrap());
            assert!(value
                .bytes()
                .all(|b| (b.is_ascii_lowercase() || b.is_ascii_digit())
                    && !AMBIGUOUS.as_bytes().contains(&b)));
        }
    }

    #[test]
    fn bad_specs_are_refused() {
        let none = PasswordSpec {
            lower: false,
            upper: false,
            digits: false,
            symbols: false,
            ..PasswordSpec::default()
        };
        assert_eq!(password(&none).err(), Some(GenError::NoClass));
        for length in [0, 7, 129, usize::MAX] {
            let spec = PasswordSpec {
                length,
                ..PasswordSpec::default()
            };
            assert_eq!(password(&spec).err(), Some(GenError::Length));
        }
        for words in [0, 2, 13] {
            let spec = PassphraseSpec {
                words,
                ..PassphraseSpec::default()
            };
            assert_eq!(passphrase(&spec).err(), Some(GenError::Length));
        }
        let spec = PassphraseSpec {
            separator: "\n".into(),
            ..PassphraseSpec::default()
        };
        assert_eq!(passphrase(&spec).err(), Some(GenError::Length));
        let spec = PassphraseSpec {
            separator: "abcd".into(),
            ..PassphraseSpec::default()
        };
        assert_eq!(passphrase(&spec).err(), Some(GenError::Length));
    }

    #[test]
    fn the_buffer_of_a_passphrase_never_grows_and_leaves_no_unwiped_copy() {
        // `passphrase` asserts (in test builds) that its buffer kept the capacity it reserved.
        for (words, separator) in [(MAX_WORDS, "€€€"), (MIN_WORDS, ""), (6, "-")] {
            for (capitalize, number) in [(true, true), (false, false)] {
                let spec = PassphraseSpec {
                    words,
                    separator: separator.into(),
                    capitalize,
                    number,
                };
                for _ in 0..20 {
                    assert!(passphrase(&spec).is_ok());
                }
            }
        }
    }

    #[test]
    fn a_passphrase_is_words_from_the_list_with_the_form_asked_for() {
        let list = words();
        let spec = PassphraseSpec {
            words: 5,
            separator: " ".into(),
            capitalize: true,
            number: true,
        };
        for _ in 0..50 {
            let value = text(&passphrase(&spec).unwrap());
            let (body, digit) = value.split_at(value.len() - 1);
            assert!(digit.bytes().all(|b| b.is_ascii_digit()));
            let parts: Vec<&str> = body.split(' ').collect();
            assert_eq!(parts.len(), 5);
            for part in parts {
                assert!(part.chars().next().unwrap().is_uppercase());
                assert!(list.contains(&part.to_lowercase().as_str()));
            }
        }
    }

    #[test]
    fn draws_are_unbiased_and_do_not_repeat() {
        // Every value below 7 comes up about equally often (the chance of a deviation of 15% in
        // 7000 draws by luck is below 1e-9).
        let mut counts = [0u32; 7];
        for _ in 0..7000 {
            counts[below(7).unwrap()] += 1;
        }
        assert!(
            counts.iter().all(|&c| (850..=1150).contains(&c)),
            "{counts:?}"
        );
        let a = password(&PasswordSpec::default()).unwrap();
        let b = password(&PasswordSpec::default()).unwrap();
        assert!(!a.ct_eq(&b));
        assert_eq!(below(1).unwrap(), 0);
    }

    #[test]
    fn the_entropy_estimates_follow_the_alphabet_and_the_length() {
        let digits = PasswordSpec {
            length: 10,
            lower: false,
            upper: false,
            digits: true,
            symbols: false,
            no_ambiguous: false,
        };
        assert!((digits.entropy_bits() - 10.0 * 10f64.log2()).abs() < 1e-9);
        let full = PasswordSpec::default();
        assert!(full.entropy_bits() > 120.0 && full.entropy_bits() < 20.0 * 6.5);
        let ambiguous = PasswordSpec {
            no_ambiguous: true,
            ..full
        };
        assert!(ambiguous.entropy_bits() < full.entropy_bits());
        assert_eq!(PasswordSpec { length: 3, ..full }.entropy_bits(), 0.0);
        let phrase = PassphraseSpec {
            number: true,
            ..PassphraseSpec::default()
        };
        assert!((phrase.entropy_bits() - (66.0 + 10f64.log2())).abs() < 1e-9);
        assert!(typed_estimate_bits("aaaaaaaa") < typed_estimate_bits("abcdefgh"));
        assert_eq!(typed_estimate_bits(""), 0.0);
    }

    #[test]
    fn texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("generator.rs"));
    }
}
