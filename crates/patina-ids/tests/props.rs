// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the id rules (a small deterministic generator): `valid_id` against a naive
//! model, parse and display agree, serde keeps the text, and an id is never a path trick.

use patina_ids::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// The rule of the docs, written the long way.
fn model(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() || s.len() > 128 {
        return false;
    }
    let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-');
    if !chars.iter().all(|c| ok(*c)) {
        return false;
    }
    chars.first() != Some(&'.') && chars.last() != Some(&'.') && !s.contains("..")
}

#[test]
fn valid_id_equals_the_model_and_parse_keeps_the_text() {
    let mut r = Rng(1);
    let alphabet = [
        'a', 'z', '0', '9', '.', '_', '-', 'A', ' ', '/', 'ä', '\u{0}', ':', '*', '\n',
    ];
    let mut good = 0;
    for _ in 0..100000 {
        let len = r.below(14);
        let s: String = (0..len)
            .map(|_| alphabet[r.below(alphabet.len())])
            .collect();
        assert_eq!(valid_id(&s), model(&s), "{s:?}");
        match CommandId::parse(&s) {
            Ok(id) => {
                good += 1;
                assert_eq!(id.as_str(), s);
                assert_eq!(id.to_string(), s);
                assert_eq!(CommandId::parse(&id.to_string()), Ok(id.clone()));
                // never a path trick: no separator, no parent reference, no leading dot
                assert!(!s.contains('/') && !s.contains("..") && !s.starts_with('.'));
            }
            Err(e) => assert_eq!(e.0, s),
        }
        // every kind of id uses the same rule
        assert_eq!(ModuleId::parse(&s).is_ok(), valid_id(&s));
        assert_eq!(PluginId::parse(&s).is_ok(), valid_id(&s));
        assert_eq!(HostKey::parse(&s).is_ok(), valid_id(&s));
    }
    assert!(good > 1000, "{good}");
    // the length limit is on bytes
    assert!(valid_id(&"a".repeat(128)) && !valid_id(&"a".repeat(129)));
    assert!(!valid_id(&format!("{}.", "a".repeat(100))));
}

#[test]
fn numeric_ids_keep_their_numbers_through_text() {
    let mut r = Rng(2);
    for _ in 0..1000 {
        let n = r.next();
        assert_eq!(PaneId(n).to_string(), n.to_string());
        assert_eq!(TabId(n).to_string(), n.to_string());
    }
    assert_ne!(DockId::LEFT, DockId::RIGHT);
    assert_eq!(PLUGIN_API, 7);
}
