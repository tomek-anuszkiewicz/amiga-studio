//! Disassembly and history controls beside the Studio display.

pub mod disassembly;
pub mod temporal_bar;

use crate::theme::ColorTokens;
use egui::{CursorIcon, Rangef, Rect, Sense, Stroke, Ui};

pub(super) fn split_pane(
    ui: &Ui,
    bounds: Rect,
    id_salt: &str,
    axis: usize,
    preferred_size: &mut f32,
    size_range: Rangef,
    tokens: &ColorTokens,
) -> (Rect, Rect) {
    const HANDLE_SIZE: f32 = 6.0;
    let handle_size = HANDLE_SIZE.min(bounds.size()[axis]);
    let max = size_range.max.min(bounds.size()[axis] - handle_size);
    let min = size_range.min.min(max);
    let id = ui.make_persistent_id(id_salt);

    // Apply the drag before placing either pane, including the final pointer
    // position on release. The contents cannot move the handle after layout.
    let pointer = ui
        .ctx()
        .read_response(id)
        .filter(|response| response.dragged() || response.drag_stopped())
        .and_then(|response| response.interact_pointer_pos());
    if let Some(pointer) = pointer {
        *preferred_size = (pointer[axis] - bounds.min[axis] - handle_size * 0.5).clamp(min, max);
    }

    let mut leading = bounds;
    leading.max[axis] = bounds.min[axis] + preferred_size.clamp(min, max);
    let mut trailing = bounds;
    trailing.min[axis] = leading.max[axis] + handle_size;
    let mut handle = bounds;
    handle.min[axis] = leading.max[axis];
    handle.max[axis] = trailing.min[axis];
    let cursor = if axis == 0 {
        CursorIcon::ResizeHorizontal
    } else {
        CursorIcon::ResizeVertical
    };
    let response = ui
        .interact(handle, id, Sense::click_and_drag())
        .on_hover_and_drag_cursor(cursor)
        .on_hover_text(if axis == 0 {
            "Drag to change the width of Disassembly."
        } else {
            "Drag to change the height of the Amiga screen and history controls."
        });
    let stroke = if response.hovered() || response.dragged() {
        Stroke::new(2.0, tokens.border_active)
    } else {
        Stroke::new(1.0, tokens.border_subtle)
    };
    let painter = ui.painter();
    if axis == 0 {
        painter.vline(handle.center().x, handle.y_range(), stroke);
    } else {
        painter.hline(handle.x_range(), handle.center().y, stroke);
    }

    (leading, trailing)
}
