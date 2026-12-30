// SPDX-License-Identifier: GPL-3.0-or-later
//! The search of the settings window: titles, help and keys; case and accents do not matter.

use crate::schema::Schema;
use patina_ids::{ModuleId, MsgRef};

/// Longest query read (characters) and most words in it.
pub const MAX_QUERY: usize = 256;
pub const MAX_WORDS: usize = 8;
/// Most hits returned.
pub const MAX_HITS: usize = 200;
/// Longest text looked at per field (characters).
const MAX_FIELD: usize = 4096;

/// The localized text of a message of a module; the crate needs no Fluent.
pub trait Titles {
    fn text(&self, owner: &ModuleId, id: &MsgRef) -> String;
}

/// Where the best match was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Key,
    Section,
    Help,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub key: String,
    pub section: String,
    pub score: u32,
    pub field: Field,
}

/// Lower case, without accents (`é`→`e`, `ä`→`a`, `ß`→`ss`), combining marks dropped.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().take(MAX_FIELD).flat_map(char::to_lowercase) {
        match c {
            '\u{300}'..='\u{36f}' => {}
            'à'..='å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'æ' => out.push_str("ae"),
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
            'ď' | 'đ' => out.push('d'),
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
            'ĥ' | 'ħ' => out.push('h'),
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
            'ĵ' => out.push('j'),
            'ķ' => out.push('k'),
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => out.push('l'),
            'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
            'œ' => out.push_str("oe"),
            'ŕ' | 'ŗ' | 'ř' => out.push('r'),
            'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
            'ß' => out.push_str("ss"),
            'ţ' | 'ť' | 'ŧ' => out.push('t'),
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => out.push('u'),
            'ŵ' => out.push('w'),
            'ý' | 'ÿ' | 'ŷ' => out.push('y'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            c => out.push(c),
        }
    }
    out
}

/// 100 whole text, 80 start of the text, 60 start of a word, 30 inside; 0 no match.
fn grade(text: &str, word: &str) -> u32 {
    if text == word {
        return 100;
    }
    if text.starts_with(word) {
        return 80;
    }
    let mut inside = false;
    let mut prev_alnum = false;
    for (i, c) in text.char_indices() {
        let alnum = c.is_alphanumeric();
        if alnum && !prev_alnum && text[i..].starts_with(word) {
            return 60;
        }
        prev_alnum = alnum;
        inside = inside || text[i..].starts_with(word);
    }
    if inside {
        30
    } else {
        0
    }
}

/// The items that match every word of `query`, best first (equal scores keep the order of the
/// schema). Items whose `when` is false are included: the caller filters with `Item::visible`.
pub fn search(schema: &Schema, catalog: &dyn Titles, query: &str) -> Vec<Hit> {
    let q = fold(&query.chars().take(MAX_QUERY).collect::<String>());
    let words: Vec<&str> = q.split_whitespace().take(MAX_WORDS).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for section in &schema.sections {
        let section_title = fold(&catalog.text(&section.owner, &section.title));
        for item in &section.items {
            let title = fold(&catalog.text(&section.owner, &item.title));
            let key = fold(&item.key);
            let help = item
                .help
                .as_ref()
                .map(|h| fold(&catalog.text(&section.owner, h)))
                .unwrap_or_default();
            let mut total = 0;
            let mut best = (0, Field::Help);
            let mut all = true;
            for w in &words {
                let fields = [
                    (grade(&title, w) * 10, Field::Title),
                    (grade(&key, w) * 6, Field::Key),
                    (grade(&section_title, w) * 3, Field::Section),
                    (grade(&help, w) * 2, Field::Help),
                ];
                let top = fields.into_iter().max_by_key(|f| f.0).expect("four fields");
                if top.0 == 0 {
                    all = false;
                    break;
                }
                total += top.0;
                if top.0 > best.0 {
                    best = top;
                }
            }
            if all {
                hits.push(Hit {
                    key: item.key.clone(),
                    section: section.id.clone(),
                    score: total,
                    field: best.1,
                });
            }
        }
    }
    // Stable: equal scores stay in schema order.
    hits.sort_by_key(|h| std::cmp::Reverse(h.score));
    hits.truncate(MAX_HITS);
    hits
}
