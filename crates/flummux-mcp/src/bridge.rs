//! The MCP server the agent host talks to, and [`serve`], which runs it.

use crate::error::BridgeError;
use crate::link::{self, Link};
use crate::tools::{self, Route};
use flummux_protocol::MAX_MESSAGE_LEN;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::{MaybeSendFuture, QuitReason, RequestContext, ServerInitializeError};
use rmcp::transport::async_rw::AsyncRwTransport;
use rmcp::{RoleServer, ServerHandler, ServiceExt};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};
use tracing::warn;

/// The longest line, and so the largest JSON-RPC message, the bridge reads
/// from the host. It is a multiple of [`MAX_MESSAGE_LEN`] because a call's
/// JSON is longer than the message made from it: a call too large for a
/// message must still reach the link, which tells the agent so.
const MAX_LINE_LEN: usize = 4 * MAX_MESSAGE_LEN as usize;

/// How the bridge presents its agent to the server.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The pane the agent runs in, from `$FLUMMUX_PANE`.
    pub origin_pane: Option<u32>,
}

/// Serves flummux's agent tools over MCP on `mcp_in` and `mcp_out`, and
/// forwards each call to the server on `server`, a stream on which the
/// protocol handshake is already done.
///
/// # Errors
///
/// Fails if the server's stream ends, fails or refuses the agent, if MCP
/// initialisation fails, or if the MCP service stops unexpectedly. Returns
/// `Ok` when the MCP side closes, before or after initialisation.
pub async fn serve<S, I, O>(
    server: S,
    mcp_in: I,
    mcp_out: O,
    options: Options,
) -> Result<(), BridgeError>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
    I: AsyncRead + Send + Unpin + 'static,
    O: AsyncWrite + Send + Unpin + 'static,
{
    let (link, outbox) = Link::new(options.origin_pane);
    let link = Arc::new(link);
    let ended = link::run(&link, server, outbox);
    tokio::pin!(ended);
    let bridge = Bridge {
        link: Arc::clone(&link),
        routes: tools::routes(),
    };
    let host = AsyncRwTransport::new(mcp_in, mcp_out).with_max_line_length(MAX_LINE_LEN);
    let running = tokio::select! {
        error = &mut ended => return Err(error),
        running = bridge.serve(host) => match running {
            Ok(running) => running,
            Err(ServerInitializeError::ConnectionClosed(_)) => return Ok(()),
            Err(error) => return Err(BridgeError::Initialize(Box::new(error))),
        },
    };
    let cancel = running.cancellation_token();
    let waiting = running.waiting();
    tokio::pin!(waiting);
    tokio::select! {
        quit = &mut waiting => service_ended(quit),
        error = &mut ended => {
            cancel.cancel();
            // The link has settled every call in flight, so their responses
            // drain before the service stops.
            if let Err(error) = service_ended(waiting.await) {
                warn!(%error, "the MCP service did not stop cleanly");
            }
            Err(error)
        }
    }
}

fn service_ended(quit: Result<QuitReason, tokio::task::JoinError>) -> Result<(), BridgeError> {
    match quit {
        Ok(QuitReason::JoinError(error)) | Err(error) => Err(BridgeError::Service(error)),
        Ok(_) => Ok(()),
    }
}

/// The MCP server: lists the tools and forwards their calls over the link.
struct Bridge {
    link: Arc<Link>,
    routes: Vec<Route>,
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("flummux", env!("CARGO_PKG_VERSION")))
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> + MaybeSendFuture + '_ {
        let tools = self.routes.iter().map(|route| route.tool.clone()).collect();
        std::future::ready(Ok(ListToolsResult::with_all_items(tools)))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(route) = self
            .routes
            .iter()
            .find(|route| route.tool.name == request.name)
        else {
            let message = format!(
                "there is no tool named {:?}",
                flummux_protocol::excerpt(&request.name)
            );
            return Err(ErrorData::invalid_params(message, None));
        };
        let prepared = match route.prepare(request.arguments.unwrap_or_default()) {
            Ok(prepared) => prepared,
            Err(error) if route.invalid_is_tool_error => {
                return Ok(tool_error(error.to_string()).into());
            }
            Err(error) => return Err(ErrorData::invalid_params(error.to_string(), None)),
        };
        let name = context.client_info().map(|info| info.name);
        let result = match self
            .link
            .call(prepared.request, name, context.ct.cancelled())
            .await
            .and_then(prepared.finish)
        {
            Ok(value) => tools::tool_result(value),
            Err(text) => tool_error(text),
        };
        Ok(result.into())
    }
}

/// The result of a call that failed, for the reason `text`.
fn tool_error(text: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text)])
}
