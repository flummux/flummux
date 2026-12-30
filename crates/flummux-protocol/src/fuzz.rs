//! Test support for the `codec` fuzz target in `fuzz/`; not part of this
//! crate's supported API.
//!
//! The target reads its whole input as a stream of framed messages, once as
//! [`ClientMessage`]s and once as [`ServerMessage`]s, and checks that:
//!
//! - a read never blocks (a slice never returns `Pending`);
//! - a clean end of stream is reported only when no bytes are left;
//! - an oversized length is refused as `TooLarge` with exactly the declared
//!   length: the cap is [`MAX_MESSAGE_LEN`] (16 MiB), checked before the body
//!   is allocated;
//! - a read never fails with an I/O or encode error;
//! - every decoded message encodes and decodes back to itself, consuming
//!   exactly the bytes written.
//!
//! On stable only the `TooLarge` rule bounds allocation. To catch other
//! allocations sized by the input, run the target under libFuzzer with
//! `-malloc_limit_mb=32`.
//!
//! The helpers that the targets share, [`FuzzInput`], [`seeds`] and
//! [`check_seeds`], come from `flummux-types`.

pub use flummux_types::fuzz::{FuzzInput, check_seeds, seeds};

use crate::{
    ClientMessage, CodecError, MAX_MESSAGE_LEN, ServerMessage, read_message, write_message,
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fmt::Debug,
    pin::pin,
    task::{Context, Poll, Waker},
};

/// Test support: the body of the `codec` fuzz target, also run over the seed
/// corpus by this module's seed test; the crate itself does not call it.
///
/// Reads `data` as a stream of [`ClientMessage`]s and again as a stream of
/// [`ServerMessage`]s, and checks the properties in the module docs.
///
/// # Panics
///
/// Panics when a checked property does not hold; that is the finding.
pub fn read_messages(data: &[u8]) {
    read_all::<ClientMessage>(data);
    read_all::<ServerMessage>(data);
}

fn read_all<T: Serialize + DeserializeOwned + PartialEq + Debug>(data: &[u8]) {
    let mut rest = data;
    loop {
        let declared = rest.first_chunk::<4>().map(|p| u32::from_be_bytes(*p));
        let before = rest.len();
        let read = ready(read_message::<_, T>(&mut rest));
        assert!(
            !matches!(read, Err(CodecError::Io(_) | CodecError::Encode(_))),
            "reading a slice failed with {read:?}"
        );
        match read {
            Ok(None) => {
                assert_eq!(before, 0, "end of stream reported with bytes left");
                return;
            }
            Ok(Some(message)) => {
                assert!(before - rest.len() >= 4, "a message consumed no frame");
                assert!(
                    declared.is_some_and(|len| len <= MAX_MESSAGE_LEN),
                    "a length over the cap was read as a message"
                );
                round_trip(&message);
            }
            Err(CodecError::TooLarge { len }) => {
                assert!(
                    len > MAX_MESSAGE_LEN,
                    "TooLarge for a length within the cap"
                );
                assert_eq!(
                    Some(len),
                    declared,
                    "TooLarge differs from the declared length"
                );
                return;
            }
            Err(_) => {
                assert!(
                    declared.is_none_or(|len| len <= MAX_MESSAGE_LEN),
                    "a length over the cap was not refused as TooLarge"
                );
                return;
            }
        }
    }
}

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(message: &T) {
    let mut wire = Vec::new();
    let written = ready(write_message(&mut wire, message));
    assert!(written.is_ok(), "a decoded message did not encode");
    let mut stream = wire.as_slice();
    let back = ready(read_message::<_, T>(&mut stream));
    assert_eq!(back.ok().flatten().as_ref(), Some(message));
    assert!(stream.is_empty(), "re-reading left bytes over");
}

/// Drives a future over an in-memory stream, which never returns `Pending`.
fn ready<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    match pin!(future).poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => unreachable!("an in-memory stream never blocks"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seed_corpus_holds_the_properties() {
        check_seeds("codec", 12, read_messages);
    }

    #[test]
    fn oversized_and_truncated_headers_satisfy_the_stream_check() {
        read_messages(&[0x01, 0x00, 0x00, 0x01]);
        read_messages(&[0x00, 0x00, 0x00, 0x09, 0x01]);
        read_messages(&[0x00, 0x00]);
    }
}
