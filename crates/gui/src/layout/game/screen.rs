//! Game framebuffer texture, monitor geometry and mouse capture.

use crate::host_video::FrameInfo;
use crate::video_frame::{ScreenScale, VideoFrame};
use egui::{load::SizedTexture, pos2, Color32, Rect, Stroke};

/// Host texture refreshed after a completed field or paused debugger step.
#[derive(Default)]
pub(crate) struct GameTexture {
    texture: Option<egui::TextureHandle>,
    frame: Option<FrameInfo>,
    options: egui::TextureOptions,
    first_pixel: Color32,
    #[cfg(not(target_arch = "wasm32"))]
    displayed: Option<egui::ImageData>,
}

impl std::fmt::Debug for GameTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("GameTexture").field(&self.image()).finish()
    }
}

impl GameTexture {
    pub(super) fn set_scale(&mut self, scale: ScreenScale) {
        let options = if scale == ScreenScale::Fit {
            egui::TextureOptions::LINEAR
        } else {
            egui::TextureOptions::NEAREST
        };
        if self.options != options {
            self.options = options;
            if let Some(texture) = &mut self.texture {
                // egui carries sampler options in image updates. Re-send one
                // unchanged texel so a filter switch cannot expose an unfinished field.
                texture.set_partial(
                    [0, 0],
                    egui::ColorImage::filled([1, 1], self.first_pixel),
                    options,
                );
            }
        }
    }

    pub(super) fn present(&mut self, ctx: &egui::Context, frame: &VideoFrame) {
        if self.frame == Some(frame.info) {
            return;
        }
        self.frame = Some(frame.info);
        let egui::ImageData::Color(image) = &frame.image;
        self.first_pixel = image.pixels.first().copied().unwrap_or(Color32::BLACK);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.displayed = Some(frame.image.clone());
        }
        if let Some(texture) = self.texture.as_mut() {
            texture.set(frame.image.clone(), self.options);
        } else {
            self.texture =
                Some(ctx.load_texture("Game display", frame.image.clone(), self.options));
        }
    }

    pub(super) fn image(&self) -> Option<SizedTexture> {
        self.texture.as_ref().map(SizedTexture::from_handle)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn displayed(&self) -> Option<&egui::ColorImage> {
        let egui::ImageData::Color(image) = self.displayed.as_ref()?;
        Some(image)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn clear_capture(&mut self) {
        self.displayed = None;
    }
}

fn image_size(
    scale: ScreenScale,
    source: egui::Vec2,
    available: egui::Vec2,
    pixels_per_point: f32,
) -> egui::Vec2 {
    let factor = match scale {
        ScreenScale::Fit => return source * (available.x / source.x).min(available.y / source.y),
        ScreenScale::Half => 0.5,
        ScreenScale::One => 1.0,
        ScreenScale::Two => 2.0,
        ScreenScale::Four => 4.0,
    };
    source * (factor / pixels_per_point)
}

pub(super) fn render_screen(
    ui: &mut egui::Ui,
    texture: Option<SizedTexture>,
    scale: ScreenScale,
) -> bool {
    let available = ui.available_size();
    if available.x < 50.0 || available.y < 50.0 {
        return false;
    }

    let pixels_per_point = ui.ctx().pixels_per_point();
    let image_size = texture.map_or(available, |image| {
        image_size(scale, image.size, available, pixels_per_point)
    });

    let (response, painter) = ui.allocate_painter(available, egui::Sense::hover());
    let painter = painter.with_clip_rect(response.rect.intersect(ui.clip_rect()));
    painter.rect_filled(response.rect, 0.0, ui.visuals().panel_fill);
    let mut origin = response.rect.center() - image_size * 0.5;
    if scale != ScreenScale::Fit {
        origin = (origin * pixels_per_point).round() / pixels_per_point;
    }
    let screen_rect = Rect::from_min_size(origin, image_size);
    let input = ui.interact(
        screen_rect
            .intersect(response.rect)
            .intersect(ui.clip_rect()),
        egui::Id::unique("game-screen-input"),
        egui::Sense::click() - egui::Sense::focusable_noninteractive(),
    );
    let capture_requested = input.clicked_by(egui::PointerButton::Primary);
    input.on_hover_text(
        "Click to capture the mouse. The keyboard works while the running session is active.",
    );

    // Outer CRT Bezel
    let bezel_rect = screen_rect.expand(6.0);
    painter.rect_filled(bezel_rect, 10.0, Color32::from_rgb(15, 16, 20));
    painter.rect_stroke(
        bezel_rect,
        10.0,
        Stroke::new(2.0_f32, Color32::from_rgb(45, 48, 60)),
        egui::StrokeKind::Outside,
    );

    // Inner Phosphor Screen
    painter.rect_filled(screen_rect, 6.0, Color32::from_rgb(8, 10, 14));
    painter.rect_stroke(
        screen_rect,
        6.0,
        Stroke::new(1.0_f32, Color32::from_rgb(25, 30, 42)),
        egui::StrokeKind::Inside,
    );

    if let Some(texture) = texture {
        painter.image(
            texture.id,
            screen_rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    capture_requested
}
