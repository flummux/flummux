//! What the tools that take a `target` share: the trait that reads it, the
//! macros that build such a tool, the macros that build a tool that takes no
//! target or nothing at all, and the list of routes.

use crate::tools::{IdKind, InvalidParams};
use rmcp::schemars::JsonSchema;

/// Parameters that hold one target of a known kind.
pub(crate) trait TargetParams: serde::de::DeserializeOwned + JsonSchema + 'static {
    /// What the target names.
    const KIND: IdKind;

    /// The target as the agent wrote it.
    fn target(&self) -> Option<&str>;
}

/// Reads a target of `kind`; `None` is the pane the agent runs in, or what
/// holds it.
pub(super) fn read_target(
    kind: IdKind,
    target: Option<&str>,
) -> Result<Option<u32>, InvalidParams> {
    target.map(|id| kind.read(id)).transpose()
}

/// Implements [`target::TargetParams`](TargetParams) for parameters with a
/// `target` field.
macro_rules! target_params {
    ($($params:ty => $kind:ident),* $(,)?) => {$(
        impl crate::tools::target::TargetParams for $params {
            const KIND: crate::tools::IdKind = crate::tools::IdKind::$kind;

            fn target(&self) -> Option<&str> {
                self.target.as_deref()
            }
        }
    )*};
}

/// Defines a tool from its type, its name, its parameters, its description and
/// how its request is made from the parameters. After the description, a tool
/// may name its `reply:` (default `Done`), its `hints:` (default
/// [`Hints::CHANGES`](crate::tools::Hints::CHANGES)) and whether
/// `invalid_is_tool_error:` (default `false`).
macro_rules! params_tool {
    (
        $tool:ident, $name:literal, $params:ty, $description:expr,
        $(reply: $reply:expr,)?
        $(hints: $hints:expr,)?
        $(invalid_is_tool_error: $invalid:expr,)?
        |$args:ident| $request:expr
    ) => {
        #[doc = concat!("The `", $name, "` tool.")]
        pub(crate) struct $tool;

        impl crate::tools::Tool for $tool {
            const NAME: &'static str = $name;
            const DESCRIPTION: &'static str = $description;
            $(const REPLY: crate::tools::ReplyKind = $reply;)?
            $(const HINTS: crate::tools::Hints = $hints;)?
            $(const INVALID_IS_TOOL_ERROR: bool = $invalid;)?
            type Params = $params;

            fn request(
                $args: $params,
            ) -> Result<flummux_protocol::AgentRequest, crate::tools::InvalidParams> {
                $request
            }
        }
    };
}

/// Defines a tool whose parameters hold a `target`: its type, its name, its
/// parameters, its description and how its request is made from the target
/// (`None` is the agent's own) and the parameters. After the description, a
/// tool may name its `reply:` (default `Done`) and its `hints:` (default
/// [`Hints::CHANGES`](crate::tools::Hints::CHANGES)).
macro_rules! target_tool {
    (
        $tool:ident, $name:literal, $params:ty, $description:expr,
        $(reply: $reply:expr,)?
        $(hints: $hints:expr,)?
        |$target:ident, $args:ident| $request:expr
    ) => {
        params_tool!(
            $tool,
            $name,
            $params,
            $description,
            $(reply: $reply,)?
            $(hints: $hints,)?
            |$args| {
                use crate::tools::target::{TargetParams, read_target};
                let $target = read_target(<$params as TargetParams>::KIND, $args.target())?;
                $request
            }
        );
    };
}

/// Defines a tool that takes a `target` and starts the caller's `command` in
/// a new pane, as [`target_tool!`] does. The parameters' `command` and `cwd`
/// are checked before the request is made from the target, the parameters
/// and the checked pair. The tool is declared destructive
/// ([`Hints::DESTROYS`](crate::tools::Hints::DESTROYS)): the command runs as
/// the user, and what it does cannot be taken back.
macro_rules! spawn_tool {
    (
        $tool:ident, $name:literal, $params:ty, $description:expr,
        reply: $reply:expr,
        |$target:ident, $args:ident, $command:ident, $cwd:ident| $request:expr
    ) => {
        target_tool!(
            $tool,
            $name,
            $params,
            $description,
            reply: $reply,
            hints: crate::tools::Hints::DESTROYS,
            |$target, $args| {
                let ($command, $cwd) =
                    crate::tools::actions::params::check_spawn($args.command, $args.cwd)?;
                $request
            }
        );
    };
}

/// What a description says of a missing `target`, so that every tool that
/// would act on a pane, or what holds one, the agent did not create says it
/// the same way: `pane`, or `"window"` or `"session"`.
macro_rules! missing_target {
    (pane) => {
        "A missing target is the pane this agent runs in, which this agent did not create, so \
         by default it is refused there: name a pane this agent created."
    };
    ($noun:literal) => {
        concat!(
            "A missing target is the ",
            $noun,
            " holding the pane this agent runs in, and this agent did not create that pane, \
             so by default it is refused there: name a ",
            $noun,
            " whose panes this agent created."
        )
    };
}

/// Defines a tool that takes no arguments: its type, its name, its
/// description, the reply it expects, its hints and the request it always
/// makes.
macro_rules! argless_tool {
    (
        $tool:ident, $name:literal, $description:expr,
        reply: $reply:ident,
        hints: $hints:ident,
        request: $request:expr $(,)?
    ) => {
        #[doc = concat!("The `", $name, "` tool.")]
        pub(crate) struct $tool;

        impl crate::tools::Tool for $tool {
            const NAME: &'static str = $name;
            const DESCRIPTION: &'static str = $description;
            const REPLY: crate::tools::ReplyKind = crate::tools::ReplyKind::$reply;
            const HINTS: crate::tools::Hints = crate::tools::Hints::$hints;
            type Params = crate::tools::NoArguments;

            fn request(
                _: crate::tools::NoArguments,
            ) -> Result<flummux_protocol::AgentRequest, crate::tools::InvalidParams> {
                Ok($request)
            }
        }
    };
}

/// The routes of tools, in the order given.
macro_rules! routes_of {
    ($($tool:ty),* $(,)?) => {
        vec![$(crate::tools::route::<$tool>()),*]
    };
}
