use egui::{Color32, ImageData};
use exchange::{commands as host_commands, video};

#[path = "../src/video_frame.rs"]
#[allow(dead_code)]
mod video_frame;

fn frame_info(width: usize, height: usize, row_stride: usize) -> video::FrameInfo {
    video::FrameInfo {
        width,
        height,
        row_stride,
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
    }
}

#[test]
fn conversion_respects_visible_rows_and_argb_alpha() {
    let info = frame_info(3, 2, 5);
    let raw = [
        0xff123456, 0x80102030, 0x00112233, 0xff00ff00, 0xff00ff00, 0xffabcdef, 0xffffffff,
        0xff000000, 0xffff0000, 0xffff0000,
    ];
    let mut images = video_frame::VideoImages::default();
    let frame = images.convert(info, &raw);
    let ImageData::Color(image) = &frame.image;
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

#[test]
fn conversion_reuses_the_released_image_and_preserves_retained_pixels() {
    let info = frame_info(2, 1, 2);
    let mut images = video_frame::VideoImages::default();
    let first = images.convert(info, &[0xffff0000, 0xff00ff00]);
    let second = images.convert(info, &[0xff0000ff, 0xffffffff]);
    let third = images.convert(info, &[0xff000000, 0xffabcdef]);
    let ImageData::Color(first_image) = &first.image;
    let ImageData::Color(second_image) = &second.image;
    let ImageData::Color(third_image) = &third.image;

    let addresses = [
        first_image.as_ref(),
        second_image.as_ref(),
        third_image.as_ref(),
    ]
    .map(|image| (std::ptr::from_ref(image), image.pixels().as_ptr()));
    for (index, (owner, pixels)) in addresses.iter().enumerate() {
        for (other_owner, other_pixels) in &addresses[..index] {
            assert_ne!(owner, other_owner);
            assert_ne!(pixels, other_pixels);
        }
    }

    drop(third);
    let replacement = images.convert(info, &[0xff123456, 0xff654321]);
    let ImageData::Color(replacement_image) = &replacement.image;
    let (released_owner, released_pixels) = addresses[2];
    assert_eq!(
        std::ptr::from_ref(replacement_image.as_ref()),
        released_owner
    );
    assert_eq!(replacement_image.pixels().as_ptr(), released_pixels);
    assert_eq!(
        replacement_image.pixels(),
        [
            Color32::from_rgb(0x12, 0x34, 0x56),
            Color32::from_rgb(0x65, 0x43, 0x21)
        ]
    );
    assert_eq!(
        first_image.pixels(),
        [Color32::from_rgb(0xff, 0, 0), Color32::from_rgb(0, 0xff, 0)]
    );
    assert_eq!(
        second_image.pixels(),
        [
            Color32::from_rgb(0, 0, 0xff),
            Color32::from_rgb(0xff, 0xff, 0xff)
        ]
    );
}

#[test]
fn conversion_panics_while_all_three_images_have_readers() {
    let info = frame_info(2, 1, 2);
    let raw = [0xff123456, 0xffabcdef];
    let mut images = video_frame::VideoImages::default();
    let _readers = [
        images.convert(info, &raw),
        images.convert(info, &raw),
        images.convert(info, &raw),
    ];

    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| images.convert(info, &raw)));
    let payload = result.unwrap_err();
    assert_eq!(
        payload.downcast_ref::<String>().unwrap(),
        "All GUI picture buffers still have readers"
    );
}
