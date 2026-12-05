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
//! [`FuzzInput`] and [`seeds`] are shared by all three fuzz targets.

use crate::{
    ClientMessage, CodecError, MAX_MESSAGE_LEN, ServerMessage, read_message, write_message,
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fmt::Debug,
    fs, io,
    pin::pin,
    task::{Context, Poll, Waker},
};

/// Test support: a cursor over fuzz input bytes, shared by the `codec`,
/// `term` and `keys` fuzz targets and their seed tests; the crate itself does
/// not call it.
///
/// Reading past the end is not an error: [`byte`](Self::byte) yields `0` and
/// [`take`](Self::take) yields fewer bytes, so any input is a valid op stream.
#[derive(Debug, Clone)]
pub struct FuzzInput<'a> {
    rest: &'a [u8],
}

impl<'a> FuzzInput<'a> {
    /// Starts reading at the first byte of `data`.
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        Self { rest: data }
    }

    /// Reads one byte, or `0` past the end.
    pub fn byte(&mut self) -> u8 {
        self.take(1).first().copied().unwrap_or(0)
    }

    /// Reads up to `n` bytes; fewer when the input ends first.
    pub fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, rest) = self.rest.split_at(n.min(self.rest.len()));
        self.rest = rest;
        head
    }

    /// Whether every byte has been read.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }
}

/// Test support: the committed seed files of one fuzz target, as (file name,
/// bytes) sorted by name, from `fuzz/seeds/<target>/`. Shared by the `codec`,
/// `term` and `keys` seed tests; the crate itself does not call it.
///
/// # Errors
///
/// Fails when the seed directory is missing or a file cannot be read, so a
/// seed test cannot pass by finding nothing.
pub fn seeds(target: &str) -> io::Result<Vec<(String, Vec<u8>)>> {
    let dir = format!("{}/../../fuzz/seeds/{target}", env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_file() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push((name, fs::read(&path)?));
        }
    }
    out.sort();
    Ok(out)
}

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
            Err(_) => return,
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
        let seeds = seeds("codec").unwrap();
        assert!(seeds.len() >= 10, "only {} codec seeds", seeds.len());
        for (name, bytes) in seeds {
            let outcome = std::panic::catch_unwind(|| read_messages(&bytes));
            assert!(outcome.is_ok(), "seed {name} broke a property");
        }
    }

    #[test]
    fn seeds_of_a_missing_target_is_an_error() {
        assert!(seeds("no-such-target").is_err());
    }

    #[test]
    fn fuzz_input_reads_zeros_and_short_slices_past_the_end() {
        let mut input = FuzzInput::new(&[1, 2, 3]);
        assert_eq!(input.byte(), 1);
        assert_eq!(input.take(5), [2, 3]);
        assert!(input.is_empty());
        assert_eq!(input.byte(), 0);
        assert_eq!(input.take(2), []);
    }
}
