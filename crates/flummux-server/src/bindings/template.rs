//! `choose-tree`'s command template: a command line run with the chosen
//! item's id in place of `%%` and `%1`.

use super::Binding;
use super::parse::{CommandLineError, parse_command};
use crate::floating::tree::Item;
use crate::model::{PaneId, SessionId, WindowId};

/// A command line to run on a chosen item, checked when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Template {
    /// The command line as written.
    source: String,
}

impl Template {
    /// Checks `text` as a template: with each kind of id in place of the
    /// chosen item's, it parses as a command line that does not print to
    /// the command line.
    ///
    /// # Errors
    ///
    /// [`CommandLineError::BadTemplate`] when it does not parse, and
    /// [`CommandLineError::TemplatePrints`] when a command it can run
    /// prints.
    pub(crate) fn parse(text: &str) -> Result<Template, CommandLineError> {
        let template = Template {
            source: text.to_owned(),
        };
        let samples = [
            Item::Session(SessionId(0)),
            Item::Window(WindowId(0)),
            Item::Pane(PaneId(0)),
        ];
        for item in samples {
            let binding = parse_command(&template.line_for(item)).map_err(|reason| {
                CommandLineError::BadTemplate {
                    template: text.to_owned(),
                    reason: Box::new(reason),
                }
            })?;
            if let Some(command) = binding.leaves().iter().find_map(|leaf| leaf.prints()) {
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
        parse_command(&self.line_for(item))
    }

    /// The template as written.
    pub(crate) fn source(&self) -> &str {
        &self.source
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::floating::tree::Item;
    use crate::model::{PaneId, SessionId, WindowId};

    #[test]
    fn template_substitutes_the_first_double_percent_and_every_percent_one() {
        let template = Template::parse("display-message '%% %1'").unwrap();
        assert_eq!(template.source(), "display-message '%% %1'");
        let template = Template::parse("display-message 'a %% b %% %1 %1'").unwrap();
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
        let template = Template::parse("display-message '%% %1 %%'").unwrap();
        assert_eq!(
            template.line_for(Item::Pane(PaneId(12))),
            "display-message '%12 %12 %%'"
        );
        let template = Template::parse("display-message '100%'").unwrap();
        assert_eq!(
            template.line_for(Item::Pane(PaneId(1))),
            "display-message '100%'"
        );
    }

    #[test]
    fn template_must_parse() {
        let err = Template::parse("nope %%").unwrap_err();
        assert!(matches!(err, CommandLineError::BadTemplate { .. }));
        assert_eq!(
            err.to_string(),
            "invalid template \"nope %%\" for choose-tree: unknown command: nope"
        );
        let err = Template::parse("select-window -t '%%").unwrap_err();
        assert!(err.to_string().ends_with("unterminated quote"), "{err}");
    }

    #[test]
    fn template_must_not_print() {
        let err = Template::parse("list-panes -t '%%'").unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid template \"list-panes -t '%%'\" for choose-tree: list-panes prints to the command line"
        );
        let nested = "if-pane-command vim 'kill-pane -t %%' 'list-sessions'";
        assert!(Template::parse(nested).is_err());
    }

    #[test]
    fn template_accepts_every_kind_of_id() {
        assert!(Template::parse("select-window -t '%%'").is_ok());
        assert!(Template::parse("kill-session -t '%%'").is_ok());
        assert!(Template::parse("kill-pane").is_ok());
        assert!(Template::parse("kill-pane -t '%%'").is_ok());
    }
}
