//! What loads the configuration: where to look for the file (the one `-f`
//! names, or the default locations), and what of the environment it needs,
//! the variables that the formats of the file may name included.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Context;
use flummux_config::ConfigSource;
use flummux_server::ConfigLoader;

/// What loads the configuration: `explicit` (made absolute against the
/// current directory, which the server does not share) or the default
/// locations, with the home directory, `$SHELL` and every environment
/// variable of this process.
pub(crate) fn config_loader(explicit: Option<&Path>) -> anyhow::Result<ConfigLoader> {
    let explicit = explicit
        .map(std::path::absolute)
        .transpose()
        .context("cannot make the config file path absolute")?;
    Ok(ConfigLoader {
        environment: std::env::vars_os().collect(),
        ..loader_from(explicit, |key| std::env::var_os(key))
    })
}

/// What loads `explicit`, else the default locations, in the environment
/// `env`, with no variable for its formats. A `$SHELL` that is not UTF-8
/// counts as unset.
fn loader_from(explicit: Option<PathBuf>, env: impl Fn(&str) -> Option<OsString>) -> ConfigLoader {
    ConfigLoader {
        home: env("HOME").map(PathBuf::from),
        shell: env("SHELL").and_then(|shell| shell.into_string().ok()),
        source: config_source(explicit, env),
        ..ConfigLoader::default()
    }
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

/// The files to look for without `-f`, in the order they are tried. A
/// variable that is not an absolute path is passed over.
fn default_locations(env: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let absolute = |name| env(name).map(PathBuf::from).filter(|dir| dir.is_absolute());
    let home = absolute("HOME");
    let config_home =
        absolute("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|home| home.join(".config")));

    let in_config_home = config_home
        .iter()
        .flat_map(|dir| ["config.toml", "flummux.toml"].map(|name| dir.join("flummux").join(name)));
    let in_home = home.iter().map(|dir| dir.join(".flummux.toml"));
    in_config_home.chain(in_home).collect()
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
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| OsString::from(v))
        }
    }

    /// The source that searches `paths` in order.
    fn search(paths: &[&str]) -> ConfigSource {
        ConfigSource::Search(paths.iter().map(PathBuf::from).collect())
    }

    /// Where the files are when only `$HOME`, `/h`, says so.
    fn under_home() -> ConfigSource {
        search(&[
            "/h/.config/flummux/config.toml",
            "/h/.config/flummux/flummux.toml",
            "/h/.flummux.toml",
        ])
    }

    #[test]
    fn f_names_the_only_file() {
        let got = config_source(Some("/x.toml".into()), env(&[("HOME", "/h")]));
        assert_eq!(got, Some(ConfigSource::Explicit("/x.toml".into())));
    }

    #[test]
    fn an_absolute_xdg_config_home_is_used() {
        let got = config_source(None, env(&[("XDG_CONFIG_HOME", "/c"), ("HOME", "/h")]));
        let expected = search(&[
            "/c/flummux/config.toml",
            "/c/flummux/flummux.toml",
            "/h/.flummux.toml",
        ]);
        assert_eq!(got, Some(expected));
    }

    #[test]
    fn without_home_only_xdg_config_home_is_searched() {
        let got = config_source(None, env(&[("XDG_CONFIG_HOME", "/c")]));
        let expected = search(&["/c/flummux/config.toml", "/c/flummux/flummux.toml"]);
        assert_eq!(got, Some(expected));
    }

    #[test]
    fn without_xdg_config_home_home_is_used() {
        let got = config_source(None, env(&[("HOME", "/h")]));
        assert_eq!(got, Some(under_home()));
    }

    #[test]
    fn a_relative_xdg_config_home_gives_way_to_home() {
        let got = config_source(None, env(&[("XDG_CONFIG_HOME", "rel"), ("HOME", "/h")]));
        assert_eq!(got, Some(under_home()));
    }

    #[test]
    fn without_variables_there_is_nowhere_to_look() {
        assert_eq!(config_source(None, env(&[])), None);
    }

    #[test]
    fn a_relative_home_is_not_used() {
        assert_eq!(config_source(None, env(&[("HOME", "rel")])), None);
    }

    #[test]
    fn the_loader_holds_the_source_home_and_shell() {
        let got = loader_from(None, env(&[("HOME", "/h"), ("SHELL", "/bin/zsh")]));
        let expected = ConfigLoader {
            source: Some(under_home()),
            home: Some("/h".into()),
            shell: Some("/bin/zsh".to_owned()),
            ..ConfigLoader::default()
        };
        assert_eq!(got, expected);
    }

    #[test]
    fn a_relative_home_is_passed_on_but_not_searched() {
        let got = loader_from(None, env(&[("HOME", "rel")]));
        let expected = ConfigLoader {
            home: Some("rel".into()),
            ..ConfigLoader::default()
        };
        assert_eq!(got, expected);
    }

    #[test]
    fn a_shell_that_is_not_utf_8_counts_as_unset() {
        let got = loader_from(None, |name| {
            (name == "SHELL").then(|| OsString::from_vec(vec![0xff]))
        });
        assert_eq!(got, ConfigLoader::default());
    }
}
