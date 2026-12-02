//! Cached artwork and snapshot previews for the native player.

pub(super) fn preview(
    ui: &mut egui::Ui,
    id: impl egui::AsIdSalt,
    bytes: &[u8],
    width: f32,
) -> bool {
    draw_image_preview(ui, id, egui::util::hash(bytes), width, || {
        crate::library_edit::decode_artwork(bytes)
            .ok()
            .map(std::borrow::Cow::Owned)
    })
}

pub(super) fn draw_image_preview<'a>(
    ui: &mut egui::Ui,
    id: impl egui::AsIdSalt,
    revision: u64,
    width: f32,
    image: impl FnOnce() -> Option<std::borrow::Cow<'a, image::RgbaImage>>,
) -> bool {
    type Preview = (u64, Option<egui::TextureHandle>);
    let id = ui.scope_id().with(id);
    let cached = ui.data(|data| data.get_temp::<Preview>(id));
    let texture = if let Some((_, texture)) = cached.filter(|(current, _)| *current == revision) {
        texture
    } else {
        let texture = image().map(|image| {
            let max_edge =
                u32::try_from(ui.input(|input| input.max_texture_side)).unwrap_or(u32::MAX);
            let image = if image.width().max(image.height()) > max_edge {
                std::borrow::Cow::Owned(
                    image::DynamicImage::ImageRgba8(image.into_owned())
                        .thumbnail(max_edge, max_edge)
                        .into_rgba8(),
                )
            } else {
                image
            };
            let size = [image.width() as usize, image.height() as usize];
            ui.ctx().load_texture(
                format!("{id:?}"),
                egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                egui::TextureOptions::LINEAR,
            )
        });
        ui.data_mut(|data| data.insert_temp(id, (revision, texture.clone())));
        texture
    };
    let Some(texture) = texture else {
        return false;
    };
    ui.add(egui::Image::new(&texture).max_size(egui::vec2(ui.available_width().min(width), width)));
    true
}
