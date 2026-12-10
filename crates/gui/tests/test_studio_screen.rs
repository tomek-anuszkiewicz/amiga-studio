#![allow(clippy::unwrap_used)]

mod common;
use exchange::{commands as host_commands, video};

#[path = "common/screen_filter.rs"]
mod screen_filter;
#[path = "../src/video_frame.rs"]
#[allow(dead_code)]
mod video_frame;
use screen_filter::check_filter_changes;

#[test]
fn studio_filter_changes_keep_the_published_image_until_the_next_field() {
    #[path = "../src/layout/studio/screen.rs"]
    #[allow(dead_code)]
    mod screen;

    let mut texture = screen::StudioTexture::default();
    check_filter_changes(|ctx, frame, scale| {
        texture.set_scale(scale);
        texture.present(ctx, frame);
    });
}
