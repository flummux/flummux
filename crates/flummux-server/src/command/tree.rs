//! What a `choose-tree` opens with.

use crate::bindings::Template;
use crate::floating::tree::Collapsed;
use crate::floating::tree::preview::Preview;
use crate::format::Format;

/// How a [`Command::ChooseTree`](super::Command::ChooseTree) tree opens and
/// what choosing a line in it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeOptions {
    /// Which items start folded.
    pub(crate) collapsed: Collapsed,
    /// Whether only the panes with an agent are listed, most urgent first,
    /// instead of a tree.
    pub(crate) agents: bool,
    /// The text after each line's name, or the whole line in a list of
    /// agents, expanded against the line's row.
    pub(crate) format: Format,
    /// The command line a choice runs; `None`: choosing goes to the item.
    pub(crate) template: Option<Template>,
    /// What starts under the list.
    pub(crate) preview: Preview,
}

/// Options for a tree with nothing folded, each line its pane id, no
/// preview, and `template`.
#[cfg(test)]
pub(crate) fn tree_options(template: Option<Template>) -> TreeOptions {
    use crate::format::Scope;
    let format = Format::parse("#{pane_id}", Scope::Pane, "choose-tree");
    TreeOptions {
        collapsed: Collapsed::Nothing,
        agents: false,
        format: format.unwrap(),
        template,
        preview: Preview::Off,
    }
}
