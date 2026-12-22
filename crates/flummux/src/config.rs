//! Where to look for the config file: the one `-f` names, or the default
//! locations.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Context;
use flummux_config::ConfigSource;

/// What to read: `explicit` (made absolute against the current directory,
/// which the server does not share) or the default locations. `None` when
/// the environment gives none.
pub(crate) fn locate_config(explicit: Option<&Path>) -> anyhow::Result<Option<ConfigSource>> {
    let explicit = explicit
        .map(std::path::absolute)
        .transpose()
        .context("cannot make the config file path absolute")?;
    Ok(config_source(explicit, |key| std::env::var_os(key)))
}

/// What to read: `explicit` alone, else the default locations; `None` when
/// there are none.
fn config_source(
    explicit: Option<PathBuf>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<ConfigSource> {
    if let Some(path) = explicit {
        return Some(ConfigSource::Explicit(path));
    }
    let locations = default_locations(env);
    (!locations.is_empty()).then_some(ConfigSource::Search(locations))
}

/// The files to look for without `-f`, in the order they are tried.
fn default_locations(env: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let locations = [config_home(env).map(|dir| dir.join("flummux/config.toml"))];
    locations.into_iter().flatten().collect()
}

/// The user's directory for config files: `$XDG_CONFIG_HOME`, else
/// `~/.config`. A variable that is not an absolute path is passed over.
fn config_home(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name| env(name).map(PathBuf::from).filter(|dir| dir.is_absolute());
    absolute("XDG_CONFIG_HOME").or_else(|| absolute("HOME").map(|home| home.join(".config")))
}

/// The server's way of finding `$SHELL`, which resolution needs.
pub(crate) fn shell_env() -> Option<String> {
    std::env::var("SHELL").ok()
}

/// The path to hand to a server we start, if the user named one.
pub(crate) fn explicit_arg(source: Option<&ConfigSource>) -> Option<&PathBuf> {
    match source {
        Some(ConfigSource::Explicit(path)) => Some(path),
        Some(ConfigSource::Search(_)) | None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| OsString::from(v))
        }
    }

    /// The source that searches only `path`.
    fn search_one(path: &str) -> ConfigSource {
        ConfigSource::Search(vec![path.into()])
    }

    #[test]
    fn f_names_the_only_file() {
        let got = config_source(Some("/x.toml".into()), env(&[("HOME", "/h")]));
        assert_eq!(got, Some(ConfigSource::Explicit("/x.toml".into())));
    }

    #[test]
    fn an_absolute_xdg_config_home_is_used() {
        let got = config_source(None, env(&[("XDG_CONFIG_HOME", "/c"), ("HOME", "/h")]));
        assert_eq!(got, Some(search_one("/c/flummux/config.toml")));
    }

    #[test]
    fn a_relative_xdg_config_home_gives_way_to_home() {
        let got = config_source(None, env(&[("XDG_CONFIG_HOME", "rel"), ("HOME", "/h")]));
        assert_eq!(got, Some(search_one("/h/.config/flummux/config.toml")));
    }

    #[test]
    fn without_variables_there_is_nowhere_to_look() {
        assert_eq!(config_source(None, env(&[])), None);
    }

    #[test]
    fn a_relative_home_is_not_used() {
        assert_eq!(config_source(None, env(&[("HOME", "rel")])), None);
    }
}
