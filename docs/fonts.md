# Font

All fonts are bundled (`assets/fonts`, static files; no network access):
Inter for the interface, JetBrains Mono as the default terminal font, and DejaVu
Sans Mono as a selectable alternative. Licenses (SIL OFL 1.1 / Bitstream Vera):
`LICENSE-Inter.txt`, `LICENSE-JetBrainsMono.txt`, `LICENSE-DejaVu.txt`; see
[`THIRDPARTY.md`](https://github.com/chrweiss123/patina/blob/main/THIRDPARTY.md).

## Ligatures

Settings → General → Appearance → Ligatures (off by default; `ligatures = true` under
`[appearance]`). On, letter pairs such as `=>`, `==`, `<=` and `>=` are drawn as
one symbol where the font has them (JetBrains Mono does, DejaVu Sans Mono does
not). Pairs that contain a place where a line may break, such as `->`, `!=` and
`||`, stay two characters: the text engine shapes them as two words. Each character keeps its cell: the cursor, selections and search still
work per character, and a pair the cursor stands on is always drawn as two
characters, whatever the cursor's shape and while it blinks.

## Characters the font lacks

A character the terminal font does not have (emoji, Chinese, Japanese, Korean,
many symbols) is taken from another installed font. Patina bundles no emoji or
CJK font (they are large); install them from your distribution if such
characters show as empty boxes. Emoji come from a colour emoji font where one
is installed (Noto Color Emoji, Twemoji or JoyPixels, in this order), also when
another font has a plain version of them:

| Distribution          | Packages                                                |
|-----------------------|---------------------------------------------------------|
| Debian, Ubuntu        | `sudo apt install fonts-noto-color-emoji fonts-noto-cjk` |
| Fedora                | `sudo dnf install google-noto-emoji-color-fonts google-noto-sans-cjk-fonts` |
| Arch Linux            | `sudo pacman -S noto-fonts-emoji noto-fonts-cjk`         |

Restart Patina after installing fonts.

## Wide characters and emoji

Wide characters (CJK, most emoji) take two cells, narrow ones one; the widths
are the same as the shell, `vim` and `less` use (Unicode East Asian Width), so
the cursor and the command line stay in step. A glyph wider than its cells (a
colour emoji is a little wider than two cells of most fonts) is drawn slightly
smaller so it fits. Sequences that join several emoji into one picture (with a
zero-width joiner, skin tones, flags) are drawn as their parts, each with its
own width, as in most terminals.
