//! The bridge's side of the server's stream: the one hello, the request ids,
//! and which call each reply belongs to.

use crate::error::BridgeError;
use flummux_protocol::{
    AgentReply, AgentRequest, ClientMessage, CodecError, ServerMessage, read_message, write_message,
};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};

/// What every call gets once the server's stream has ended or failed.
const WENT_AWAY: &str = "the flummux server went away";

type Waiter = oneshot::Sender<Result<AgentReply, String>>;

struct State {
    next_id: u64,
    waiting: HashMap<u64, Waiter>,
    hello_sent: bool,
    welcomed: bool,
    /// Set once the stream has ended: what every later call gets.
    ended: Option<String>,
}

/// The calls in flight on the server's stream.
pub(crate) struct Link {
    state: Mutex<State>,
    origin_pane: Option<u32>,
    outbox: mpsc::UnboundedSender<ClientMessage>,
}

impl Link {
    /// A link for an agent running in `origin_pane`, and the queue of
    /// messages [`run`] writes to the server.
    pub(crate) fn new(origin_pane: Option<u32>) -> (Self, mpsc::UnboundedReceiver<ClientMessage>) {
        let (outbox, queued) = mpsc::unbounded_channel();
        let state = State {
            next_id: 0,
            waiting: HashMap::new(),
            hello_sent: false,
            welcomed: false,
            ended: None,
        };
        let link = Self {
            state: Mutex::new(state),
            origin_pane,
            outbox,
        };
        (link, queued)
    }

    /// Sends `request` and waits for its reply. `name` labels the agent in
    /// the hello, if this is the first call.
    pub(crate) async fn call(
        &self,
        request: AgentRequest,
        name: Option<String>,
    ) -> Result<AgentReply, String> {
        let reply = self.send(request, name)?;
        reply.await.unwrap_or_else(|_| Err(WENT_AWAY.to_owned()))
    }

    /// Queues the request, after the hello if none was sent yet. Queuing
    /// under the lock is what puts the one hello before every request.
    fn send(
        &self,
        request: AgentRequest,
        name: Option<String>,
    ) -> Result<oneshot::Receiver<Result<AgentReply, String>>, String> {
        let mut state = self.lock();
        if let Some(text) = &state.ended {
            return Err(text.clone());
        }
        let id = state.next_id;
        let hello = (!state.hello_sent).then_some(ClientMessage::AgentHello {
            origin_pane: self.origin_pane,
            name,
        });
        for message in hello
            .into_iter()
            .chain([ClientMessage::AgentRequest { id, request }])
        {
            if self.outbox.send(message).is_err() {
                return Err(WENT_AWAY.to_owned());
            }
        }
        state.hello_sent = true;
        state.next_id += 1;
        let (waiter, reply) = oneshot::channel();
        state.waiting.insert(id, waiter);
        Ok(reply)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn read_all<R: AsyncRead + Unpin>(&self, reader: &mut R) -> BridgeError {
        loop {
            match read_message(reader).await {
                Ok(Some(message)) => {
                    if let Some(error) = self.receive(message) {
                        return error;
                    }
                }
                Ok(None) => return BridgeError::ServerClosed,
                Err(error) => return BridgeError::ServerFailed(error),
            }
        }
    }

    /// Acts on one message from the server; returns why the link ends, if it
    /// does.
    fn receive(&self, message: ServerMessage) -> Option<BridgeError> {
        let mut state = self.lock();
        match message {
            ServerMessage::AgentReply { id, result } => {
                if let Some(waiter) = state.waiting.remove(&id) {
                    if waiter.send(result).is_err() {
                        debug!(id, "a reply came for a call that was abandoned");
                    }
                } else {
                    warn!(id, "ignored a reply for no call in flight");
                }
            }
            ServerMessage::AgentWelcome { agent } => {
                state.welcomed = true;
                debug!(agent, "registered as an agent");
            }
            ServerMessage::Error { message } if !state.welcomed => {
                return Some(BridgeError::Refused(message));
            }
            other => warn!(kind = kind(&other), "ignored a message from the server"),
        }
        None
    }

    /// Fails every call in flight, and every later call, with why the link
    /// ended.
    fn end(&self, error: &BridgeError) {
        let text = match error {
            BridgeError::Refused(message) => message.clone(),
            _ => WENT_AWAY.to_owned(),
        };
        let mut state = self.lock();
        for (_, waiter) in state.waiting.drain() {
            // A call that was abandoned no longer needs to hear.
            let _ = waiter.send(Err(text.clone()));
        }
        state.ended = Some(text);
    }
}

/// Which kind of message `message` is, for logs: its contents can be large.
fn kind(message: &ServerMessage) -> &'static str {
    match message {
        ServerMessage::Welcome => "welcome",
        ServerMessage::VersionMismatch { .. } => "version mismatch",
        ServerMessage::SessionCreated { .. } => "session created",
        ServerMessage::Attached { .. } => "attached",
        ServerMessage::Frame(_) => "frame",
        ServerMessage::Detached { .. } => "detached",
        ServerMessage::Error { .. } => "error",
        ServerMessage::CommandResult { .. } => "command result",
        ServerMessage::HostModes { .. } => "host modes",
        ServerMessage::AgentWelcome { .. } => "agent welcome",
        ServerMessage::AgentReply { .. } => "agent reply",
    }
}

/// Carries `link`'s messages over `server` until the stream ends or fails,
/// then fails every call in flight. Returns why it ended.
pub(crate) async fn run<S>(
    link: &Link,
    server: S,
    mut outbox: mpsc::UnboundedReceiver<ClientMessage>,
) -> BridgeError
where
    S: AsyncRead + AsyncWrite,
{
    let (mut reader, mut writer) = tokio::io::split(server);
    // `read_message` is not cancel-safe, so neither loop is resumed once the
    // other ends.
    let error = tokio::select! {
        Err(error) = write_all(&mut writer, &mut outbox) => BridgeError::ServerFailed(error),
        error = link.read_all(&mut reader) => error,
    };
    link.end(&error);
    error
}

/// Writes queued messages until a write fails. Returns `Ok` only if the
/// queue closes, which it cannot while the [`Link`] holding its sender lives.
async fn write_all<W: AsyncWrite + Unpin>(
    writer: &mut W,
    outbox: &mut mpsc::UnboundedReceiver<ClientMessage>,
) -> Result<(), CodecError> {
    while let Some(message) = outbox.recv().await {
        write_message(writer, &message).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_protocol::SplitAxis;

    fn request() -> AgentRequest {
        AgentRequest::SplitPane {
            pane: None,
            axis: SplitAxis::TopBottom,
            command: None,
            cwd: None,
            focus: false,
        }
    }

    #[tokio::test]
    async fn after_a_refusal_every_call_gets_the_servers_text() {
        let (link, queued) = Link::new(None);
        let (ours, mut theirs) = tokio::io::duplex(4096);
        let refusal = ServerMessage::Error {
            message: "no agents here".to_owned(),
        };
        write_message(&mut theirs, &refusal).await.unwrap();
        let error = run(&link, ours, queued).await;
        assert!(
            matches!(&error, BridgeError::Refused(text) if text == "no agents here"),
            "{error:?}"
        );
        for _ in 0..2 {
            assert_eq!(
                link.call(request(), None).await,
                Err("no agents here".to_owned())
            );
        }
    }

    #[tokio::test]
    async fn after_the_server_closed_every_call_says_it_went_away() {
        let (link, queued) = Link::new(None);
        let (ours, theirs) = tokio::io::duplex(4096);
        drop(theirs);
        let error = run(&link, ours, queued).await;
        assert!(matches!(error, BridgeError::ServerClosed), "{error:?}");
        for _ in 0..2 {
            assert_eq!(link.call(request(), None).await, Err(WENT_AWAY.to_owned()));
        }
    }
}
