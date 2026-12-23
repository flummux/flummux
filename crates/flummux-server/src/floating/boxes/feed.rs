//! Placement of a client's message and warning boxes.

use std::cmp::Reverse;

use super::{Body, BoxPosition, MAX_NOTICES, Screen, Shown};

/// The number and start row of each notice that fits. In paint order the
/// first member of a stack is its oldest ordinary message, or its oldest
/// warning when there are no ordinary messages. The same holds across stacks.
pub(super) fn layout(shown: &[Shown], screen: Screen) -> Vec<(u64, u16)> {
    let mut notices: Vec<_> = shown
        .iter()
        .filter_map(|up| match &up.float.body {
            Body::Message(notice) => Some((notice.position, up)),
            _ => None,
        })
        .collect();
    let mut rows = Vec::with_capacity(notices.len());
    'repack: loop {
        rows.clear();
        for (at, &(position, up)) in notices.iter().enumerate() {
            if rows.iter().any(|&(nth, _)| nth == up.nth) {
                continue;
            }
            let mut stack: Vec<_> = notices[at..]
                .iter()
                .filter_map(|&(pos, up)| (pos == position).then_some(up))
                .collect();
            stack.sort_unstable_by_key(|up| Reverse(up.nth));
            if !place(&stack, position, screen, &mut rows) {
                notices.remove(at);
                continue 'repack;
            }
        }
        if notices.len() <= MAX_NOTICES {
            return rows;
        }
        notices.remove(0);
    }
}

/// Places one stack, newest first, if its frames fit from the anchor to the
/// opposite edge. Every frame already fits the area on its own.
fn place(
    stack: &[&Shown],
    position: BoxPosition,
    screen: Screen,
    rows: &mut Vec<(u64, u16)>,
) -> bool {
    let area = screen.area(position);
    let above = match position {
        BoxPosition::Center => (area.rows - stack[0].panel.rect.rows) / 2,
        _ => 0,
    };
    let height: u32 = stack.iter().map(|up| u32::from(up.panel.rect.rows)).sum();
    if height > u32::from(area.rows - above) {
        return false;
    }
    let upwards = matches!(
        position,
        BoxPosition::BottomLeft | BoxPosition::Bottom | BoxPosition::BottomRight
    );
    let mut edge = area.row + if upwards { area.rows } else { above };
    for up in stack {
        let height = up.panel.rect.rows;
        if upwards {
            edge -= height;
        }
        rows.push((up.nth, edge));
        if !upwards {
            edge += height;
        }
    }
    true
}
