//! Select eligible completed rasters and fulfill explicit stopped-picture requests.
use super::MachineOwner;
use crate::video::{FrameInfo, VideoExchange, VideoExchangeError};

impl MachineOwner {
    /// Captures the finished raster before the next slice can draw over it.
    /// Only scheduled pictures and explicit stopped inspections reach the GUI.
    pub fn publish(&mut self, exchange: &VideoExchange) -> Result<bool, VideoExchangeError> {
        let complete = self.machine.memory_bus.denise.frame_cursor.field_finished;
        let frame = &mut self.machine.memory_bus.denise.frame_builder;
        let layout = (self.generation, frame.layout);
        if self.video_layout != Some(layout) {
            if !exchange.try_invalidate()? {
                if self.picture_requests.is_empty() {
                    self.pending_image = false;
                    self.present_image = false;
                }
                return Ok(false);
            }
            self.video_layout = Some(layout);
        }
        if self.pending_image {
            let finished = frame.completed_field.filter(|_| complete);
            let info = FrameInfo {
                width: frame.width as usize,
                height: frame.height as usize,
                row_stride: frame.row_stride(),
                field_number: frame.frame_number,
                publication: 0,
                cck: self.machine.cck,
                generation: self.generation,
                #[cfg(not(target_arch = "wasm32"))]
                view_epoch: self.studio.view_epoch,
                request_id: self.picture_requests.front().copied(),
                interlaced: finished.map_or(frame.interlaced, |field| field.interlaced),
                field_odd: finished.map_or(frame.field_odd, |field| field.odd),
                complete,
            };
            // Release the preceding picture before claiming either reusable slot.
            frame.resolve_pixels();
            if !exchange.try_stage(info, frame.layout, |spare, matches| {
                frame.exchange_buffer(spare, matches)
            })? {
                if self.picture_requests.is_empty() {
                    self.pending_image = false;
                    self.present_image = false;
                }
                return Ok(false);
            }
            self.pending_image = false;
        }
        if self.present_image {
            let next = self.publication.wrapping_add(1);
            if let Some(published) = exchange.try_present(self.generation, frame.layout, next)? {
                self.present_image = false;
                if published {
                    self.picture_requests.pop_front();
                    if !self.picture_requests.is_empty() {
                        self.pending_image = true;
                        self.present_image = true;
                    }
                    self.publication = next;
                }
                return Ok(published);
            }
        }
        Ok(false)
    }
}
