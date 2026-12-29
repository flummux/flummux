//! Splits a command's arguments into flags and positionals, as tmux's
//! `args_parse` does.

use std::slice::Iter;

use super::parse::{CommandLineError, Spec};
use crate::format::Environment;

/// The words that ask for a command's help where it reads a flag it does not
/// have.
const HELP_WORDS: [&str; 2] = ["--help", "-h"];

/// Whether `word` is one that asks for help.
pub(super) fn is_help_word(word: &str) -> bool {
    HELP_WORDS.contains(&word)
}

/// Whether `word`, where a value may be left out, is the next flag or `--`
/// and not the value: `-` and then `-` or an ASCII letter, as in tmux.
fn reads_as_flag(word: &str) -> bool {
    word.strip_prefix('-')
        .is_some_and(|rest| rest.starts_with(|c: char| c == '-' || c.is_ascii_alphabetic()))
}

/// The arguments of one command line: its flags, in the order given and each
/// at most once unless the command lets it repeat ([`Spec::repeats`]), then its
/// positionals.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Scanned {
    /// Each flag given and its value, if it was given one.
    flags: Vec<(&'static str, Option<String>)>,
    /// The non-flag arguments, in order.
    pub(super) positional: Vec<String>,
    /// The environment the formats among them read, for a command line of
    /// the configuration; `None` for any other, which never reads it.
    pub(super) environment: Option<Environment>,
}

impl Scanned {
    /// Whether `flag` was given.
    pub(super) fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|(given, _)| *given == flag)
    }

    /// How many times `flag` was given.
    pub(super) fn count(&self, flag: &str) -> usize {
        self.flags
            .iter()
            .filter(|(given, _)| *given == flag)
            .count()
    }

    /// The value given to `flag`, if it was given one.
    pub(super) fn value(&self, flag: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(given, _)| *given == flag)
            .and_then(|(_, value)| value.as_deref())
    }

    /// The one flag of `group` given to `command`, if any; two of them are
    /// an error naming the first two given.
    pub(super) fn one_of(
        &self,
        command: &'static str,
        group: &[&'static str],
    ) -> Result<Option<&'static str>, CommandLineError> {
        let mut given = self
            .flags
            .iter()
            .map(|(flag, _)| *flag)
            .filter(|flag| group.contains(flag));
        match (given.next(), given.next()) {
            (Some(with), Some(flag)) => Err(CommandLineError::ConflictingFlags {
                command,
                flag,
                with,
            }),
            (first, _) => Ok(first),
        }
    }
}

impl Spec {
    /// Splits `args` into flags and positionals. Flags come first, in any
    /// order and clustered (`-hd`), each at most once unless it is one of
    /// [`Spec::repeats`]; a flag's value is the rest of its word or else the
    /// next word, unless it may be left out ([`Spec::optional`]) and that word
    /// reads as a flag. They end at the first word that is not a flag, or at
    /// `--`, which is dropped.
    pub(super) fn scan(&self, args: &[String]) -> Result<Scanned, CommandLineError> {
        let mut scanned = Scanned::default();
        let mut words = args.iter();
        let first = self.scan_flags(&mut words, &mut scanned)?;
        for word in first.into_iter().chain(words) {
            if scanned.positional.len() == self.positionals {
                return Err(self.bad(word));
            }
            scanned.positional.push(word.clone());
        }
        Ok(scanned)
    }

    /// Whether `args` ask for this command's help: the first thing wrong with
    /// their flags is a help word, which is no flag of this command.
    pub(super) fn asks_for_help(&self, args: &[String]) -> bool {
        let mut words = args.iter();
        let flags = self.scan_flags(&mut words, &mut Scanned::default());
        let read = &args[..args.len() - words.len()];
        matches!(flags, Err(CommandLineError::UnknownFlag { .. }))
            && read.last().is_some_and(|word| is_help_word(word))
    }

    /// Reads flags from `words` into `scanned`, up to and returning the first
    /// positional, if any.
    fn scan_flags<'a>(
        &self,
        words: &mut Iter<'a, String>,
        scanned: &mut Scanned,
    ) -> Result<Option<&'a String>, CommandLineError> {
        while let Some(word) = words.next() {
            if word == "--" {
                return Ok(None);
            }
            match word.strip_prefix('-') {
                Some(cluster) if !cluster.is_empty() => {
                    self.scan_cluster(cluster, words, scanned)?;
                }
                _ => return Ok(Some(word)),
            }
        }
        Ok(None)
    }

    /// Reads the flags of one word, its `-` stripped, into `scanned`. A flag
    /// that takes a value ends the word: the value is the rest of it, or else
    /// the next of `words`. Where the value may be left out, it is when there
    /// is no next word or that word reads as a flag.
    fn scan_cluster(
        &self,
        cluster: &str,
        words: &mut Iter<'_, String>,
        scanned: &mut Scanned,
    ) -> Result<(), CommandLineError> {
        for (at, letter) in cluster.char_indices() {
            let written = format!("-{letter}");
            let Some(flag) = self.flag_name(&written) else {
                return Err(CommandLineError::UnknownFlag {
                    command: self.name,
                    flag: written,
                });
            };
            if scanned.has(flag) && !self.repeats.contains(&flag) {
                return Err(CommandLineError::RepeatedFlag {
                    command: self.name,
                    flag,
                });
            }
            let needed = self.valued.contains(&flag);
            if !needed && !self.optional.contains(&flag) {
                scanned.flags.push((flag, None));
                continue;
            }
            let rest = &cluster[at + letter.len_utf8()..];
            let value = if !rest.is_empty() {
                Some(rest.to_owned())
            } else if needed {
                Some(words.next().ok_or_else(|| self.needs(flag))?.clone())
            } else {
                match words.as_slice().first() {
                    Some(word) if !reads_as_flag(word) => words.next().cloned(),
                    _ => None,
                }
            };
            scanned.flags.push((flag, value));
            return Ok(());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Binding;
    use super::super::help::{CommandGroup, HelpText};
    use super::super::lex;
    use super::super::parse::Build;
    use super::*;

    const PROBE_HELP: HelpText = HelpText {
        group: CommandGroup::Panes,
        summary: "Probe",
        usage: &[""],
        arguments: &[],
        details: "",
    };
    const PROBE: Spec = Spec {
        name: "probe",
        alias: None,
        switches: &["-d", "-h"],
        valued: &["-t", "-F"],
        repeats: &[],
        optional: &["-R"],
        positionals: 2,
        help: &PROBE_HELP,
        build: Build::Infallible(|_| Binding::KillPane(None)),
    };

    fn scan(words: &[&str]) -> Result<Scanned, CommandLineError> {
        let words: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
        PROBE.scan(&words)
    }

    fn scanned(flags: &[(&'static str, Option<&str>)], positional: &[&str]) -> Scanned {
        Scanned {
            flags: flags
                .iter()
                .map(|(flag, value)| (*flag, value.map(str::to_owned)))
                .collect(),
            positional: positional.iter().map(|w| (*w).to_owned()).collect(),
            environment: None,
        }
    }

    #[test]
    fn flags_combine_in_any_order() {
        assert_eq!(
            scan(&["-h", "-t", "%3", "-d", "x"]),
            Ok(scanned(
                &[("-h", None), ("-t", Some("%3")), ("-d", None)],
                &["x"]
            ))
        );
        for words in [["-d", "-h"], ["-h", "-d"]] {
            let scanned = scan(&words).expect("both flags are known");
            assert!(scanned.has("-d") && scanned.has("-h"), "{words:?}");
            assert!(!scanned.has("-t"), "{words:?}");
        }
    }

    #[test]
    fn switches_cluster_and_values_attach() {
        assert_eq!(scan(&["-hd"]), scan(&["-h", "-d"]));
        assert_eq!(
            scan(&["-t%3"]).map(|s| s.value("-t").map(str::to_owned)),
            Ok(Some("%3".to_owned()))
        );
        let expected = Ok(scanned(&[("-h", None), ("-t", Some("%3"))], &[]));
        assert_eq!(scan(&["-ht", "%3"]), expected);
        assert_eq!(scan(&["-ht%3"]), expected);
        assert_eq!(scan(&["-t", "-d"]), Ok(scanned(&[("-t", Some("-d"))], &[])));
    }

    #[test]
    fn an_optional_value_is_the_next_word_unless_that_is_a_flag() {
        let table: [(&[&str], Option<&str>, &[&str]); 10] = [
            (&["-R5"], Some("5"), &[]),
            (&["-R", "5"], Some("5"), &[]),
            (&["-R", "-5"], Some("-5"), &[]),
            (&["-R", "-"], Some("-"), &[]),
            (&["-R", ""], Some(""), &[]),
            (&["-hR", "5", "x"], Some("5"), &["x"]),
            (&["-R"], None, &[]),
            (&["-R", "-h"], None, &[]),
            (&["-R", "--", "5"], None, &["5"]),
            (&["-R", "-t", "%3", "5"], None, &["5"]),
        ];
        for (words, value, positional) in table {
            let scanned = scan(words).expect("the words scan");
            assert!(scanned.has("-R"), "{words:?}");
            assert_eq!(scanned.value("-R"), value, "{words:?}");
            assert_eq!(scanned.positional, positional, "{words:?}");
        }
    }

    #[test]
    fn flags_end_at_the_first_argument_or_double_dash() {
        assert_eq!(scan(&["x", "-h"]), Ok(scanned(&[], &["x", "-h"])));
        assert_eq!(scan(&["--", "-h"]), Ok(scanned(&[], &["-h"])));
        assert_eq!(
            scan(&["-h", "--", "--"]),
            Ok(scanned(&[("-h", None)], &["--"]))
        );
        assert_eq!(scan(&["-"]), Ok(scanned(&[], &["-"])));
    }

    #[test]
    fn unknown_repeated_and_valueless_flags_are_errors_naming_them() {
        let unknown = Err(CommandLineError::UnknownFlag {
            command: "probe",
            flag: "-x".to_owned(),
        });
        let repeated = Err(CommandLineError::RepeatedFlag {
            command: "probe",
            flag: "-h",
        });
        let missing = Err(CommandLineError::MissingArgument {
            command: "probe",
            flag: "-t",
        });
        let table: [(&[&str], _); 6] = [
            (&["-x"], &unknown),
            (&["-hx"], &unknown),
            (&["-h", "-h"], &repeated),
            (&["-hh"], &repeated),
            (&["-t"], &missing),
            (&["-ht"], &missing),
        ];
        for (words, error) in table {
            assert_eq!(&scan(words), error, "{words:?}");
        }
        assert_eq!(
            scan(&["a", "b", "c"]),
            Err(CommandLineError::BadArgument {
                command: "probe",
                argument: "c".to_owned()
            })
        );
    }

    #[test]
    fn one_of_names_the_two_first_flags_of_a_group() {
        let scanned = scanned(&[("-t", Some("%3")), ("-h", None), ("-d", None)], &[]);
        assert_eq!(scanned.one_of("probe", &["-F"]), Ok(None));
        assert_eq!(scanned.one_of("probe", &["-d", "-F"]), Ok(Some("-d")));
        assert_eq!(
            scanned.one_of("probe", &["-d", "-h", "-t"]),
            Err(CommandLineError::ConflictingFlags {
                command: "probe",
                flag: "-h",
                with: "-t"
            })
        );
    }

    #[test]
    fn values_fit_targets_and_formats() {
        let table = [
            ("-t work:2.1", "-t", "work:2.1"),
            ("-t %3", "-t", "%3"),
            ("-t '$1'", "-t", "$1"),
            ("-t @4", "-t", "@4"),
            ("-F '#{pane_id}'", "-F", "#{pane_id}"),
            ("-F #{pane_id}", "-F", "#{pane_id}"),
            (
                r##"-F "#{?pane_active,\"*\",}""##,
                "-F",
                "#{?pane_active,\"*\",}",
            ),
        ];
        for (line, flag, value) in table {
            let words = lex::words(line).expect("the line lexes");
            let scanned = PROBE.scan(&words).expect("the words scan");
            assert_eq!(scanned.value(flag), Some(value), "{line:?}");
        }
    }
}
