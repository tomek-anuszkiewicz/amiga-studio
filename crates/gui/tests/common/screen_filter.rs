use crate::{common, video_frame};
use common::TestContext as _;
use egui::{Color32, Context, ImageData, RawInput, TextureOptions};
use gui::host_video;

pub fn check_filter_changes(
    mut present: impl FnMut(&Context, &video_frame::VideoFrame, video_frame::ScreenScale),
) {
    let ctx = Context::default();
    let mut session = debugger::DebuggerSession::new();
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    let frame = &session.machine.denise.frame_builder;
    let info = host_video::FrameInfo {
        width: frame.width as usize,
        height: frame.height as usize,
        row_stride: frame.row_stride(),
        field_number: frame.frame_number,
        publication: 1,
        cck: session.machine.cck,
        generation: 1,
        interlaced: frame.interlaced,
        field_odd: frame.field_odd,
        complete: false,
    };
    let frame = video_frame::VideoFrame {
        info,
        image: video_frame::convert_frame(info, &frame.frame_buffer()).into(),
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
    let field = session.machine.denise.frame_builder.frame_number;
    session.machine.step_cycles(40);
    assert_eq!(session.machine.denise.frame_builder.frame_number, field);
    let cck = session.machine.cck;
    session.machine.denise.frame_builder.frame_buffer_mut()[0] = 0xffff0000;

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
        assert_eq!(session.machine.cck, cck);
        assert_eq!(
            session.machine.denise.frame_builder.frame_buffer()[0],
            0xffff0000
        );
    }
}
