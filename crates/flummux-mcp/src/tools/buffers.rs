//! The tools that keep text in the server's paste buffers: `set-buffer`,
//! `paste-buffer`, `delete-buffer` and `list-buffers`.

mod delete_buffer;
mod list_buffers;
mod paste_buffer;
mod set_buffer;

use crate::tools::Route;

/// The paste buffer tools.
pub(super) fn routes() -> Vec<Route> {
    routes_of![
        set_buffer::SetBuffer,
        paste_buffer::PasteBuffer,
        delete_buffer::DeleteBuffer,
        list_buffers::ListBuffers,
    ]
}
