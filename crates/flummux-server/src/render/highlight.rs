//! Border styles for highlighted panes, including the pulse.

use flummux_config::{DEFAULT_RIPPLE_DEPTH, DEFAULT_RIPPLE_WIDTH, RippleDirection};
use flummux_protocol::{Attrs, Color};

use super::ripple::Ripple;
use super::style::BorderStyle;

/// Which pulse effects are on and what colour a highlight is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PulseOptions {
    /// Fade or alternate the border colour between base and highlight.
    pub(crate) colour: bool,
    /// Alternate the border between bold and dim.
    pub(crate) brightness: bool,
    /// The highlight colour.
    pub(crate) highlight: Color,
    /// How a requested highlight ripples from its pane's edge, when it does.
    pub(crate) ripple: Option<Ripple>,
}

/// The default `highlight-pane-colour`, magenta.
pub(super) const HIGHLIGHT_PANE_COLOUR: Color = Color::Indexed(5);

impl Default for PulseOptions {
    fn default() -> Self {
        Self {
            colour: true,
            brightness: true,
            highlight: Color::Indexed(3),
            ripple: Some(Ripple {
                depth: DEFAULT_RIPPLE_DEPTH,
                width: DEFAULT_RIPPLE_WIDTH,
                colour: HIGHLIGHT_PANE_COLOUR,
                direction: RippleDirection::default(),
            }),
        }
    }
}

/// A highlight's pulse at one moment, before it is drawn over a border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pulse {
    /// The pulse effects and highlight colour.
    pub(crate) options: PulseOptions,
    /// Ticks since the highlight began.
    pub(crate) age: u64,
    /// Ticks the highlight pulses before it turns steady.
    pub(crate) length: u64,
    /// What it shows, for choosing between panes on a border they share.
    pub(crate) cue: Cue,
}

impl Pulse {
    /// The style of a border cell drawn in `base` without the highlight.
    pub(crate) fn style(self, base: BorderStyle) -> BorderStyle {
        border_style(self.options, base, self.age, self.length)
    }

    /// Whether its pane has a mark that is drawn without any request: an
    /// activity pulse or an agent's steady mark, perhaps under a request.
    pub(crate) fn marks_pane(self) -> bool {
        self.cue != Cue::Request
    }

    /// The ripple to draw from its pane's edge now, in its direction: only a
    /// requested highlight's, and only while it still pulses.
    pub(crate) fn ripple(self) -> Option<Ripple> {
        let requested = matches!(self.cue, Cue::Request | Cue::RequestOverMark);
        self.options
            .ripple
            .filter(|_| requested && self.age < self.length)
    }
}

/// What a highlight shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cue {
    /// An agent's activity pulse, or the steady mark of a pane an agent
    /// created.
    Mark,
    /// A highlight someone asked for with `highlight-pane`, on a pane with
    /// no mark of its own.
    Request,
    /// A highlight someone asked for, drawn in place of the steady mark of a
    /// pane an agent created.
    RequestOverMark,
}

/// Milliseconds in one tick of the pulse clock.
pub(crate) const TICK_MS: u64 = 100;

/// The whole ticks that cover `ms` milliseconds, rounding up.
pub(crate) fn ticks_for(ms: u32) -> u64 {
    u64::from(ms).div_ceil(TICK_MS)
}

/// Ticks in one pulse cycle.
pub(crate) const PULSE_PERIOD: u64 = 10;

/// Ticks from fully highlighted to fully base.
const HALF_PERIOD: u64 = PULSE_PERIOD / 2;

/// Ticks a highlight pulses before it turns steady on an agent's pane, or
/// ends on any other.
pub(crate) const PULSE_TICKS: u64 = 30;

/// The border style of a highlight `age` ticks after it began and pulsing for
/// `length` ticks, over a `base` border style. Only the foreground and
/// attributes pulse; the background is the base's.
///
/// The wave is a triangle: at the start of each period the border is fully
/// highlighted, half a period later fully base, and back again.
fn border_style(options: PulseOptions, base: BorderStyle, age: u64, length: u64) -> BorderStyle {
    let steady = BorderStyle {
        fg: options.highlight,
        ..base
    };
    if age >= length || !(options.colour || options.brightness) {
        return steady;
    }
    let phase = age % PULSE_PERIOD;
    let first_half = phase < HALF_PERIOD;
    let distance = phase.min(PULSE_PERIOD - phase);
    BorderStyle {
        fg: if options.colour {
            pulse_colour(base.fg, options.highlight, distance, first_half)
        } else {
            options.highlight
        },
        attrs: match (options.brightness, first_half) {
            (false, _) => base.attrs,
            (true, true) => (base.attrs | Attrs::BOLD).without(Attrs::DIM),
            (true, false) => (base.attrs | Attrs::DIM).without(Attrs::BOLD),
        },
        ..base
    }
}

/// The colour `distance` ticks from the highlight end of the wave.
fn pulse_colour(base: Color, highlight: Color, distance: u64, first_half: bool) -> Color {
    match mix(highlight, base, distance, HALF_PERIOD) {
        Some(mixed) => mixed,
        None if first_half => highlight,
        None => base,
    }
}

/// The colour `num / den` of the way from `from` to `to`, or `None` unless
/// both are RGB. A fraction above one counts as one.
pub(super) fn mix(from: Color, to: Color, num: u64, den: u64) -> Option<Color> {
    let (Color::Rgb(fr, fg, fb), Color::Rgb(tr, tg, tb)) = (from, to) else {
        return None;
    };
    let den = i128::from(den.max(1));
    let num = i128::from(num).min(den);
    let channel = |from: u8, to: u8| {
        let mixed = i128::from(from) + (i128::from(to) - i128::from(from)) * num / den;
        u8::try_from(mixed).unwrap_or(to)
    };
    Some(Color::Rgb(
        channel(fr, tr),
        channel(fg, tg),
        channel(fb, tb),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: Color = Color::Default;
    const STEADY: BorderStyle = BorderStyle {
        fg: Color::Indexed(3),
        ..BorderStyle::PLAIN
    };

    fn style(options: PulseOptions, base: Color, age: u64) -> BorderStyle {
        border_style(
            options,
            BorderStyle {
                fg: base,
                ..BorderStyle::PLAIN
            },
            age,
            PULSE_TICKS,
        )
    }

    #[test]
    fn the_pulse_keeps_the_borders_background() {
        let base = BorderStyle {
            bg: Color::Indexed(4),
            ..BorderStyle::PLAIN
        };
        let options = PulseOptions::default();
        for age in [0, 5, PULSE_TICKS] {
            assert_eq!(
                border_style(options, base, age, PULSE_TICKS).bg,
                Color::Indexed(4)
            );
        }
    }

    #[test]
    fn steady_after_the_pulse_ends() {
        let options = PulseOptions::default();
        assert_eq!(style(options, BASE, PULSE_TICKS), STEADY);
        assert_eq!(style(options, BASE, PULSE_TICKS + 7), STEADY);
        assert_eq!(style(options, BASE, u64::MAX), STEADY);
        let last = style(options, BASE, PULSE_TICKS - 1);
        assert_ne!(last, STEADY);
        assert_eq!(last.attrs, Attrs::DIM);
    }

    #[test]
    fn both_effects_off_is_steady() {
        let options = PulseOptions {
            colour: false,
            brightness: false,
            ..PulseOptions::default()
        };
        for age in 0..PULSE_PERIOD {
            assert_eq!(style(options, BASE, age), STEADY);
        }
    }

    #[test]
    fn brightness_alternates_bold_and_dim() {
        let options = PulseOptions {
            colour: false,
            ..PulseOptions::default()
        };
        assert_eq!(style(options, BASE, 0).attrs, Attrs::BOLD);
        assert_eq!(style(options, BASE, 4).attrs, Attrs::BOLD);
        assert_eq!(style(options, BASE, 5).attrs, Attrs::DIM);
        assert_eq!(style(options, BASE, 9).attrs, Attrs::DIM);
        assert_eq!(style(options, BASE, 10).attrs, Attrs::BOLD);
        assert_eq!(style(options, BASE, 0).fg, Color::Indexed(3));
        assert_eq!(style(options, BASE, 5).fg, Color::Indexed(3));
    }

    #[test]
    fn indexed_colour_alternates_with_base() {
        let options = PulseOptions {
            brightness: false,
            ..PulseOptions::default()
        };
        assert_eq!(style(options, BASE, 0).fg, Color::Indexed(3));
        assert_eq!(style(options, BASE, 4).fg, Color::Indexed(3));
        assert_eq!(style(options, BASE, 5).fg, Color::Default);
        assert_eq!(style(options, BASE, 9).fg, Color::Default);
        assert_eq!(style(options, BASE, 10).fg, Color::Indexed(3));
        assert_eq!(style(options, BASE, 5).attrs, Attrs::EMPTY);
    }

    fn rgb_options() -> PulseOptions {
        PulseOptions {
            highlight: Color::Rgb(200, 100, 0),
            brightness: false,
            ..PulseOptions::default()
        }
    }

    fn red_at(age: u64) -> u8 {
        match style(rgb_options(), Color::Rgb(0, 0, 0), age).fg {
            Color::Rgb(r, ..) => r,
            other => panic!("expected Rgb, got {other:?}"),
        }
    }

    #[test]
    fn rgb_colour_fades_between_endpoints() {
        let base = Color::Rgb(0, 0, 0);
        assert_eq!(style(rgb_options(), base, 0).fg, Color::Rgb(200, 100, 0));
        assert_eq!(style(rgb_options(), base, 5).fg, base);
        assert_eq!(style(rgb_options(), base, 10).fg, Color::Rgb(200, 100, 0));
        let Color::Rgb(r, g, b) = style(rgb_options(), base, 2).fg else {
            panic!("expected Rgb");
        };
        assert!(0 < r && r < 200 && 0 < g && g < 100 && b == 0);
    }

    #[test]
    fn rgb_fade_is_a_monotone_symmetric_triangle() {
        let down: Vec<u8> = (0..=5).map(red_at).collect();
        assert!(down.windows(2).all(|w| w[0] > w[1]), "{down:?}");
        for age in 0..=5 {
            assert_eq!(red_at(age), red_at(PULSE_PERIOD - age), "age {age}");
        }
    }

    #[test]
    fn rgb_fade_works_towards_a_brighter_base() {
        let options = rgb_options();
        let base = Color::Rgb(250, 250, 250);
        assert_eq!(style(options, base, 5).fg, base);
        let Color::Rgb(r, g, b) = style(options, base, 2).fg else {
            panic!("expected Rgb");
        };
        assert!(200 < r && r < 250 && 100 < g && g < 250 && 0 < b && b < 250);
    }

    #[test]
    fn mixed_colour_kinds_alternate() {
        let options = PulseOptions {
            brightness: false,
            highlight: Color::Rgb(1, 2, 3),
            ..PulseOptions::default()
        };
        assert_eq!(style(options, Color::Indexed(2), 0).fg, Color::Rgb(1, 2, 3));
        assert_eq!(style(options, Color::Indexed(2), 5).fg, Color::Indexed(2));
    }

    #[test]
    fn pulse_keeps_configured_attributes() {
        let base = BorderStyle {
            attrs: Attrs::BOLD | Attrs::UNDERLINE,
            ..BorderStyle::PLAIN
        };
        let colour = PulseOptions {
            brightness: false,
            ..PulseOptions::default()
        };
        for age in 0..PULSE_TICKS {
            assert_eq!(
                border_style(colour, base, age, PULSE_TICKS).attrs,
                base.attrs,
                "{age}"
            );
        }
        let brightness = PulseOptions {
            colour: false,
            ..PulseOptions::default()
        };
        let bold = Attrs::BOLD | Attrs::UNDERLINE;
        let dim = Attrs::DIM | Attrs::UNDERLINE;
        assert_eq!(border_style(brightness, base, 0, PULSE_TICKS).attrs, bold);
        assert_eq!(border_style(brightness, base, 5, PULSE_TICKS).attrs, dim);
        assert_eq!(
            border_style(brightness, base, PULSE_TICKS, PULSE_TICKS).attrs,
            base.attrs
        );
    }

    #[test]
    fn ticks_round_up_to_whole_ticks() {
        assert_eq!(ticks_for(1), 1);
        assert_eq!(ticks_for(100), 1);
        assert_eq!(ticks_for(101), 2);
        assert_eq!(ticks_for(3_000), PULSE_TICKS);
        assert_eq!(ticks_for(10_000), 100);
    }

    #[test]
    fn a_pulse_turns_steady_at_its_own_length() {
        let options = PulseOptions::default();
        let base = BorderStyle::PLAIN;
        assert_eq!(
            border_style(options, base, 4, 5),
            border_style(options, base, 4, PULSE_TICKS)
        );
        assert_eq!(border_style(options, base, 5, 5), STEADY);
        assert_ne!(border_style(options, base, 5, PULSE_TICKS), STEADY);
    }
}
