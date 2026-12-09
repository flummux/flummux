//! The vocabulary of arranging the panes of a window.

use std::fmt;

use crate::layout::cycle;

/// One of tmux's preset layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Every pane side by side, full height.
    EvenHorizontal,
    /// Every pane stacked, full width.
    EvenVertical,
    /// The first pane on top, the others side by side below it.
    MainHorizontal,
    /// The others side by side on top, the first pane below them.
    MainHorizontalMirrored,
    /// The first pane on the left, the others stacked to its right.
    MainVertical,
    /// The others stacked on the left, the first pane to their right.
    MainVerticalMirrored,
    /// Rows of equal columns.
    Tiled,
}

impl Preset {
    /// Every preset, in the order `next-layout` visits them.
    pub const ALL: [Self; 7] = [
        Self::EvenHorizontal,
        Self::EvenVertical,
        Self::MainHorizontal,
        Self::MainHorizontalMirrored,
        Self::MainVertical,
        Self::MainVerticalMirrored,
        Self::Tiled,
    ];

    /// The name `select-layout` knows it by.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::EvenHorizontal => "even-horizontal",
            Self::EvenVertical => "even-vertical",
            Self::MainHorizontal => "main-horizontal",
            Self::MainHorizontalMirrored => "main-horizontal-mirrored",
            Self::MainVertical => "main-vertical",
            Self::MainVerticalMirrored => "main-vertical-mirrored",
            Self::Tiled => "tiled",
        }
    }

    /// The preset called `name`, which must match exactly.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.name() == name)
    }

    /// The preset after this one, wrapping from the last to the first.
    #[must_use]
    pub fn next(self) -> Self {
        cycle(&Self::ALL, self, true).unwrap_or(self)
    }

    /// The preset before this one, wrapping from the first to the last.
    #[must_use]
    pub fn previous(self) -> Self {
        cycle(&Self::ALL, self, false).unwrap_or(self)
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Which arrangement `select-layout` applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayoutChoice {
    /// This preset.
    Preset(Preset),
    /// The preset after the window's last one.
    Next,
    /// The preset before the window's last one.
    Previous,
    /// The window's last preset again.
    Reapply,
}

#[cfg(test)]
mod tests {
    use super::Preset;

    #[test]
    fn preset_names_round_trip_exactly() {
        for preset in Preset::ALL {
            assert_eq!(Preset::from_name(preset.name()), Some(preset));
            assert_eq!(preset.to_string(), preset.name());
        }
        assert_eq!(Preset::from_name("even-h"), None);
        assert_eq!(Preset::from_name("Tiled"), None);
        assert_eq!(
            Preset::ALL.map(Preset::name),
            [
                "even-horizontal",
                "even-vertical",
                "main-horizontal",
                "main-horizontal-mirrored",
                "main-vertical",
                "main-vertical-mirrored",
                "tiled",
            ]
        );
    }

    #[test]
    fn presets_step_through_the_cycle_and_wrap() {
        assert_eq!(Preset::Tiled.next(), Preset::EvenHorizontal);
        assert_eq!(Preset::EvenHorizontal.previous(), Preset::Tiled);
        assert_eq!(Preset::EvenVertical.next(), Preset::MainHorizontal);
        assert_eq!(
            Preset::MainVertical.previous(),
            Preset::MainHorizontalMirrored
        );
    }
}
