//! The tools that ask the person a question, wait for it again and take it
//! back: `prompt-user`, `await-prompt` and `withdraw-prompt`.

mod await_prompt;
mod prompt_user;
mod withdraw_prompt;

use std::ops::RangeInclusive;

use crate::tools::seconds::millis;
use crate::tools::{InvalidParams, Route};

/// The milliseconds a question may stay and a call may wait for one: the
/// server's [`PROMPT_MS_RANGE`](flummux_protocol::PROMPT_MS_RANGE).
const PROMPT_MS: RangeInclusive<u32> = 1_000..=86_400_000;

/// `seconds`, a call's `wait`, in milliseconds.
fn seconds_to_wait(seconds: f64) -> Result<u64, InvalidParams> {
    millis("wait", seconds, &PROMPT_MS).map(u64::from)
}

/// The question tools.
pub(super) fn routes() -> Vec<Route> {
    routes_of![
        prompt_user::PromptUser,
        await_prompt::AwaitPrompt,
        withdraw_prompt::WithdrawPrompt
    ]
}
