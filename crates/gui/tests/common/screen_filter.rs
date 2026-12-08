use crate::{common, video_frame};
use common::TestContext as _;
use egui::{Color32, Context, ImageData, RawInput, TextureOptions};
use exchange::host_commands::{HostCommand, StudioCommand};

pub fn check_filter_changes(
    mut present: impl FnMut(&Context, &video_frame::VideoFrame, video_frame::ScreenScale),
) {
    let ctx = Context::default();
    let mut app = common::app_with_program(&[0x60, 0xfe]);
    common::settle(&mut app, &ctx);
    let info = app.host.presented.unwrap();
    let original = common::snapshot(&mut app);
    let mut raw = original.picture().pixels.into_owned();
    let frame = video_frame::VideoFrame {
        info,
        image: video_frame::convert_frame(info, &raw).into(),
    };
    let published = ctx.run_test_ui(RawInput::default(), |ui| {
        present(ui.ctx(), &frame, video_frame::ScreenScale::Fit);
    });
    let (id, delta) = common::texture_updates(&published.textures_delta)
        .find(|(_, delta)| delta.image.width() == 720)
        .unwrap();
    let ImageData::Color(image) = &delta.image;
    assert_eq!(image.resolution(), [720, 568]);
    let published_first_pixel = image.pixels()[0];
    for _ in 0..40 {
        app.host.queue(HostCommand::Studio(StudioCommand::StepCck));
    }
    common::settle(&mut app, &ctx);
    assert_eq!(app.host.status.field_number, info.field_number);
    let cck = common::snapshot(&mut app).cck();
    assert_eq!(cck, info.cck + 40);
    raw[0] = 0xffff0000;

    for (scale, expected) in [
        (video_frame::ScreenScale::Two, TextureOptions::NEAREST),
        (video_frame::ScreenScale::Fit, TextureOptions::LINEAR),
    ] {
        let output = ctx.run_test_ui(RawInput::default(), |ui| present(ui.ctx(), &frame, scale));
        let updates: Vec<_> = common::texture_updates(&output.textures_delta)
            .filter(|(texture, _)| *texture == id)
            .collect();
        assert_eq!(updates.len(), 1);
        let delta = &updates[0].1;
        assert_eq!(delta.options, expected);
        assert_eq!(delta.pos, Some([0, 0]));
        assert_eq!(delta.image.resolution(), [1, 1]);
        let ImageData::Color(image) = &delta.image;
        assert_eq!(image.pixels(), [published_first_pixel]);
        assert_ne!(image.pixels()[0], Color32::RED);
        assert_eq!(common::snapshot(&mut app).cck(), cck);
        assert_eq!(raw[0], 0xffff0000);
    }
}
