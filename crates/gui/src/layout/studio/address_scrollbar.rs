use egui::{pos2, vec2, Rect, Response};

pub(super) struct AddressScrollbar {
    pub(super) thumb_rect: Rect,
    track_top: f32,
    thumb_height: f32,
    travel: f32,
    address: u32,
    address_mask: u32,
}

impl AddressScrollbar {
    pub(super) fn new(track: Rect, track_height: f32, address: u32, address_mask: u32) -> Self {
        let thumb_height = 24.0_f32.max(track_height * 0.08);
        let fraction = (address as f32 / address_mask as f32).clamp(0.0, 1.0);
        let travel = (track.height() - thumb_height).max(1.0);
        let thumb_top = track.top() + fraction * travel;
        let thumb_rect = Rect::from_min_size(
            pos2(track.left() + 1.0, thumb_top),
            vec2(track.width() - 2.0, thumb_height),
        );
        Self {
            thumb_rect,
            track_top: track.top(),
            thumb_height,
            travel,
            address,
            address_mask,
        }
    }

    pub(super) fn address_after_input(&self, response: &Response, page_bytes: u32) -> Option<u32> {
        if response.dragged() {
            let pointer = response.ctx.input(|input| input.pointer.latest_pos())?;
            let rel_y =
                (pointer.y - self.track_top - self.thumb_height / 2.0).clamp(0.0, self.travel);
            let fraction = rel_y / self.travel;
            return Some(((fraction * self.address_mask as f32) as u32) & self.address_mask);
        }
        if response.clicked() {
            let pointer = response.interact_pointer_pos()?;
            if pointer.y < self.thumb_rect.top() {
                return Some(self.address.wrapping_sub(page_bytes) & self.address_mask);
            }
            if pointer.y > self.thumb_rect.bottom() {
                return Some(self.address.wrapping_add(page_bytes) & self.address_mask);
            }
        }
        None
    }
}
