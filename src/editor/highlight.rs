// SPDX-License-Identifier: GPL-3.0-or-later
//! The input editor's colours: an iced text highlighter over [`super::lex`], with the bracket
//! or quote pairing with the one at the cursor in the accent colour and the first one left
//! open in the warning colour. Colours from the theme's tokens; nothing is inserted or changed.
//!
//! The two marks change only the colour, never the face: the text shaper takes the face of
//! a plain ASCII word from its first character, so a bold quote would make `"ok` bold and
//! leave the closing quote of `done)"` regular. A colour is kept per character.

use std::ops::Range;

use iced::advanced::text::highlighter::{Format, Highlighter};
use iced::font::Weight;
use iced::Font;

use super::lex::{self, State, Token};
use crate::theme;

/// What the highlighter needs besides the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The pair at the cursor: (line, byte in the line) of both characters.
    pub pair: Option<[(usize, usize); 2]>,
    /// The first quote or bracket left open: (line, byte in the line).
    pub unclosed: Option<(usize, usize)>,
    /// The colour scheme (the colours are worked out again when it changes).
    pub scheme: crate::schemes::Scheme,
    /// The field's font (commands are shown in its bold face).
    pub font: Font,
    /// Presentation mode's masking (`present_view::generation`): what it masks is drawn
    /// invisible.
    pub masking: Option<u64>,
}

/// A piece of a line: what it is, in which font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub token: Token,
    pub font: Font,
    /// Presentation mode masks it: drawn invisible.
    pub hidden: bool,
}

/// `tokens` cut where the `hidden` ranges (sorted) begin and end, each piece with whether
/// it is hidden.
fn hide(
    tokens: Vec<(Range<usize>, Token)>,
    hidden: &[Range<usize>],
) -> Vec<(Range<usize>, Token, bool)> {
    let mut out = Vec::with_capacity(tokens.len());
    for (range, token) in tokens {
        let mut at = range.start;
        for cut in hidden
            .iter()
            .filter(|cut| cut.start < range.end && range.start < cut.end)
        {
            if at < cut.start {
                out.push((at..cut.start, token, false));
            }
            let end = cut.end.min(range.end);
            out.push((at.max(cut.start)..end, token, true));
            at = end;
        }
        if at < range.end {
            out.push((at..range.end, token, false));
        }
    }
    out
}

/// The highlighter of the field.
pub struct Shell {
    /// What each line starts with (`starts[i]`: the state before line `i`).
    starts: Vec<State>,
    current: usize,
    settings: Settings,
}

/// `tokens` with the character at byte `at` (of `len` bytes) marked as `token`.
fn mark(
    tokens: Vec<(Range<usize>, Token)>,
    at: usize,
    len: usize,
    token: Token,
) -> Vec<(Range<usize>, Token)> {
    let mut out = Vec::with_capacity(tokens.len() + 2);
    for (range, kind) in tokens {
        if at >= range.end || at + len <= range.start {
            out.push((range, kind));
            continue;
        }
        if range.start < at {
            out.push((range.start..at, kind));
        }
        out.push((at..at + len, token));
        if at + len < range.end {
            out.push((at + len..range.end, kind));
        }
    }
    out
}

impl Highlighter for Shell {
    type Settings = Settings;
    type Highlight = Mark;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Mark)>;

    fn new(settings: &Settings) -> Self {
        Self {
            starts: vec![State::default()],
            current: 0,
            settings: settings.clone(),
        }
    }

    fn update(&mut self, settings: &Settings) {
        self.settings = settings.clone();
        self.current = 0;
        self.starts.truncate(1);
    }

    fn change_line(&mut self, line: usize) {
        self.current = self.current.min(line);
        self.starts.truncate(self.current + 1);
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        let index = self.current;
        let mut state = self.starts.get(index).copied().unwrap_or_default();
        let mut tokens = lex::line_tokens(line, &mut state);
        let width = |at: usize| line[at..].chars().next().map_or(0, char::len_utf8);
        let marks = self
            .settings
            .pair
            .into_iter()
            .flatten()
            .map(|place| (place, Token::Pair))
            .chain(self.settings.unclosed.map(|place| (place, Token::Unclosed)));
        for ((row, at), token) in marks {
            if row == index
                && line.is_char_boundary(at.min(line.len()))
                && width(at.min(line.len())) > 0
            {
                tokens = mark(tokens, at, width(at), token);
            }
        }
        self.starts.truncate(index + 1);
        self.starts.push(state);
        self.current = index + 1;
        let font = self.settings.font;
        let hidden = if self.settings.masking.is_some() {
            crate::present_view::hidden(line)
        } else {
            Vec::new()
        };
        hide(tokens, &hidden)
            .into_iter()
            .map(|(range, token, hidden)| {
                (
                    range,
                    Mark {
                        token,
                        font,
                        hidden,
                    },
                )
            })
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn current_line(&self) -> usize {
        self.current
    }
}

/// The colour and font of a piece.
pub fn format(mark: &Mark, _: &iced::Theme) -> Format<Font> {
    let t = theme::tokens();
    let bold = Font {
        weight: Weight::Bold,
        ..mark.font
    };
    let (color, font) = match mark.token {
        Token::Command => (Some(t.verdigris_text), Some(bold)),
        Token::Option => (Some(t.copper_text), None),
        Token::Str => (Some(t.info_text), None),
        Token::Var => (Some(t.copper_text_strong), None),
        Token::Op | Token::Comment => (Some(t.text_tertiary), None),
        Token::Plain => (None, None),
        // Colour only: see the module comment.
        Token::Pair => (Some(t.verdigris_text), None),
        Token::Unclosed => (Some(t.live_text), None),
    };
    if mark.hidden {
        return Format {
            color: Some(iced::Color::TRANSPARENT),
            font,
        };
    }
    Format { color, font }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            pair: None,
            unclosed: None,
            scheme: crate::schemes::Scheme::PatinaDark,
            font: Font::MONOSPACE,
            masking: None,
        }
    }

    #[test]
    fn masked_pieces_are_cut_out_and_hidden() {
        let tokens = vec![(0..4, Token::Command), (4..20, Token::Plain)];
        assert_eq!(
            hide(tokens, &[5..13, 30..31]),
            [
                (0..4, Token::Command, false),
                (4..5, Token::Plain, false),
                (5..13, Token::Plain, true),
                (13..20, Token::Plain, false),
            ]
        );
        let hidden = Mark {
            token: Token::Command,
            font: Font::MONOSPACE,
            hidden: true,
        };
        let format = format(&hidden, &iced::Theme::Dark);
        assert_eq!(format.color, Some(iced::Color::TRANSPARENT));
    }

    fn run(highlighter: &mut Shell, line: &str) -> Vec<(String, Token)> {
        highlighter
            .highlight_line(line)
            .map(|(range, mark)| (line[range].to_owned(), mark.token))
            .collect()
    }

    #[test]
    fn lines_carry_their_state_and_marks_split_pieces() {
        let mut shell = Shell::new(&settings());
        assert_eq!(
            run(&mut shell, "echo \"a"),
            [
                ("echo".to_owned(), Token::Command),
                (" ".to_owned(), Token::Plain),
                ("\"a".to_owned(), Token::Str)
            ]
        );
        assert_eq!(shell.current_line(), 1);
        assert_eq!(
            run(&mut shell, "b\" ls"),
            [
                ("b\"".to_owned(), Token::Str),
                (" ls".to_owned(), Token::Plain)
            ]
        );
        // A changed first line: highlighted again from there.
        shell.change_line(0);
        assert_eq!(shell.current_line(), 0);
        assert_eq!(run(&mut shell, "ls")[0], ("ls".to_owned(), Token::Command));
        // The pair and the open quote are marked, one character each.
        shell.update(&Settings {
            pair: Some([(0, 4), (1, 0)]),
            unclosed: Some((0, 0)),
            ..settings()
        });
        assert_eq!(shell.current_line(), 0);
        let first = run(&mut shell, "echo(ä");
        assert_eq!(first[0], ("e".to_owned(), Token::Unclosed));
        assert_eq!(first[1], ("cho".to_owned(), Token::Command));
        assert!(first.contains(&("(".to_owned(), Token::Pair)), "{first:?}");
        let second = run(&mut shell, ")x");
        assert_eq!(second[0], (")".to_owned(), Token::Pair));
        // A mark beyond the line or inside a character is ignored.
        shell.update(&Settings {
            pair: Some([(0, 99), (0, 1)]),
            ..settings()
        });
        assert_eq!(run(&mut shell, "ä"), [("ä".to_owned(), Token::Command)]);
    }

    #[test]
    fn every_piece_has_a_colour_from_the_theme() {
        for token in [
            Token::Command,
            Token::Option,
            Token::Str,
            Token::Var,
            Token::Op,
            Token::Comment,
            Token::Pair,
            Token::Unclosed,
        ] {
            let format = format(
                &Mark {
                    token,
                    font: Font::MONOSPACE,
                    hidden: false,
                },
                &iced::Theme::Dark,
            );
            assert!(format.color.is_some(), "{token:?}");
        }
        let plain = format(
            &Mark {
                token: Token::Plain,
                font: Font::MONOSPACE,
                hidden: false,
            },
            &iced::Theme::Dark,
        );
        assert_eq!(plain, Format::default());
        let command = format(
            &Mark {
                token: Token::Command,
                font: Font::MONOSPACE,
                hidden: false,
            },
            &iced::Theme::Dark,
        );
        assert_eq!(command.font.map(|font| font.weight), Some(Weight::Bold));
    }

    #[test]
    fn the_marks_of_one_character_keep_the_regular_face() {
        // A bold face on one character of a word is shaped for the whole word (or not at
        // all), so the pair and the open quote are shown in colour only.
        for token in [Token::Pair, Token::Unclosed] {
            let format = format(
                &Mark {
                    token,
                    font: Font::MONOSPACE,
                    hidden: false,
                },
                &iced::Theme::Dark,
            );
            assert_eq!(format.font, None, "{token:?}");
            assert!(format.color.is_some(), "{token:?}");
        }
    }
}
