//! `choose-tree`'s command template: a command line run with the chosen
//! item's id in place of `%%` and `%1`.

use super::Binding;
use super::parse::{CommandLineError, parse_line};
use crate::floating::tree::Item;
use crate::format::Environment;
use crate::model::{PaneId, SessionId, WindowId};

/// A command line to run on a chosen item, checked when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Template {
    /// The command line as written.
    source: String,
    /// The environment its formats read, when the configuration holds it.
    environment: Option<Environment>,
}

impl Template {
    /// Checks `text` as a template: with each kind of id in place of the
    /// chosen item's, the shortest and the longest, it parses as a command
    /// line that names what it renames or searches for, does not print to
    /// the command line and does not open `choose-tree` with a template of
    /// its own. The formats of the command line read `environment`, which
    /// only a template of the configuration is given.
    ///
    /// # Errors
    ///
    /// [`CommandLineError::BadTemplate`] when it does not parse, renames
    /// with no name or searches with no pattern,
    /// [`CommandLineError::NestedTemplate`] when it opens `choose-tree` with
    /// a template of its own, and [`CommandLineError::TemplatePrints`] when
    /// a command it can run prints.
    pub(crate) fn parse(
        text: &str,
        environment: Option<&Environment>,
    ) -> Result<Template, CommandLineError> {
        let template = Template {
            source: text.to_owned(),
            environment: environment.cloned(),
        };
        for item in samples() {
            let binding =
                template
                    .binding_for(item)
                    .map_err(|reason| CommandLineError::BadTemplate {
                        template: text.to_owned(),
                        reason: Box::new(reason),
                    })?;
            let leaves = binding.leaves();
            if let Some(reason) = leaves
                .iter()
                .find_map(|leaf| leaf.needs_an_argument().err())
            {
                return Err(CommandLineError::BadTemplate {
                    template: text.to_owned(),
                    reason: Box::new(reason),
                });
            }
            if leaves
                .iter()
                .any(|leaf| leaf.opens_a_tree_with_a_template())
            {
                return Err(CommandLineError::NestedTemplate {
                    template: text.to_owned(),
                });
            }
            if let Some(command) = leaves.iter().find_map(|leaf| leaf.prints()) {
                return Err(CommandLineError::TemplatePrints {
                    template: text.to_owned(),
                    command,
                });
            }
        }
        Ok(template)
    }

    /// The command line for `item`: the first `%%` and every `%1` become
    /// its id.
    pub(crate) fn line_for(&self, item: Item) -> String {
        let target = item.target();
        let (mut line, mut rest, mut first) = (String::new(), self.source.as_str(), true);
        while let Some(at) = rest.find('%') {
            line.push_str(&rest[..at]);
            rest = &rest[at..];
            let replaced = if rest.starts_with("%1") || (first && rest.starts_with("%%")) {
                first &= !rest.starts_with("%%");
                line.push_str(&target);
                2
            } else {
                line.push('%');
                1
            };
            rest = &rest[replaced..];
        }
        line.push_str(rest);
        line
    }

    /// The binding the command line for `item` stands for.
    ///
    /// # Errors
    ///
    /// [`CommandLineError`] if it does not parse, which the check
    /// [`Template::parse`] made rules out for every id.
    pub(crate) fn binding_for(&self, item: Item) -> Result<Binding, CommandLineError> {
        parse_line(&self.line_for(item), self.environment.as_ref())
    }

    /// The bindings of the command lines for each kind of id, the shortest
    /// and the longest: what a check made when the template is read runs
    /// over.
    pub(crate) fn sample_bindings(
        &self,
    ) -> impl Iterator<Item = Result<Binding, CommandLineError>> + '_ {
        samples().map(|item| self.binding_for(item))
    }

    /// The template as written.
    pub(crate) fn source(&self) -> &str {
        &self.source
    }
}

/// An item of each kind with the shortest id, then each with the longest.
fn samples() -> impl Iterator<Item = Item> {
    [0, u32::MAX].into_iter().flat_map(|id| {
        [
            Item::Session(SessionId(id)),
            Item::Window(WindowId(id)),
            Item::Pane(PaneId(id)),
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::super::parse::parse_command;
    use super::*;
    use crate::floating::tree::Item;
    use crate::model::{PaneId, SessionId, WindowId};

    #[test]
    fn template_substitutes_the_first_double_percent_and_every_percent_one() {
        let template = Template::parse("display-message '%% %1'", None).unwrap();
        assert_eq!(template.source(), "display-message '%% %1'");
        let template = Template::parse("display-message 'a %% b %% %1 %1'", None).unwrap();
        assert_eq!(
            template.line_for(Item::Window(WindowId(4))),
            "display-message 'a @4 b %% @4 @4'"
        );
        assert_eq!(
            template.line_for(Item::Session(SessionId(2))),
            "display-message 'a $2 b %% $2 $2'"
        );
        assert_eq!(
            template.line_for(Item::Pane(PaneId(7))),
            "display-message 'a %7 b %% %7 %7'"
        );
    }

    #[test]
    fn an_id_is_never_substituted_again() {
        let template = Template::parse("display-message '%% %1 %%'", None).unwrap();
        assert_eq!(
            template.line_for(Item::Pane(PaneId(12))),
            "display-message '%12 %12 %%'"
        );
        let template = Template::parse("display-message '100%'", None).unwrap();
        assert_eq!(
            template.line_for(Item::Pane(PaneId(1))),
            "display-message '100%'"
        );
    }

    #[test]
    fn template_must_parse() {
        let err = Template::parse("nope %%", None).unwrap_err();
        assert!(matches!(err, CommandLineError::BadTemplate { .. }));
        assert_eq!(
            err.to_string(),
            "invalid template \"nope %%\" for choose-tree: unknown command: nope"
        );
        let err = Template::parse("select-window -t '%%", None).unwrap_err();
        assert!(err.to_string().ends_with("unterminated quote"), "{err}");
    }

    #[test]
    fn template_must_not_print() {
        let err = Template::parse("list-panes -t '%%'", None).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid template \"list-panes -t '%%'\" for choose-tree: list-panes prints to the command line"
        );
        let nested = "if-pane-command vim 'kill-pane -t %%' 'list-sessions'";
        assert!(Template::parse(nested, None).is_err());
    }

    /// `choose-tree` with a template, nested `depth` times around
    /// `kill-pane`.
    fn nested_tree(depth: usize) -> String {
        (1..=depth).fold("kill-pane -t '%%'".to_owned(), |line, _| {
            format!("choose-tree {}", super::super::lex::quote(&line))
        })
    }

    #[test]
    fn a_template_may_not_open_a_tree_with_a_template() {
        assert!(parse_command(&nested_tree(1)).is_ok());
        assert!(Template::parse("choose-tree -w", None).is_ok());
        let err = Template::parse("choose-tree 'kill-pane -t %%'", None).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid template \"choose-tree 'kill-pane -t %%'\" for choose-tree: \
             a template cannot open choose-tree with a template of its own"
        );
        let nested = "if-pane-command vim 'choose-tree kill-pane' kill-pane";
        assert!(matches!(
            Template::parse(nested, None),
            Err(CommandLineError::NestedTemplate { .. })
        ));
    }

    #[test]
    fn a_deeply_nested_template_is_refused_without_checking_every_level() {
        let err = parse_command(&nested_tree(16)).unwrap_err();
        assert!(matches!(err, CommandLineError::BadTemplate { .. }), "{err}");
    }

    #[test]
    fn a_template_must_name_what_it_renames() {
        let err = Template::parse("rename-window -t '%%'", None).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid template \"rename-window -t '%%'\" for choose-tree: rename-window needs NAME"
        );
        assert!(Template::parse("rename-session -t '%%'", None).is_err());
        let branch = "if-pane-command vim 'rename-window -t %%' kill-pane";
        assert!(Template::parse(branch, None).is_err());
        assert!(Template::parse("rename-window -t '%%' x", None).is_ok());
    }

    #[test]
    fn a_template_must_name_what_it_searches_for() {
        let err = Template::parse("send-keys -X search-forward", None).unwrap_err();
        assert!(
            err.to_string().ends_with("send-keys needs PATTERN"),
            "{err}"
        );
        assert!(Template::parse("send-keys -X search-forward x", None).is_ok());
    }

    #[test]
    fn a_template_must_fit_its_pattern_for_the_widest_id() {
        let long = format!("send-keys -X search-forward '{}%%'", "x".repeat(254));
        assert!(
            Template::parse(&long, None).is_err(),
            "256 bytes with `%0`, 265 with `%4294967295`"
        );
        let fits = format!("send-keys -X search-forward '{}%%'", "x".repeat(245));
        let template = Template::parse(&fits, None).unwrap();
        let widest = Item::Pane(PaneId(u32::MAX));
        assert!(template.binding_for(widest).is_ok());
    }

    #[test]
    fn template_accepts_every_kind_of_id() {
        assert!(Template::parse("select-window -t '%%'", None).is_ok());
        assert!(Template::parse("kill-session -t '%%'", None).is_ok());
        assert!(Template::parse("kill-pane", None).is_ok());
        assert!(Template::parse("kill-pane -t '%%'", None).is_ok());
    }
}
