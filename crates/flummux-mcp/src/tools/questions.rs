//! The tools that ask the person a question and take it back: `prompt-user`
//! and `withdraw-prompt`.

mod prompt_user;
mod withdraw_prompt;

use crate::tools::Route;

/// The question tools.
pub(super) fn routes() -> Vec<Route> {
    routes_of![prompt_user::PromptUser, withdraw_prompt::WithdrawPrompt]
}
