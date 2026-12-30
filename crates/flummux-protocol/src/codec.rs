//! Length-prefixed postcard framing over async streams.

use crate::MAX_MESSAGE_LEN;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, ErrorKind};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Errors from reading or writing a framed message. The text holds the whole
/// cause, so there is no `source()`.
#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    /// The underlying stream failed.
    #[error("i/o error: {0}")]
    Io(io::Error),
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

impl From<io::Error> for CodecError {
    fn from(error: io::Error) -> CodecError {
        CodecError::Io(error)
    }
}

/// Size of the big-endian length prefix before each body.
const LEN_PREFIX: usize = 4;

/// Encodes one message as it goes on the wire: a 4-byte big-endian length,
/// then the postcard body.
///
/// # Errors
///
/// Fails if the message cannot be encoded or its body exceeds
/// [`MAX_MESSAGE_LEN`].
pub fn encode_message<T: Serialize>(msg: &T) -> Result<Vec<u8>, CodecError> {
    let mut buf = postcard::to_extend(msg, vec![0u8; LEN_PREFIX]).map_err(CodecError::Encode)?;
    let body_len = buf.len() - LEN_PREFIX;
    let len = u32::try_from(body_len)
        .ok()
        .filter(|len| *len <= MAX_MESSAGE_LEN)
        .ok_or(CodecError::TooLarge {
            len: u32::try_from(body_len).unwrap_or(u32::MAX),
        })?;
    buf[..LEN_PREFIX].copy_from_slice(&len.to_be_bytes());
    Ok(buf)
}

/// Writes one message: the bytes [`encode_message`] returns for it.
///
/// # Errors
///
/// Fails if [`encode_message`] does, before anything is written, or if the
/// stream fails.
pub async fn write_message<W, T>(w: &mut W, msg: &T) -> Result<(), CodecError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let buf = encode_message(msg)?;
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
    use crate::frame::fully_marked;
    use crate::{
        Cell, CellRun, CellWidth, Cursor, CursorShape, CursorStyle, FrameUpdate, ServerMessage,
        Size, TermModes,
    };
    use tokio::io::duplex;

    /// Feeds raw bytes to `read_message` and closes the stream.
    async fn read_raw(bytes: &[u8]) -> Result<Option<ServerMessage>, CodecError> {
        let (mut a, mut b) = duplex(1024);
        a.write_all(bytes).await.unwrap();
        drop(a);
        read_message(&mut b).await
    }

    /// The encoding `write_message` has always produced: the body's length as
    /// four big-endian bytes, then the postcard body.
    fn reference_encoding<T: Serialize>(msg: &T) -> Vec<u8> {
        let body = postcard::to_stdvec(msg).unwrap();
        let mut wire = u32::try_from(body.len()).unwrap().to_be_bytes().to_vec();
        wire.extend_from_slice(&body);
        wire
    }

    /// What `write_message` puts on the wire for `msg`.
    async fn written<T: Serialize>(msg: &T) -> (Result<(), CodecError>, Vec<u8>) {
        let mut out = Vec::new();
        let result = write_message(&mut out, msg).await;
        (result, out)
    }

    /// A string whose whole encoding (a 4-byte varint length, then the text)
    /// is `body_len` bytes. Valid for `body_len` from 2^21 + 4 to 2^28 + 3,
    /// where postcard's length varint takes four bytes; the 16 MiB cases are
    /// inside it.
    fn string_with_body_len(body_len: u32) -> String {
        "x".repeat(body_len as usize - 4)
    }

    /// A value whose encoding fails after it has already emitted bytes.
    struct FailsMidway;

    impl Serialize for FailsMidway {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::{Error, SerializeTuple};
            let mut tuple = serializer.serialize_tuple(2)?;
            tuple.serialize_element(&0xdead_beef_u32)?;
            Err(S::Error::custom("fails midway"))
        }
    }

    #[tokio::test]
    async fn small_message_bytes_are_unchanged() {
        let msg = ServerMessage::Welcome;
        let (result, wire) = written(&msg).await;
        result.unwrap();
        assert_eq!(wire, reference_encoding(&msg));
    }

    #[tokio::test]
    async fn full_frame_bytes_are_unchanged() {
        let (cols, rows) = (200u16, 50u16);
        let msg = ServerMessage::Frame(FrameUpdate {
            size: Size::new(cols, rows),
            full: true,
            runs: (0..rows)
                .map(|row| CellRun {
                    row,
                    col: 0,
                    cells: vec![fully_marked('漢'); usize::from(cols)],
                })
                .collect(),
            cursor: Cursor {
                row: 3,
                col: 4,
                visible: true,
                style: CursorStyle::default(),
            },
            modes: TermModes::default(),
        });
        let (result, wire) = written(&msg).await;
        result.unwrap();
        assert_eq!(wire, reference_encoding(&msg));
    }

    #[tokio::test]
    async fn largest_body_bytes_are_unchanged() {
        let msg = string_with_body_len(MAX_MESSAGE_LEN);
        let (result, wire) = written(&msg).await;
        result.unwrap();
        assert_eq!(wire[..4], MAX_MESSAGE_LEN.to_be_bytes());
        assert_eq!(wire, reference_encoding(&msg));
    }

    #[tokio::test]
    async fn oversized_body_is_refused_and_nothing_is_written() {
        let msg = string_with_body_len(MAX_MESSAGE_LEN + 1);
        let (result, wire) = written(&msg).await;
        assert!(matches!(
            result,
            Err(CodecError::TooLarge { len }) if len == MAX_MESSAGE_LEN + 1
        ));
        assert_eq!(wire, Vec::<u8>::new());
    }

    #[tokio::test]
    async fn failed_encoding_writes_nothing() {
        let (result, wire) = written(&FailsMidway).await;
        assert!(matches!(result, Err(CodecError::Encode(_))));
        assert_eq!(wire, Vec::<u8>::new());
    }

    #[tokio::test]
    async fn round_trips_frame_update() {
        let wide = fully_marked('漢');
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
                style: CursorStyle::Shaped {
                    shape: CursorShape::Bar,
                    blinking: true,
                },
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
