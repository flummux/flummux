//! The message row: text drawn over one row of a client's frame, the status
//! bar's, or the bottom one without a bar.

use flummux_protocol::{Attrs, Cell, Color, Size};

use super::BorderStyle;
use super::text::{Wrap, clusters, styled_cells, wrap};
use crate::format::Span;

/// The message row's own style: reverse video in the default colours. A
/// message's `#[default]` returns to it, and the row is padded in it.
pub(crate) const MESSAGE_STYLE: BorderStyle = BorderStyle {
    fg: Color::Default,
    bg: Color::Default,
    attrs: Attrs::REVERSE,
};

/// The text of `spans`, joined, without their styles.
pub(super) fn joined_text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

/// Each character of `spans` in order, with its style.
pub(super) fn styled_chars(spans: &[Span]) -> impl Iterator<Item = (char, BorderStyle)> {
    spans
        .iter()
        .flat_map(|span| span.text.chars().map(|c| (c, span.style)))
}

/// `chars` as spans, one for each run of characters in the same style.
pub(super) fn spans_of(chars: impl Iterator<Item = (char, BorderStyle)>) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for (c, style) in chars {
        match spans.last_mut() {
            Some(span) if span.style == style => span.text.push(c),
            _ => spans.push(Span {
                style,
                text: c.into(),
            }),
        }
    }
    spans
}

/// The cells of `spans` wrapped at words into rows of at most `cols`
/// columns, each cell in the colours and attributes its character has in
/// `spans`. The spans' texts are joined and each line of them is broken by
/// [`wrap`]; each row is laid out by [`styled_cells`], without blanks after
/// its text.
pub(super) fn wrap_spans(spans: &[Span], cols: u16) -> Vec<Vec<Cell>> {
    let text = joined_text(spans);
    let mut styles = styled_chars(spans).map(|(_, style)| style);
    let mut rows = Vec::new();
    for paragraph in text.split('\n') {
        let in_paragraph: Vec<BorderStyle> =
            styles.by_ref().take(paragraph.chars().count()).collect();
        styles.next();
        rows.extend(wrap_paragraph(paragraph, &in_paragraph, cols));
    }
    rows
}

/// The rows of `text`, which has no `\n`, as [`wrap_spans`] lays them out;
/// `styles` has the style of each of its characters. [`wrap`] keeps every
/// cluster of the text or puts one other in its place, but for the lone
/// space a break is made at, so the clusters of its lines are paired with
/// those of the text.
fn wrap_paragraph(text: &str, styles: &[BorderStyle], cols: u16) -> Vec<Vec<Cell>> {
    let mut at = 0;
    let mut source = clusters(text)
        .map(|cluster| {
            let style = styles[at];
            at += cluster.text.chars().count();
            (cluster.text, style)
        })
        .peekable();
    let mut rows = Vec::new();
    for line in wrap(text, cols, Wrap::Words) {
        if !rows.is_empty() {
            source.next_if(|&(cluster, _)| cluster == " ");
        }
        let paired = clusters(&line).zip(source.by_ref());
        let spans: Vec<Span> = paired
            .map(|(cluster, (_, style))| Span {
                style,
                text: cluster.text.to_owned(),
            })
            .collect();
        rows.push(styled_cells(&spans, cols));
    }
    rows
}

/// Draws `cells`, laid out by [`styled_cells`](super::styled_cells) for the
/// width of `size`, over the last row of `frame`, a grid of `size`, and pads
/// the rest of the row with blanks in [`MESSAGE_STYLE`]: the whole row is the
/// message's.
pub(crate) fn overlay_message(frame: &mut [Cell], size: Size, cells: &[Cell]) {
    if let Some(last) = size.rows.checked_sub(1) {
        overlay_message_at(frame, size, last, cells);
    }
}

/// Like [`overlay_message`], over the row `row` of `frame` instead of the
/// last. A row outside the frame is left alone.
pub(crate) fn overlay_message_at(frame: &mut [Cell], size: Size, row: u16, cells: &[Cell]) {
    let cols = usize::from(size.cols);
    let first = usize::from(row) * cols;
    let Some(row) = frame.get_mut(first..first + cols) else {
        return;
    };
    let pad = Cell {
        fg: MESSAGE_STYLE.fg,
        bg: MESSAGE_STYLE.bg,
        attrs: MESSAGE_STYLE.attrs,
        ..Cell::blank()
    };
    let mut laid_out = cells.iter();
    for cell in row {
        *cell = laid_out.next().cloned().unwrap_or_else(|| pad.clone());
    }
}
