//! How pane borders look: tmux style strings and the [`Look`] the renderer
//! draws with.

use flummux_config::{BorderLines, Options, PulseEffect};
use flummux_protocol::{Attrs, Color};

use super::highlight::PulseOptions;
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
            },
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

/// Parses a tmux style string such as `fg=colour238,bg=#1e1e2e,bold`.
///
/// Words are separated by commas or spaces. `default` resets everything
/// before it and `none` clears the attributes. The error has no location.
pub(crate) fn parse_style(s: &str) -> Result<BorderStyle, String> {
    let mut style = BorderStyle::PLAIN;
    let words = s.split(|c: char| c == ',' || c.is_whitespace());
    for word in words.filter(|w| !w.is_empty()) {
        if let Some(colour) = word.strip_prefix("fg=") {
            style.fg = parse_colour(colour)?;
        } else if let Some(colour) = word.strip_prefix("bg=") {
            style.bg = parse_colour(colour)?;
        } else if word == "default" {
            style = BorderStyle::PLAIN;
        } else if word == "none" {
            style.attrs = Attrs::EMPTY;
        } else if let Some((_, attr)) = ATTRIBUTE_WORDS.iter().find(|(name, _)| *name == word) {
            style.attrs.insert(*attr);
        } else {
            return Err(format!("unknown style \"{word}\""));
        }
    }
    Ok(style)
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
mod tests;
