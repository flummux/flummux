//! The version handshake that opens every connection.

use crate::PROTOCOL_VERSION;
use crate::codec::{CodecError, read_message, write_message};
use crate::message::{ClientMessage, ServerMessage};
use tokio::io::{AsyncRead, AsyncWrite};

/// Why a handshake failed.
#[derive(Debug, thiserror::Error)]
pub enum HandshakeError {
    /// Reading or writing a handshake message failed.
    #[error(transparent)]
    Codec(#[from] CodecError),
    /// The peers speak different protocol versions.
    #[error("protocol version mismatch: ours {ours}, theirs {theirs}")]
    VersionMismatch {
        /// This side's version.
        ours: u32,
        /// The peer's version.
        theirs: u32,
    },
    /// The peer sent something other than the expected handshake message.
    #[error("unexpected message during handshake")]
    Unexpected,
    /// The peer closed the connection before completing the handshake.
    #[error("connection closed during handshake")]
    Closed,
}

/// Runs the client side: sends `Hello`, expects `Welcome`.
///
/// # Errors
///
/// Fails on a version mismatch, an unexpected reply, a closed stream or a
/// codec error.
pub async fn client_handshake<S>(s: &mut S) -> Result<(), HandshakeError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    write_message(
        s,
        &ClientMessage::Hello {
            version: PROTOCOL_VERSION,
        },
    )
    .await?;
    match read_message::<_, ServerMessage>(s).await? {
        Some(ServerMessage::Welcome) => Ok(()),
        Some(ServerMessage::VersionMismatch { server_version }) => {
            Err(HandshakeError::VersionMismatch {
                ours: PROTOCOL_VERSION,
                theirs: server_version,
            })
        }
        Some(_) => Err(HandshakeError::Unexpected),
        None => Err(HandshakeError::Closed),
    }
}

/// Runs the server side: expects `Hello`, replies `Welcome`, or
/// `VersionMismatch` before returning the error so the client can report it.
///
/// # Errors
///
/// Fails on a version mismatch, an unexpected first message, a closed stream
/// or a codec error.
pub async fn server_handshake<S>(s: &mut S) -> Result<(), HandshakeError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    match read_message::<_, ClientMessage>(s).await? {
        Some(ClientMessage::Hello { version }) if version == PROTOCOL_VERSION => {
            write_message(s, &ServerMessage::Welcome).await?;
            Ok(())
        }
        Some(ClientMessage::Hello { version }) => {
            write_message(
                s,
                &ServerMessage::VersionMismatch {
                    server_version: PROTOCOL_VERSION,
                },
            )
            .await?;
            Err(HandshakeError::VersionMismatch {
                ours: PROTOCOL_VERSION,
                theirs: version,
            })
        }
        Some(_) => Err(HandshakeError::Unexpected),
        None => Err(HandshakeError::Closed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Size;
    use tokio::io::duplex;

    #[tokio::test]
    async fn matching_versions_succeed() {
        let (mut c, mut s) = duplex(1024);
        let (client, server) = tokio::join!(client_handshake(&mut c), server_handshake(&mut s));
        client.unwrap();
        server.unwrap();
    }

    /// A client that says hello with `version` is refused and told ours.
    async fn assert_hello_refused(version: u32) {
        let (mut c, mut s) = duplex(1024);
        write_message(&mut c, &ClientMessage::Hello { version })
            .await
            .unwrap();
        let err = server_handshake(&mut s).await.unwrap_err();
        assert!(matches!(
            err,
            HandshakeError::VersionMismatch { ours: PROTOCOL_VERSION, theirs } if theirs == version
        ));
        let reply: Option<ServerMessage> = read_message(&mut c).await.unwrap();
        assert_eq!(
            reply,
            Some(ServerMessage::VersionMismatch {
                server_version: PROTOCOL_VERSION
            })
        );
    }

    #[tokio::test]
    async fn newer_client_is_refused() {
        assert_hello_refused(PROTOCOL_VERSION + 1).await;
    }

    #[tokio::test]
    async fn older_clients_are_refused() {
        for version in 1..PROTOCOL_VERSION {
            assert_hello_refused(version).await;
        }
    }

    #[tokio::test]
    async fn client_reports_server_mismatch() {
        let (mut c, mut s) = duplex(1024);
        write_message(
            &mut s,
            &ServerMessage::VersionMismatch {
                server_version: PROTOCOL_VERSION + 1,
            },
        )
        .await
        .unwrap();
        let err = client_handshake(&mut c).await.unwrap_err();
        assert!(matches!(
            err,
            HandshakeError::VersionMismatch { ours: PROTOCOL_VERSION, theirs }
                if theirs == PROTOCOL_VERSION + 1
        ));
    }

    #[tokio::test]
    async fn non_hello_first_message_is_unexpected() {
        let (mut c, mut s) = duplex(1024);
        write_message(&mut c, &ClientMessage::Resize(Size::new(80, 24)))
            .await
            .unwrap();
        assert!(matches!(
            server_handshake(&mut s).await,
            Err(HandshakeError::Unexpected)
        ));
    }

    #[tokio::test]
    async fn closed_stream_is_closed_error() {
        let (c, mut s) = duplex(1024);
        drop(c);
        assert!(matches!(
            server_handshake(&mut s).await,
            Err(HandshakeError::Closed)
        ));
    }
}
