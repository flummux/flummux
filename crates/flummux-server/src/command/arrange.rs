//! The vocabulary of arranging the panes of a window.

use super::message::{Named, named};

pub use flummux_protocol::PresetLayout as Preset;

// In the order `next-layout` visits them.
named!(Preset {
    EvenHorizontal => "even-horizontal",
    EvenVertical => "even-vertical",
    MainHorizontal => "main-horizontal",
    MainHorizontalMirrored => "main-horizontal-mirrored",
    MainVertical => "main-vertical",
    MainVerticalMirrored => "main-vertical-mirrored",
    Tiled => "tiled",
});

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
    use super::{Named, Preset};

    #[test]
    fn preset_names_round_trip_exactly() {
        for &preset in Preset::ALL {
            assert_eq!(Preset::from_name(preset.name()), Some(preset));
        }
        assert_eq!(Preset::from_name("even-h"), None);
        assert_eq!(Preset::from_name("Tiled"), None);
        assert_eq!(
            Preset::ALL
                .iter()
                .map(|preset| preset.name())
                .collect::<Vec<_>>(),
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
}
