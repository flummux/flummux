//! Lists whose neighbouring texts are kept as one item.

/// Appends `text` to the text of the item that ends `items`, which `last`
/// gives when that item is one of text, else as the new item `new` makes of
/// it. An empty text adds nothing.
pub(super) fn push_text<T>(
    items: &mut Vec<T>,
    text: &str,
    last: impl FnOnce(&mut T) -> Option<&mut String>,
    new: impl FnOnce(String) -> T,
) {
    if text.is_empty() {
        return;
    }
    if let Some(end) = items.last_mut().and_then(last) {
        end.push_str(text);
    } else {
        items.push(new(text.to_owned()));
    }
}
