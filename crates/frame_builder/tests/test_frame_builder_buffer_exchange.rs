use frame_builder::{
    allocate_exchange_buffer, FrameBuilder, MAX_FRAME_HEIGHT, MAX_FRAME_WIDTH, OPAQUE_BLACK,
};
use std::sync::Arc;

#[test]
fn exchange_moves_the_allocation_and_preserves_progressive_partial_output() {
    let mut frame = FrameBuilder::new();
    frame.write_pixel_pair(0, 0, [0xff12_3456, 0xff65_4321]);
    frame.write_pixel_pair(2, 2, [0xffab_cdef, 0xfffe_dcba]);
    frame.finish_field(2);
    frame.frame_buffer_mut()[MAX_FRAME_WIDTH - 1] = 0xff11_2233;
    let original = frame.clone();
    let published_address = frame.frame_buffer().as_ptr();
    let mut published =
        allocate_exchange_buffer(vec![OPAQUE_BLACK; MAX_FRAME_WIDTH * MAX_FRAME_HEIGHT]);
    let next_address = published.as_ptr();

    assert!(frame.exchange_buffer(&mut published, false));

    assert_eq!(published.as_ptr(), published_address);
    assert_eq!(frame.frame_buffer().as_ptr(), published_address);
    assert_eq!(frame.frame_buffer_mut().as_ptr(), next_address);
    assert_eq!(frame, original);
    assert_eq!(published.len(), MAX_FRAME_WIDTH * MAX_FRAME_HEIGHT);
    assert_eq!(published[MAX_FRAME_WIDTH - 1], 0xff11_2233);

    frame.write_pixel_pair(0, 0, [0xff00_ff00, 0xff00_00ff]);
    assert_eq!(published[0], 0xff12_3456);
    assert_eq!(published[MAX_FRAME_WIDTH], 0xff12_3456);
    assert_eq!(frame.get_pixel(0, 0), 0xff00_ff00);
    assert_eq!(frame.get_pixel(0, 1), 0xff00_ff00);
    assert_eq!(frame.get_pixel(2, 2), 0xffab_cdef);
    assert_eq!(frame.get_pixel(2, 3), 0xffab_cdef);
}

#[test]
fn alternating_exchange_keeps_the_latest_opposite_interlaced_field() {
    let mut frame = FrameBuilder::new();
    let mut published =
        allocate_exchange_buffer(vec![OPAQUE_BLACK; MAX_FRAME_WIDTH * MAX_FRAME_HEIGHT]);
    frame.set_field_mode(true, false);
    frame.write_pixel_pair(0, 0, [0xffff_0000; 2]);
    frame.write_pixel_pair(0, 2, [0xff88_0000; 2]);
    frame.finish_field(2);
    assert!(frame.exchange_buffer(&mut published, false));
    assert_eq!(published[0], 0xffff_0000);
    assert_eq!(published[MAX_FRAME_WIDTH], OPAQUE_BLACK);

    frame.set_field_mode(true, true);
    frame.write_pixel_pair(0, 1, [0xff00_ff00; 2]);
    frame.write_pixel_pair(0, 3, [0xff00_8800; 2]);
    frame.finish_field(2);
    frame.resolve_pixels();
    assert!(frame.exchange_buffer(&mut published, false));
    assert_eq!(published[0], 0xffff_0000);
    assert_eq!(published[MAX_FRAME_WIDTH], 0xff00_ff00);
    assert_eq!(published[MAX_FRAME_WIDTH * 2], 0xff88_0000);
    assert_eq!(published[MAX_FRAME_WIDTH * 3], 0xff00_8800);

    frame.set_field_mode(true, false);
    frame.write_pixel_pair(0, 0, [0xff00_00ff; 2]);
    assert_eq!(frame.get_pixel(0, 0), 0xff00_00ff);
    assert_eq!(frame.get_pixel(0, 1), 0xff00_ff00);
    assert_eq!(frame.get_pixel(0, 2), 0xff88_0000);
    assert_eq!(frame.get_pixel(0, 3), 0xff00_8800);
    assert_eq!(published[0], 0xffff_0000);

    let mut restored = frame.clone();
    restored.write_pixel_pair(0, 2, [0xff00_0088; 2]);
    frame.write_pixel_pair(0, 2, [0xff00_0088; 2]);
    restored.finish_field(2);
    frame.finish_field(2);
    assert_eq!(frame, restored);
    assert_eq!(frame.frame_number, 3);
}

#[test]
fn exchange_rejects_wrong_storage_size_without_mutation() {
    let mut frame = FrameBuilder::new();
    frame.write_pixel_pair(0, 0, [0xff12_3456; 2]);
    let original = frame.clone();
    let original_address = frame.frame_buffer().as_ptr();

    for length in [
        0,
        MAX_FRAME_WIDTH * MAX_FRAME_HEIGHT - 1,
        MAX_FRAME_WIDTH * MAX_FRAME_HEIGHT + 1,
    ] {
        let mut replacement = Arc::new(vec![0xffab_cdef; length].into_boxed_slice());
        let address = replacement.as_ptr();
        assert!(!frame.exchange_buffer(&mut replacement, false));
        assert_eq!(replacement.as_ptr(), address);
        assert!(replacement.iter().all(|&pixel| pixel == 0xffab_cdef));
        assert_eq!(frame, original);
        assert_eq!(frame.frame_buffer().as_ptr(), original_address);
    }
}

#[test]
fn four_interlaced_fields_keep_edges_black_tails_and_both_starting_parities() {
    for standard in [config::VideoStandard::Pal, config::VideoStandard::Ntsc] {
        for first_odd in [false, true] {
            let mut frame = FrameBuilder::new();
            frame.set_video_standard(standard);
            let height = frame.height as usize;
            let mut spares = [0xffde_ad00, 0xffbe_ef00].map(|color| {
                Arc::new(vec![color; MAX_FRAME_WIDTH * MAX_FRAME_HEIGHT].into_boxed_slice())
            });
            let mut addresses = std::collections::BTreeSet::new();
            for field in 0..6 {
                let odd = first_odd ^ (field % 2 != 0);
                frame.set_field_mode(true, odd);
                frame.begin_field();
                let color = 0xff00_1000 + field as u32;
                let row = usize::from(odd);
                // The edge moves two samples between adjacent fields.
                let x = field % 2 * 2;
                frame.write_pixel_pair(x, row, [color; 2]);
                frame.clear_row_tail(row, x + 2);
                frame.write_pixel_pair(718, row + 2, [color; 2]);
                frame.finish_field(2);
                frame.set_field_mode(true, !odd);
                assert_eq!(frame.completed_field.map(|done| done.odd), Some(odd));
                assert_eq!(frame.field_odd, !odd);
                if field % 2 == 1 {
                    frame.resolve_pixels();
                    let spare = &mut spares[field / 2 % 2];
                    assert!(frame.exchange_buffer(spare, false));
                    addresses.insert(spare.as_ptr());
                    for (painted, last, edge) in [(first_odd, color - 1, 0), (!first_odd, color, 2)]
                    {
                        let row = usize::from(painted);
                        assert_eq!(spare[row * 720 + edge], last);
                        assert_eq!(spare[row * 720 + edge + 2], OPAQUE_BLACK);
                        assert_eq!(spare[(row + 2) * 720 + 719], last);
                        assert_eq!(spare[(height - 2 + row) * 720 + 719], OPAQUE_BLACK);
                    }
                }
            }
            assert_eq!(addresses.len(), 3, "writer and both spares must rotate");
        }
    }
}
