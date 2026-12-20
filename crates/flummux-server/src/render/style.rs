//! How pane borders look: tmux style strings and the [`Look`] the renderer
//! draws with.

use flummux_config::{BorderLines, Options, PulseEffect};
use flummux_protocol::{Attrs, Cell, Color};

use super::highlight::{HIGHLIGHT_PANE_COLOUR, PulseOptions};
use super::ripple::Ripple;
use crate::settings::SettingsError;

/// How a border cell is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BorderStyle {
    /// The border's foreground colour.
    pub(crate) fg: Color,
    /// The border's background colour.
    pub(crate) bg: Color,
    /// The border's text attributes.
    pub(crate) attrs: Attrs,
}

impl BorderStyle {
    /// The terminal's default colours and no attributes.
    pub(crate) const PLAIN: Self = Self {
        fg: Color::Default,
        bg: Color::Default,
        attrs: Attrs::EMPTY,
    };

    /// `ch` as a normal cell in this style.
    pub(crate) fn cell(self, ch: char) -> Cell {
        Cell {
            ch,
            fg: self.fg,
            bg: self.bg,
            attrs: self.attrs,
            ..Cell::blank()
        }
    }
}

impl Default for BorderStyle {
    fn default() -> Self {
        Self::PLAIN
    }
}

/// Everything configurable about how borders are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Look {
    /// The style of ordinary border cells.
    pub(crate) border: BorderStyle,
    /// The style of border cells next to the active pane.
    pub(crate) active_border: BorderStyle,
    /// The line-drawing set.
    pub(crate) lines: BorderLines,
    /// The highlight pulse.
    pub(crate) pulse: PulseOptions,
    /// The colour of a pulse someone asked for with `highlight-pane`.
    pub(crate) highlight_pane: Color,
    /// The style of the selection in copy mode.
    pub(crate) mode: BorderStyle,
    /// The style of the search matches on show in copy mode.
    pub(crate) copy_match: BorderStyle,
    /// The style of the search match that holds the copy-mode cursor.
    pub(crate) copy_current_match: BorderStyle,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            border: BorderStyle::PLAIN,
            active_border: BorderStyle {
                fg: Color::Indexed(2),
                ..BorderStyle::PLAIN
            },
            lines: BorderLines::Single,
            pulse: PulseOptions::default(),
            highlight_pane: HIGHLIGHT_PANE_COLOUR,
            mode: BorderStyle {
                fg: Color::Indexed(0),
                bg: Color::Indexed(3),
                ..BorderStyle::PLAIN
            },
            copy_match: BorderStyle {
                fg: Color::Indexed(0),
                bg: Color::Indexed(6),
                ..BorderStyle::PLAIN
            },
            copy_current_match: BorderStyle {
                fg: Color::Indexed(0),
                bg: Color::Indexed(5),
                ..BorderStyle::PLAIN
            },
        }
    }
}

impl Look {
    /// The look the `[options]` table describes.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] at the option whose style or colour does not parse.
    pub(crate) fn from_options(options: &Options) -> Result<Look, SettingsError> {
        let style = |name: &str, text: &str| {
            parse_style(text).map_err(|message| SettingsError::option(name, message))
        };
        let highlight = parse_colour(&options.pane_highlight_colour)
            .map_err(|message| SettingsError::option("pane-highlight-colour", message))?;
        let highlight_pane = parse_colour(&options.highlight_pane_colour)
            .map_err(|message| SettingsError::option("highlight-pane-colour", message))?;
        let pulse_has = |effect| options.pane_highlight_pulse.contains(&effect);
        Ok(Look {
            border: style("pane-border-style", &options.pane_border_style)?,
            active_border: style(
                "pane-active-border-style",
                &options.pane_active_border_style,
            )?,
            lines: options.pane_border_lines,
            pulse: PulseOptions {
                colour: pulse_has(PulseEffect::Colour),
                brightness: pulse_has(PulseEffect::Brightness),
                highlight,
                ripple: pulse_has(PulseEffect::Ripple).then_some(Ripple {
                    depth: options.highlight_ripple_depth,
                    width: options.highlight_ripple_width,
                    colour: highlight_pane,
                    direction: options.highlight_ripple_direction,
                }),
            },
            highlight_pane,
            mode: style("mode-style", &options.mode_style)?,
            copy_match: style("copy-mode-match-style", &options.copy_mode_match_style)?,
            copy_current_match: style(
                "copy-mode-current-match-style",
                &options.copy_mode_current_match_style,
            )?,
        })
    }
}

/// The eight base colour names, in palette order.
const COLOUR_NAMES: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

/// Attribute words and the attribute each sets.
const ATTRIBUTE_WORDS: [(&str, Attrs); 8] = [
    ("bold", Attrs::BOLD),
    ("dim", Attrs::DIM),
    ("italics", Attrs::ITALIC),
    ("underscore", Attrs::UNDERLINE),
    ("blink", Attrs::BLINK),
    ("reverse", Attrs::REVERSE),
    ("hidden", Attrs::HIDDEN),
    ("strikethrough", Attrs::STRIKE),
];

/// One word of a style string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StyleWord {
    /// `fg=COLOUR`: the foreground colour.
    Fg(Color),
    /// `bg=COLOUR`: the background colour.
    Bg(Color),
    /// `default`: back to the base style.
    Default,
    /// `none`: no attributes.
    None,
    /// An attribute word such as `bold`: sets the attribute.
    Set(Attrs),
    /// `no` and an attribute word, such as `noreverse`: clears the attribute.
    Clear(Attrs),
}

/// Parses a tmux style string such as `fg=colour238,bg=#1e1e2e,bold`.
///
/// Words are separated by commas or spaces. `default` resets everything
/// before it and `none` clears the attributes. The error has no location.
pub(crate) fn parse_style(s: &str) -> Result<BorderStyle, String> {
    Ok(apply_style(
        BorderStyle::PLAIN,
        &parse_style_words(s)?,
        BorderStyle::PLAIN,
    ))
}

/// Parses the words of a tmux style string, separated by commas or spaces:
/// `fg=COLOUR`, `bg=COLOUR`, `default`, `none`, an attribute word, or `no`
/// and an attribute word. The error names the first word that is none of
/// these and has no location.
pub(crate) fn parse_style_words(s: &str) -> Result<Vec<StyleWord>, String> {
    let words = s.split(|c: char| c == ',' || c.is_whitespace());
    words
        .filter(|w| !w.is_empty())
        .map(parse_style_word)
        .collect()
}

/// One word of a style string.
fn parse_style_word(word: &str) -> Result<StyleWord, String> {
    let attribute = |name: &str| {
        ATTRIBUTE_WORDS
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, attr)| *attr)
    };
    if is_status_line_word(word) {
        Err(format!("{word} is not supported"))
    } else if let Some(colour) = word.strip_prefix("fg=") {
        parse_colour(colour).map(StyleWord::Fg)
    } else if let Some(colour) = word.strip_prefix("bg=") {
        parse_colour(colour).map(StyleWord::Bg)
    } else if word == "default" {
        Ok(StyleWord::Default)
    } else if word == "none" {
        Ok(StyleWord::None)
    } else if let Some(attr) = attribute(word) {
        Ok(StyleWord::Set(attr))
    } else if let Some(attr) = word.strip_prefix("no").and_then(attribute) {
        Ok(StyleWord::Clear(attr))
    } else {
        Err(format!("unknown style \"{word}\""))
    }
}

/// Whether `word` is one of tmux's status line style words, which flummux
/// does not have.
fn is_status_line_word(word: &str) -> bool {
    ["align=", "fill=", "list=", "range="]
        .iter()
        .any(|prefix| word.starts_with(prefix))
        || ["norange", "nolist", "push-default", "pop-default"].contains(&word)
}

/// `style` with `words` applied in order, where `default` returns to `base`.
pub(crate) fn apply_style(
    mut style: BorderStyle,
    words: &[StyleWord],
    base: BorderStyle,
) -> BorderStyle {
    for word in words {
        match *word {
            StyleWord::Fg(colour) => style.fg = colour,
            StyleWord::Bg(colour) => style.bg = colour,
            StyleWord::Default => style = base,
            StyleWord::None => style.attrs = Attrs::EMPTY,
            StyleWord::Set(attr) => style.attrs.insert(attr),
            StyleWord::Clear(attr) => style.attrs = style.attrs.without(attr),
        }
    }
    style
}

/// Parses a colour: `default`, a base name, `bright<name>`, `colourN` or
/// `colorN` (N from 0 to 255) or `#rrggbb`.
pub(crate) fn parse_colour(s: &str) -> Result<Color, String> {
    if s == "default" {
        return Ok(Color::Default);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex).ok_or_else(|| format!("bad hex colour \"{s}\": expected #rrggbb"));
    }
    if let Some(number) = s.strip_prefix("colour").or_else(|| s.strip_prefix("color")) {
        return number
            .parse::<u8>()
            .map(Color::Indexed)
            .map_err(|_| format!("bad colour number \"{number}\": expected 0 to 255"));
    }
    let (name, offset) = s.strip_prefix("bright").map_or((s, 0), |n| (n, 8));
    COLOUR_NAMES
        .iter()
        .position(|candidate| *candidate == name)
        .and_then(|index| u8::try_from(index + offset).ok())
        .map(Color::Indexed)
        .ok_or_else(|| format!("unknown colour \"{s}\""))
}

/// The colour of six hex digits.
fn parse_hex(hex: &str) -> Option<Color> {
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some(Color::Rgb(channel(0)?, channel(2)?, channel(4)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_config::RippleDirection;

    fn style(fg: Color, bg: Color, attrs: Attrs) -> BorderStyle {
        BorderStyle { fg, bg, attrs }
    }

    #[test]
    fn parses_tmux_styles() {
        let plain = BorderStyle::PLAIN;
        let fg = |fg| BorderStyle { fg, ..plain };
        assert_eq!(parse_style("fg=green"), Ok(fg(Color::Indexed(2))));
        assert_eq!(
            parse_style("fg=colour238,bg=#1e1e2e,bold"),
            Ok(style(
                Color::Indexed(238),
                Color::Rgb(0x1e, 0x1e, 0x2e),
                Attrs::BOLD
            ))
        );
        assert_eq!(
            parse_style("fg=brightred dim"),
            Ok(style(Color::Indexed(9), Color::Default, Attrs::DIM))
        );
        assert_eq!(parse_style("default"), Ok(plain));
        assert_eq!(parse_style("bold,none"), Ok(plain));
        assert_eq!(parse_style("fg=color7"), Ok(fg(Color::Indexed(7))));
        assert_eq!(parse_style("fg=red, bold , default"), Ok(plain));
        assert_eq!(parse_style(""), Ok(plain));
    }

    #[test]
    fn every_attribute_word_sets_its_attribute() {
        let all = "bold dim italics underscore blink reverse hidden strikethrough";
        let parsed = parse_style(all).unwrap().attrs;
        for (name, attr) in ATTRIBUTE_WORDS {
            assert!(parsed.contains(attr), "{name}");
        }
    }

    #[test]
    fn colour_names_map_to_the_palette() {
        for (index, name) in COLOUR_NAMES.iter().enumerate() {
            let index = u8::try_from(index).unwrap();
            assert_eq!(parse_colour(name), Ok(Color::Indexed(index)));
            assert_eq!(
                parse_colour(&format!("bright{name}")),
                Ok(Color::Indexed(index + 8))
            );
        }
        assert_eq!(parse_colour("default"), Ok(Color::Default));
        assert_eq!(parse_colour("colour255"), Ok(Color::Indexed(255)));
    }

    #[test]
    fn style_errors() {
        assert_eq!(
            parse_style("fg=grene"),
            Err("unknown colour \"grene\"".into())
        );
        assert_eq!(parse_style("blod"), Err("unknown style \"blod\"".into()));
        let number = parse_style("fg=colour256").unwrap_err();
        assert!(
            number.contains("colour number") && number.contains("256"),
            "{number}"
        );
        let hex = parse_style("fg=#12345").unwrap_err();
        assert!(hex.contains("#12345") && hex.contains("#rrggbb"), "{hex}");
        assert!(parse_colour("#12345g").is_err());
        assert!(parse_colour("#é23456").is_err());
        assert!(parse_colour("colour").is_err());
    }

    #[test]
    fn no_before_an_attribute_clears_it() {
        assert_eq!(
            parse_style("bold,reverse,noreverse"),
            Ok(style(Color::Default, Color::Default, Attrs::BOLD))
        );
        assert_eq!(parse_style("nobold"), Ok(BorderStyle::PLAIN));
        assert_eq!(
            parse_style("noblod"),
            Err("unknown style \"noblod\"".into())
        );
    }

    #[test]
    fn default_returns_to_the_base() {
        let base = BorderStyle {
            attrs: Attrs::REVERSE,
            ..BorderStyle::PLAIN
        };
        let red_bold = style(Color::Indexed(1), Color::Default, Attrs::BOLD);
        let words = parse_style_words("default dim").unwrap();
        let mut expected = base;
        expected.attrs.insert(Attrs::DIM);
        assert_eq!(apply_style(red_bold, &words, base), expected);
        assert_eq!(
            apply_style(red_bold, &parse_style_words("fg=green").unwrap(), base).fg,
            Color::Indexed(2)
        );
    }

    #[test]
    fn the_default_look_is_todays_look() {
        let look = Look::default();
        assert_eq!(look.border, BorderStyle::PLAIN);
        assert_eq!(look.active_border.fg, Color::Indexed(2));
        assert_eq!(look.lines, BorderLines::Single);
        assert_eq!(look.pulse.highlight, Color::Indexed(3));
        assert_eq!(look.highlight_pane, Color::Indexed(5));
        assert!(look.pulse.colour && look.pulse.brightness);
        let ripple = look.pulse.ripple.expect("the default look ripples");
        assert_eq!((ripple.depth, ripple.width), (4, 2));
        assert_eq!(ripple.colour, look.highlight_pane);
    }

    #[test]
    fn default_ripple_direction_is_in() {
        let look = Look::from_options(&Options::default()).expect("the defaults are valid");
        let ripple = look.pulse.ripple.expect("the default look ripples");
        assert_eq!(ripple.direction, RippleDirection::In);
    }
}
