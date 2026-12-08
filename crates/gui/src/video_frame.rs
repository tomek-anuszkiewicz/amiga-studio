//! Video image data retained between presentations.

use crate::host_commands::HostStatus;
use crate::host_video::FrameInfo;
use egui::Color32;
use serde::{Deserialize, Serialize};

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

/// Converts the visible ARGB rows into a host color image.
pub fn convert_frame(info: FrameInfo, raw: &[u32]) -> egui::ColorImage {
    let size = [info.width, info.height];
    let mut pixels = Vec::with_capacity(info.width * info.height);
    for row in raw.chunks_exact(info.row_stride).take(info.height) {
        pixels.extend(row[..info.width].iter().map(|pixel| {
            let [alpha, red, green, blue] = pixel.to_be_bytes();
            Color32::from_rgba_unmultiplied(red, green, blue, alpha)
        }));
    }
    egui::ColorImage::new(size, pixels)
}
