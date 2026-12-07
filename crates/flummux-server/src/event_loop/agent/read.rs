//! What an agent reads (issue #18): `CapturePane`, a pane's lines, and
//! `ListSessions`, `ListWindows` and `ListPanes`, the listings that give it
//! the ids its other requests name. No request is mapped yet, so each is
//! answered as unsupported.

pub(super) use super::unmapped as answer;
