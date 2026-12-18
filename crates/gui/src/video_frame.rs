//! Video image data retained between presentations.

use crate::host_commands::HostStatus;
use crate::video::FrameInfo;
use egui::{Color32, ColorImage};
use exchange::host_runtime::fatal_emulation_error;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Amiga image scale, independent of interface zoom and host DPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ScreenScale {
    #[default]
    Fit,
    Half,
    One,
    Two,
    Four,
}

pub struct VideoFrame {
    pub(crate) info: FrameInfo,
    pub(crate) image: egui::ImageData,
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("VideoFrame")
            .field(&self.info)
            .finish()
    }
}

impl VideoFrame {
    pub(crate) fn matches(&self, status: HostStatus) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.info.view_epoch != status.view_epoch {
            return false;
        }
        self.info.generation == status.generation && (status.running || self.info.cck == status.cck)
    }
}

/// GUI-owned images shared with the active texture update and native Game capture.
#[derive(Debug, Default)]
pub struct VideoImages {
    images: Option<[Arc<ColorImage>; 3]>,
}

impl VideoImages {
    pub(crate) fn convert(&mut self, info: FrameInfo, raw: &[u32]) -> VideoFrame {
        let size = [info.width, info.height];
        if self
            .images
            .as_ref()
            .is_some_and(|images| images[0].resolution() != size)
        {
            self.images = None;
        }
        let images = self.images.get_or_insert_with(|| {
            std::array::from_fn(|_| Arc::new(ColorImage::filled(size, Color32::BLACK)))
        });
        for image in images {
            if let Some(destination) = Arc::get_mut(image) {
                convert_frame(info, raw, destination);
                return VideoFrame {
                    info,
                    image: Arc::clone(image).into(),
                };
            }
        }
        fatal_emulation_error(format_args!("All GUI picture buffers still have readers"))
    }
}

/// Converts the visible ARGB rows into a host color image of the same size.
fn convert_frame(info: FrameInfo, raw: &[u32], image: &mut ColorImage) {
    let rows = raw.chunks_exact(info.row_stride);
    for (source, destination) in rows.zip(image.pixels_mut().chunks_exact_mut(info.width)) {
        for (pixel, output) in source[..info.width].iter().zip(destination) {
            let [alpha, red, green, blue] = pixel.to_be_bytes();
            *output = Color32::from_rgba_unmultiplied(red, green, blue, alpha);
        }
    }
}
