//! Length-prefixed postcard framing over async streams.

use crate::MAX_MESSAGE_LEN;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, ErrorKind};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Errors from reading or writing a framed message.
#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    /// The underlying stream failed.
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    /// The declared length exceeds [`MAX_MESSAGE_LEN`].
    #[error("message length {len} exceeds the maximum")]
    TooLarge {
        /// The declared length.
        len: u32,
    },
    /// The payload was not a valid message.
    #[error("malformed message: {0}")]
    Decode(postcard::Error),
    /// The message could not be encoded.
    #[error("cannot encode message: {0}")]
    Encode(postcard::Error),
    /// The stream ended in the middle of a message.
    #[error("stream ended inside a message")]
    Truncated,
}

/// Writes one message: a 4-byte big-endian length, then the postcard body.
///
/// # Errors
///
/// Fails if the message cannot be encoded, exceeds [`MAX_MESSAGE_LEN`], or
/// the stream fails.
pub async fn write_message<W, T>(w: &mut W, msg: &T) -> Result<(), CodecError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let body = postcard::to_stdvec(msg).map_err(CodecError::Encode)?;
    let len = u32::try_from(body.len())
        .ok()
        .filter(|len| *len <= MAX_MESSAGE_LEN)
        .ok_or(CodecError::TooLarge {
            len: u32::try_from(body.len()).unwrap_or(u32::MAX),
        })?;
    // One buffer, one write: avoids interleaving if the writer is shared.
    let mut buf = Vec::with_capacity(body.len() + 4);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&body);
    w.write_all(&buf).await?;
    w.flush().await?;
    Ok(())
}

/// Reads one message. Returns `Ok(None)` only on a clean end of stream
/// between messages.
///
/// # Errors
///
/// Fails on I/O errors, an oversized length, a stream that ends mid-message,
/// or a body that does not decode.
pub async fn read_message<R, T>(r: &mut R) -> Result<Option<T>, CodecError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len_buf = [0u8; 4];
    let first = r.read(&mut len_buf[..1]).await?;
    if first == 0 {
        return Ok(None);
    }
    read_exact_or_truncated(r, &mut len_buf[1..]).await?;
    let len = u32::from_be_bytes(len_buf);
    // Check before allocating so a hostile length cannot exhaust memory.
    if len > MAX_MESSAGE_LEN {
        return Err(CodecError::TooLarge { len });
    }
    let mut body = vec![0u8; len as usize];
    read_exact_or_truncated(r, &mut body).await?;
    postcard::from_bytes(&body)
        .map(Some)
        .map_err(CodecError::Decode)
}

async fn read_exact_or_truncated<R: AsyncRead + Unpin>(
    r: &mut R,
    buf: &mut [u8],
) -> Result<(), CodecError> {
    match r.read_exact(buf).await {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => Err(CodecError::Truncated),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Attrs, Cell, CellRun, CellWidth, Color, Cursor, FrameUpdate, ServerMessage, Size, TermModes,
    };
    use tokio::io::duplex;

    /// Feeds raw bytes to `read_message` and closes the stream.
    async fn read_raw(bytes: &[u8]) -> Result<Option<ServerMessage>, CodecError> {
        let (mut a, mut b) = duplex(1024);
        a.write_all(bytes).await.unwrap();
        drop(a);
        read_message(&mut b).await
    }

    #[tokio::test]
    async fn round_trips_frame_update() {
        let wide = Cell {
            ch: '漢',
            zerowidth: vec!['\u{301}', '\u{302}'],
            width: CellWidth::Wide,
            fg: Color::Rgb(1, 2, 3),
            bg: Color::Indexed(4),
            attrs: Attrs::BOLD | Attrs::REVERSE,
        };
        let spacer = Cell {
            width: CellWidth::WideSpacer,
            ..Cell::blank()
        };
        let msg = ServerMessage::Frame(FrameUpdate {
            size: Size::new(80, 24),
            full: true,
            runs: vec![CellRun {
                row: 2,
                col: 5,
                cells: vec![wide, spacer],
            }],
            cursor: Cursor {
                row: 2,
                col: 7,
                visible: true,
            },
            modes: TermModes {
                app_cursor: true,
                ..TermModes::default()
            },
        });
        let (mut a, mut b) = duplex(4096);
        write_message(&mut a, &msg).await.unwrap();
        let got: Option<ServerMessage> = read_message(&mut b).await.unwrap();
        assert_eq!(got, Some(msg));
    }

    #[tokio::test]
    async fn clean_eof_is_none() {
        assert!(read_raw(&[]).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn eof_inside_message_is_truncated() {
        let mut bytes = 10u32.to_be_bytes().to_vec();
        bytes.extend_from_slice(&[1, 2, 3]);
        assert!(matches!(read_raw(&bytes).await, Err(CodecError::Truncated)));
    }

    #[tokio::test]
    async fn eof_inside_length_is_truncated() {
        assert!(matches!(
            read_raw(&[0, 0]).await,
            Err(CodecError::Truncated)
        ));
    }

    #[tokio::test]
    async fn rejects_oversized_length_without_allocating() {
        let len = MAX_MESSAGE_LEN + 1;
        let result = read_raw(&len.to_be_bytes()).await;
        assert!(matches!(result, Err(CodecError::TooLarge { len: l }) if l == len));
    }

    #[tokio::test]
    async fn garbage_payload_is_decode_error() {
        let mut bytes = 3u32.to_be_bytes().to_vec();
        bytes.extend_from_slice(&[0xff, 0xff, 0xff]);
        assert!(matches!(read_raw(&bytes).await, Err(CodecError::Decode(_))));
    }
}
