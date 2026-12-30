//! The bridge's side of the server's stream: the one hello, the request ids,
//! and which call each reply belongs to.

use crate::error::BridgeError;
use flummux_protocol::{
    AgentReply, AgentRequest, ClientMessage, CodecError, MAX_MESSAGE_LEN, ServerMessage,
    encode_message, read_message,
};
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};

/// What a call gets once the server's stream has ended or failed: it was
/// never sent.
const WENT_AWAY: &str = "the flummux server went away";
/// What a call in flight gets when the server's stream ends or fails. The
/// server may have run it before going, so the outcome is unknown.
const UNANSWERED: &str =
    "the flummux server went away before answering: the call may or may not have taken effect";

/// What a call the host cancelled returns. rmcp drops it: the host no longer
/// waits.
const CANCELLED: &str = "the call was cancelled";

type Waiter = oneshot::Sender<Result<AgentReply, String>>;

/// A queued request's id and the receiver of its reply.
type Sent = (u64, oneshot::Receiver<Result<AgentReply, String>>);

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
    /// Encoded messages, so that a failure to write one is the stream's.
    outbox: mpsc::UnboundedSender<Vec<u8>>,
}

impl Link {
    /// A link for an agent running in `origin_pane`, and the queue of encoded
    /// messages [`run`] writes to the server.
    pub(crate) fn new(origin_pane: Option<u32>) -> (Self, mpsc::UnboundedReceiver<Vec<u8>>) {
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

    /// Sends `request` and waits for its reply, or for `cancelled`: then the
    /// server is sent `Cancel` for it and the call returns `CANCELLED`. A
    /// call whose `cancelled` has already fired sends nothing.
    /// `name` labels the agent in the hello, if this is the first call.
    pub(crate) async fn call(
        &self,
        request: AgentRequest,
        name: Option<String>,
        cancelled: impl Future<Output = ()>,
    ) -> Result<AgentReply, String> {
        let mut cancelled = std::pin::pin!(cancelled);
        let fired = std::future::poll_fn(|cx| Poll::Ready(cancelled.as_mut().poll(cx).is_ready()));
        if fired.await {
            return Err(CANCELLED.to_owned());
        }
        let (id, reply) = self.send(request, name)?;
        tokio::select! {
            // rmcp also cancels the token when the service stops, after the
            // link has settled the call: that reply must win.
            biased;
            reply = reply => reply.unwrap_or_else(|_| Err(UNANSWERED.to_owned())),
            () = cancelled => {
                self.cancel(id);
                Err(CANCELLED.to_owned())
            }
        }
    }

    /// Asks the server to cancel call `id`. The replies to both stay
    /// registered with no one listening, so they are dropped as an
    /// abandoned call's are.
    fn cancel(&self, id: u64) {
        let mut state = self.lock();
        let _ = self.enqueue(&mut state, None, AgentRequest::Cancel { id });
    }

    /// Queues the request, after the hello if none was sent yet, and returns
    /// its id and the receiver of its reply. Queuing under the lock is what
    /// puts the one hello before every request.
    fn send(&self, request: AgentRequest, name: Option<String>) -> Result<Sent, String> {
        let mut state = self.lock();
        let hello = (!state.hello_sent).then_some(ClientMessage::AgentHello {
            origin_pane: self.origin_pane,
            name,
        });
        let sent = self.enqueue(&mut state, hello, request)?;
        state.hello_sent = true;
        Ok(sent)
    }

    /// Queues `request` under the next id, after `first` if there is one,
    /// and registers its reply. Nothing is queued once the stream has ended,
    /// or if either message cannot be encoded.
    fn enqueue(
        &self,
        state: &mut State,
        first: Option<ClientMessage>,
        request: AgentRequest,
    ) -> Result<Sent, String> {
        if let Some(text) = &state.ended {
            return Err(text.clone());
        }
        let id = state.next_id;
        let messages = first
            .into_iter()
            .chain([ClientMessage::AgentRequest { id, request }])
            .map(|message| encode_message(&message))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| not_sent(&error))?;
        for message in messages {
            if self.outbox.send(message).is_err() {
                return Err(WENT_AWAY.to_owned());
            }
        }
        state.next_id += 1;
        let (waiter, reply) = oneshot::channel();
        state.waiting.insert(id, waiter);
        Ok((id, reply))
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
    /// ended: after a refusal, the server's text; otherwise an unknown
    /// outcome for a call in flight, and [`WENT_AWAY`] for a later one.
    fn end(&self, error: &BridgeError) {
        let (in_flight, later) = match error {
            BridgeError::Refused(message) => (message.as_str(), message.as_str()),
            _ => (UNANSWERED, WENT_AWAY),
        };
        let mut state = self.lock();
        for (_, waiter) in state.waiting.drain() {
            // A call that was abandoned no longer needs to hear.
            let _ = waiter.send(Err(in_flight.to_owned()));
        }
        state.ended = Some(later.to_owned());
    }
}

/// What a call gets when its message could not be encoded, so that nothing of
/// it was sent.
fn not_sent(error: &CodecError) -> String {
    match error {
        CodecError::TooLarge { len } => format!(
            "the request is too large and was not sent: {len} bytes, at most {MAX_MESSAGE_LEN}"
        ),
        other => format!("the request was not sent: {other}"),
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
        ServerMessage::SetClipboard { .. } => "set clipboard",
        ServerMessage::Title { .. } => "title",
        ServerMessage::Bell => "bell",
        ServerMessage::Warning { .. } => "warning",
        ServerMessage::Notification { .. } => "notification",
    }
}

/// Carries `link`'s messages over `server` until the stream ends or fails,
/// then fails every call in flight. Returns why it ended.
pub(crate) async fn run<S>(
    link: &Link,
    server: S,
    mut outbox: mpsc::UnboundedReceiver<Vec<u8>>,
) -> BridgeError
where
    S: AsyncRead + AsyncWrite,
{
    let (mut reader, mut writer) = tokio::io::split(server);
    // `read_message` is not cancel-safe, so neither loop is resumed once the
    // other ends.
    let error = tokio::select! {
        Err(error) = write_all(&mut writer, &mut outbox) => {
            BridgeError::ServerFailed(CodecError::Io(error))
        }
        error = link.read_all(&mut reader) => error,
    };
    link.end(&error);
    error
}

/// Writes queued messages until a write fails. Returns `Ok` only if the
/// queue closes, which it cannot while the [`Link`] holding its sender lives.
async fn write_all<W: AsyncWrite + Unpin>(
    writer: &mut W,
    outbox: &mut mpsc::UnboundedReceiver<Vec<u8>>,
) -> io::Result<()> {
    while let Some(message) = outbox.recv().await {
        writer.write_all(&message).await?;
        writer.flush().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flummux_protocol::{SplitAxis, write_message};
    use std::future::pending;
    use tokio::io::DuplexStream;

    fn request() -> AgentRequest {
        AgentRequest::SplitPane {
            pane: None,
            axis: SplitAxis::TopBottom,
            command: None,
            cwd: None,
            focus: false,
        }
    }

    /// A request too large for any message: its text alone fills one.
    fn oversized() -> AgentRequest {
        AgentRequest::SetBuffer {
            name: None,
            text: "x".repeat(MAX_MESSAGE_LEN as usize),
            append: false,
            clipboard: false,
        }
    }

    /// A link, the queue [`run`] writes from, and the bridge's and the
    /// server's ends of the stream between them.
    struct Rig {
        link: Link,
        queued: mpsc::UnboundedReceiver<Vec<u8>>,
        ours: DuplexStream,
        theirs: DuplexStream,
    }

    fn rig() -> Rig {
        let (link, queued) = Link::new(None);
        let (ours, theirs) = tokio::io::duplex(4096);
        Rig {
            link,
            queued,
            ours,
            theirs,
        }
    }

    async fn receive(theirs: &mut DuplexStream) -> ClientMessage {
        read_message(theirs)
            .await
            .unwrap()
            .expect("the bridge closed its stream")
    }

    /// Reads one message, which must be the hello.
    async fn expect_hello(theirs: &mut DuplexStream) {
        let hello = receive(theirs).await;
        assert!(
            matches!(hello, ClientMessage::AgentHello { .. }),
            "{hello:?}"
        );
    }

    /// Reads one message, which must be request `expected`.
    async fn expect_request(theirs: &mut DuplexStream, expected: u64) -> AgentRequest {
        match receive(theirs).await {
            ClientMessage::AgentRequest { id, request } if id == expected => request,
            other => panic!("expected request {expected}, got {other:?}"),
        }
    }

    /// Answers request `id`.
    async fn reply(theirs: &mut DuplexStream, id: u64, result: Result<AgentReply, String>) {
        write_message(theirs, &ServerMessage::AgentReply { id, result })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn after_a_refusal_every_call_gets_the_servers_text() {
        let Rig {
            link,
            queued,
            ours,
            mut theirs,
        } = rig();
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
                link.call(request(), None, pending()).await,
                Err("no agents here".to_owned())
            );
        }
    }

    #[tokio::test]
    async fn a_call_in_flight_when_the_server_closes_may_have_taken_effect() {
        let Rig {
            link,
            queued,
            ours,
            mut theirs,
        } = rig();
        let server = async move {
            for _ in 0..2 {
                let message: Option<ClientMessage> = read_message(&mut theirs).await.unwrap();
                assert!(message.is_some(), "the bridge closed its stream");
            }
        };
        let (reply, error, ()) = tokio::join!(
            link.call(request(), None, pending()),
            run(&link, ours, queued),
            server
        );
        assert_eq!(
            reply,
            Err("the flummux server went away before answering: \
                 the call may or may not have taken effect"
                .to_owned())
        );
        assert!(matches!(error, BridgeError::ServerClosed), "{error:?}");
        assert_eq!(
            link.call(request(), None, pending()).await,
            Err(WENT_AWAY.to_owned())
        );
    }

    #[tokio::test]
    async fn after_the_server_closed_every_call_says_it_went_away() {
        let Rig {
            link,
            queued,
            ours,
            theirs,
        } = rig();
        drop(theirs);
        let error = run(&link, ours, queued).await;
        assert!(matches!(error, BridgeError::ServerClosed), "{error:?}");
        for _ in 0..2 {
            assert_eq!(
                link.call(request(), None, pending()).await,
                Err(WENT_AWAY.to_owned())
            );
        }
    }

    #[tokio::test]
    async fn a_call_cancelled_before_it_starts_sends_nothing() {
        let Rig {
            link, mut queued, ..
        } = rig();
        let fired = link.call(request(), None, async {}).await;
        assert_eq!(fired, Err(CANCELLED.to_owned()));
        assert!(
            queued.try_recv().is_err(),
            "no hello, no request, no cancel"
        );
    }

    #[tokio::test]
    async fn a_cancelled_call_sends_cancel_and_drops_the_late_replies() {
        let Rig {
            link,
            queued,
            ours,
            mut theirs,
        } = rig();
        let (fire, cancelled) = oneshot::channel::<()>();
        let first = link.call(request(), None, async {
            let _ = cancelled.await;
        });
        let server = async {
            expect_hello(&mut theirs).await;
            expect_request(&mut theirs, 0).await;
            fire.send(()).unwrap();
            assert_eq!(
                expect_request(&mut theirs, 1).await,
                AgentRequest::Cancel { id: 0 }
            );
            reply(&mut theirs, 0, Err("request cancelled".to_owned())).await;
            reply(&mut theirs, 1, Ok(AgentReply::Done)).await;
            expect_request(&mut theirs, 2).await;
            reply(&mut theirs, 2, Ok(AgentReply::PaneCreated { pane: 4 })).await;
        };
        let second = async {
            let cancelled = first.await;
            let next = link.call(request(), None, pending()).await;
            (cancelled, next)
        };
        let ((cancelled, next), ()) = tokio::select! {
            done = async { tokio::join!(second, server) } => done,
            error = run(&link, ours, queued) => panic!("the link ended: {error:?}"),
        };
        assert_eq!(cancelled, Err(CANCELLED.to_owned()));
        assert_eq!(next, Ok(AgentReply::PaneCreated { pane: 4 }));
    }

    #[tokio::test]
    async fn an_oversized_call_fails_alone() {
        let Rig {
            link,
            queued,
            ours,
            mut theirs,
        } = rig();
        let calls = async {
            tokio::join!(
                link.call(request(), None, pending()),
                link.call(oversized(), None, pending()),
                link.call(request(), None, pending()),
            )
        };
        let server = async {
            expect_hello(&mut theirs).await;
            for id in 0..2 {
                expect_request(&mut theirs, id).await;
            }
            for id in 0..2 {
                reply(&mut theirs, id, Ok(AgentReply::Done)).await;
            }
        };
        let ((before, refused, after), ()) = tokio::select! {
            done = async { tokio::join!(calls, server) } => done,
            error = run(&link, ours, queued) => panic!("the link ended: {error:?}"),
        };
        assert_eq!(before, Ok(AgentReply::Done));
        assert_eq!(
            refused,
            Err(
                "the request is too large and was not sent: 16777226 bytes, at most 16777216"
                    .to_owned()
            )
        );
        assert_eq!(after, Ok(AgentReply::Done));
    }

    #[tokio::test]
    async fn an_oversized_first_call_leaves_the_hello_to_the_next() {
        let Rig {
            link,
            queued,
            ours,
            mut theirs,
        } = rig();
        let calls = async {
            let refused = link.call(oversized(), None, pending()).await;
            (refused, link.call(request(), None, pending()).await)
        };
        let server = async {
            expect_hello(&mut theirs).await;
            expect_request(&mut theirs, 0).await;
            reply(&mut theirs, 0, Ok(AgentReply::Done)).await;
        };
        let ((refused, next), ()) = tokio::select! {
            done = async { tokio::join!(calls, server) } => done,
            error = run(&link, ours, queued) => panic!("the link ended: {error:?}"),
        };
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(next, Ok(AgentReply::Done));
    }

    #[tokio::test]
    async fn a_failed_write_ends_the_link() {
        let Rig {
            link,
            queued,
            ours,
            theirs: _open,
        } = rig();
        let (broken, peer) = tokio::io::duplex(64);
        drop(peer);
        let (reply, error) = tokio::join!(
            link.call(request(), None, pending()),
            run(&link, tokio::io::join(ours, broken), queued),
        );
        assert_eq!(reply, Err(UNANSWERED.to_owned()));
        assert!(
            matches!(error, BridgeError::ServerFailed(CodecError::Io(_))),
            "{error:?}"
        );
    }
}
