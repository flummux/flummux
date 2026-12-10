//! The name of the host the server runs on.

/// The host's name, as `uname -n` prints it, with any bytes that are not UTF-8
/// replaced.
pub(crate) fn host_name() -> String {
    rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned()
}

/// `name` up to its first `.`: the host's name without its domain.
pub(crate) fn short(name: &str) -> &str {
    name.split_once('.').map_or(name, |(short, _)| short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_name_ends_at_the_first_dot() {
        assert_eq!(short("box.example.org"), "box");
        assert_eq!(short("box"), "box");
        assert_eq!(short(".x"), "");
    }
}
