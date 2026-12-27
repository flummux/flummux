//! How one message is shown, where it is not as `[options.message]` says.

use std::time::Duration;

use flummux_config::{BoxPosition, MessageType};

/// What one message says about how it is shown. What it leaves out is as
/// `[options.message]` says when the message is shown; the default leaves
/// everything out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MessageOverrides {
    /// What it is shown as.
    pub kind: Option<MessageType>,
    /// Where its box goes; a line ignores it.
    pub position: Option<BoxPosition>,
    /// How long it stays; `Some(None)` keeps it until a key.
    pub lasts: Option<Option<Duration>>,
}

/// A set of values with names, those the configuration or a command line
/// gives them.
pub(crate) trait Named: Copy + 'static {
    /// Every value, in the order an error lists them or a cycle visits them.
    const ALL: &'static [Self];

    /// The name of this value.
    fn name(self) -> &'static str;

    /// The value called `name`, if there is one.
    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|value| value.name() == name)
    }
}

/// Implements [`Named`] for `$values`, whose every value is listed with its
/// name.
macro_rules! named {
    ($values:ident { $($value:ident => $name:literal),+ $(,)? }) => {
        impl Named for $values {
            const ALL: &'static [Self] = &[$($values::$value),+];

            fn name(self) -> &'static str {
                match self {
                    $($values::$value => $name,)+
                }
            }
        }
    };
}

pub(super) use named;

named!(MessageType {
    Box => "box",
    Line => "line",
});

named!(BoxPosition {
    TopLeft => "top-left",
    Top => "top",
    TopRight => "top-right",
    Center => "center",
    BottomLeft => "bottom-left",
    Bottom => "bottom",
    BottomRight => "bottom-right",
});

#[cfg(test)]
mod tests {
    use flummux_config::MessageOptions;

    use super::*;

    /// Asserts that the configuration takes the name of each value of `T`
    /// for its `option` and that `read` finds that value there.
    fn assert_named<T>(option: &str, read: fn(MessageOptions) -> T)
    where
        T: Named + PartialEq + std::fmt::Debug,
    {
        for &value in T::ALL {
            let toml = format!("[options.message]\n{option} = \"{}\"\n", value.name());
            let config = flummux_config::parse(&toml).unwrap();
            assert_eq!(read(config.options.message), value);
            assert_eq!(T::from_name(value.name()), Some(value));
        }
    }

    #[test]
    fn every_name_is_the_configurations() {
        assert_named("type", |message| message.kind);
        assert_named("position", |message| message.position);
    }
}
