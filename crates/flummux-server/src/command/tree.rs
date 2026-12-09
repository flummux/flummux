//! What a `choose-tree` opens with.

use crate::bindings::Template;
use crate::floating::tree::Collapsed;
use crate::format::Format;

/// How a [`Command::ChooseTree`](super::Command::ChooseTree) tree opens and
/// what choosing a line in it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeOptions {
    /// Which items start folded.
    collapsed: Collapsed,
    /// The text after each line's name, expanded against the line's row.
    format: Format,
    /// The command line a choice runs; `None`: choosing goes to the item.
    template: Option<Template>,
}

impl TreeOptions {
    /// Options that fold by `collapsed`, draw each line with `format` and
    /// run `template` on a choice.
    pub(crate) fn new(collapsed: Collapsed, format: Format, template: Option<Template>) -> Self {
        TreeOptions {
            collapsed,
            format,
            template,
        }
    }

    /// Which items start folded.
    pub(crate) fn collapsed(&self) -> Collapsed {
        self.collapsed
    }

    /// The text after each line's name.
    pub(crate) fn format(&self) -> &Format {
        &self.format
    }

    /// The command line a choice runs, if any.
    pub(crate) fn template(&self) -> Option<&Template> {
        self.template.as_ref()
    }
}

/// Options for a tree with nothing folded, each line its pane id, and
/// `template`.
#[cfg(test)]
pub(crate) fn tree_options(template: Option<Template>) -> TreeOptions {
    use crate::format::Scope;
    let format = Format::parse("#{pane_id}", Scope::Pane, "choose-tree");
    TreeOptions::new(Collapsed::Nothing, format.unwrap(), template)
}
