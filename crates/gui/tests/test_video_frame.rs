use egui::Color32;
use exchange::{commands as host_commands, video};

#[path = "../src/video_frame.rs"]
#[allow(dead_code)]
mod video_frame;

#[test]
fn conversion_respects_visible_rows_and_argb_alpha() {
    let info = video::FrameInfo {
        width: 3,
        height: 2,
        row_stride: 5,
        field_number: 0,
        publication: 1,
        cck: 0,
        generation: 1,
        #[cfg(not(target_arch = "wasm32"))]
        view_epoch: 0,
        request_id: None,
        interlaced: false,
        field_odd: false,
        complete: true,
    };
    let raw = [
        0xff123456, 0x80102030, 0x00112233, 0xff00ff00, 0xff00ff00, 0xffabcdef, 0xffffffff,
        0xff000000, 0xffff0000, 0xffff0000,
    ];
    let image = video_frame::convert_frame(info, &raw);
    assert_eq!(image.resolution(), [3, 2]);
    assert_eq!(
        image.pixels(),
        [
            Color32::from_rgb(0x12, 0x34, 0x56),
            Color32::from_rgba_unmultiplied(0x10, 0x20, 0x30, 0x80),
            Color32::TRANSPARENT,
            Color32::from_rgb(0xab, 0xcd, 0xef),
            Color32::WHITE,
            Color32::BLACK,
        ]
    );
}
