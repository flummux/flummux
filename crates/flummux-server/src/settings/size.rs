//! How sessions are sized: `default-size`, `window-size` and
//! `aggressive-resize`.

use flummux_config::{Options, WindowSize};
use flummux_protocol::{MAX_COLS, MAX_ROWS, Size};

use super::SettingsError;

/// What `aggressive-resize = false` is told.
const AGGRESSIVE_RESIZE_ONLY: &str =
    "cannot be false: flummux fits a window only to the clients that show it";

/// How sessions are sized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sizing {
    /// The size of a session created without a client to fit, and of every
    /// new session under [`WindowSize::Manual`].
    pub(crate) default: Size,
    /// Which attached clients a session's size follows.
    pub(crate) mode: WindowSize,
}

/// How sessions are sized, from `default-size`, `window-size` and
/// `aggressive-resize`.
pub(crate) fn sizing(options: &Options) -> Result<Sizing, SettingsError> {
    if !options.aggressive_resize {
        return Err(SettingsError::option(
            "aggressive-resize",
            AGGRESSIVE_RESIZE_ONLY,
        ));
    }
    let default = parse_size(&options.default_size)
        .map_err(|message| SettingsError::option("default-size", message))?;
    Ok(Sizing {
        default,
        mode: options.window_size,
    })
}

/// The size `text` names as `COLSxROWS`, each a decimal number within what
/// a frame can carry.
fn parse_size(text: &str) -> Result<Size, String> {
    let invalid =
        || format!("must be COLSxROWS, with 1 to {MAX_COLS} columns and 1 to {MAX_ROWS} rows");
    let (cols, rows) = text.split_once('x').ok_or_else(invalid)?;
    match (dimension(cols, MAX_COLS), dimension(rows, MAX_ROWS)) {
        (Some(cols), Some(rows)) => Ok(Size::new(cols, rows)),
        _ => Err(invalid()),
    }
}

/// The number `text` spells in decimal digits alone, if it is from 1 to
/// `max`.
fn dimension(text: &str, max: u16) -> Option<u16> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|n| (1..=max).contains(n))
}

#[cfg(test)]
mod tests {
    use flummux_config::Config;

    use super::*;
    use crate::settings::ServerConfig;

    fn resolve_with(edit: impl FnOnce(&mut Options)) -> Result<ServerConfig, SettingsError> {
        let mut config = Config::default();
        edit(&mut config.options);
        ServerConfig::resolve(&config, Some("/bin/sh"))
    }

    #[test]
    fn a_size_is_decimal_columns_x_rows_within_the_wire_limits() {
        let accepted = [
            ("80x24", Size::new(80, 24)),
            ("1x1", Size::new(1, 1)),
            ("512x256", Size::new(512, 256)),
            ("080x24", Size::new(80, 24)),
        ];
        for (text, size) in accepted {
            assert_eq!(parse_size(text), Ok(size), "{text}");
        }
        let refused = [
            "0x24", "513x24", "80x257", "80", "80x", "x24", " 80x24", "80x24 ", "80X24", "+80x24",
            "-1x24", "80x+24", "80x24x1", "99999x24", "",
        ];
        for text in refused {
            assert!(parse_size(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn sizing_reaches_the_config() {
        let default = resolve_with(|_| {}).unwrap().sizing;
        let expected = Sizing {
            default: Size::new(80, 24),
            mode: WindowSize::Smallest,
        };
        assert_eq!(default, expected);
        let set = resolve_with(|o| {
            o.default_size = "100x30".into();
            o.window_size = WindowSize::Latest;
        })
        .unwrap()
        .sizing;
        let expected = Sizing {
            default: Size::new(100, 30),
            mode: WindowSize::Latest,
        };
        assert_eq!(set, expected);
    }

    #[test]
    fn a_bad_default_size_is_an_error_at_the_option() {
        let err = resolve_with(|o| o.default_size = "80".into()).unwrap_err();
        assert_eq!(err.at, "[options] default-size");
        assert_eq!(
            err.message,
            "must be COLSxROWS, with 1 to 512 columns and 1 to 256 rows"
        );
    }

    #[test]
    fn aggressive_resize_cannot_be_false() {
        assert!(resolve_with(|o| o.aggressive_resize = true).is_ok());
        let err = resolve_with(|o| o.aggressive_resize = false).unwrap_err();
        assert_eq!(err.at, "[options] aggressive-resize");
        assert_eq!(
            err.message,
            "cannot be false: flummux fits a window only to the clients that show it"
        );
    }
}
