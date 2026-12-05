#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
use common::TestContext as _;
use gui::{host_commands, host_video};
#[path = "../src/video_frame.rs"]
#[allow(dead_code)]
mod video_frame;
use egui::{pos2, vec2, Color32, Context, ImageData, RawInput, Rect, TextureOptions, ViewportId};
use egui_kittest::{
    kittest::{by, Queryable},
    Harness,
};
use gui::{EmulatorApp, ScreenScale, ViewMode};

fn appearance(app: &mut EmulatorApp, view: ViewMode) -> &mut gui::ViewAppearance {
    match view {
        ViewMode::ScreenOnly => &mut app.game_appearance,
        ViewMode::Developer => &mut app.studio.appearance,
    }
}

#[test]
fn conversion_respects_visible_rows_and_argb_alpha() {
    let info = host_video::FrameInfo {
        width: 3,
        height: 2,
        row_stride: 5,
        field_number: 0,
        publication: 1,
        cck: 0,
        generation: 1,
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

fn render(
    app: &mut EmulatorApp,
    ctx: &Context,
    view: ViewMode,
    width: f32,
    dpi: f32,
) -> common::FrameOutput {
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 900.0))),
        time: Some(0.0),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(dpi);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut combined = common::FrameOutput::default();
    loop {
        combined.append(ctx.run_test_ui(input.clone(), |ui| app.update_ui(ui)));
        if app.host.status.view == view
            && app.host.is_idle()
            && app.host.presented.is_some()
            && (view != ViewMode::Developer || app.host.data.is_some())
        {
            return combined;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Screen was not ready in {view:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn fixed_scales_preserve_physical_pixels_and_clip_in_every_layout() {
    for (view, width) in [
        (ViewMode::ScreenOnly, 1280.0),
        (ViewMode::Developer, 1024.0),
        (ViewMode::Developer, 1280.0),
        (ViewMode::Developer, 1920.0),
    ] {
        for (dpi, zoom) in [(1.0, 1.0), (1.5, 1.25)] {
            let ctx = Context::default();
            let mut app = EmulatorApp::default();
            app.set_view_mode(view);
            let initial = render(&mut app, &ctx, view, width, dpi);
            let info = app.host.presented.unwrap();
            // The handoff can upload images for both views. Follow the texture
            // drawn in the acknowledged view's frame.
            let (id, initial_upload) = common::texture_updates(&initial.textures_delta)
                .find(|(id, delta)| {
                    delta.pos.is_none()
                        && delta.image.resolution() == [info.width, info.height]
                        && initial.shapes.iter().any(|shape| {
                            matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == **id)
                        })
                })
                .expect("No uploaded texture for the active screen");
            let mut options = initial_upload.options;
            let sampler_update = |output: &common::FrameOutput| {
                Some(output.textures_delta.set.get(id)?.last()?.options)
            };
            ctx.set_zoom_factor(zoom);
            let source_size = vec2(info.width as f32, info.height as f32);
            for (scale, factor) in [
                (ScreenScale::Half, 0.5),
                (ScreenScale::One, 1.0),
                (ScreenScale::Two, 2.0),
                (ScreenScale::Four, 4.0),
            ] {
                appearance(&mut app, view).screen_scale = scale;
                let mut output = render(&mut app, &ctx, view, width, dpi);
                output.append(render(&mut app, &ctx, view, width, dpi));
                options = sampler_update(&output).unwrap_or(options);
                assert_eq!(options, TextureOptions::NEAREST);
                let (shape, bounds) = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Mesh(mesh) if mesh.texture_id == *id => {
                            Some((shape, mesh.calc_bounds()))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("No screen mesh: {view:?}, width={width}, dpi={dpi}, zoom={zoom}, scale={scale:?}"));
                let pixels_per_point = ctx.pixels_per_point();
                assert!((pixels_per_point - dpi * zoom).abs() < 0.001);
                assert!((bounds.width() * pixels_per_point - source_size.x * factor).abs() < 0.002);
                assert!(
                    (bounds.height() * pixels_per_point - source_size.y * factor).abs() < 0.002
                );
                for value in [
                    bounds.min.x * pixels_per_point,
                    bounds.min.y * pixels_per_point,
                ] {
                    assert!((value - value.round()).abs() < 0.002);
                }
                let center_error = (bounds.center() - shape.clip_rect.center()) * pixels_per_point;
                assert!(center_error.x.abs() <= 0.501 && center_error.y.abs() <= 0.501);
                if scale == ScreenScale::Four {
                    assert!(bounds.width() > shape.clip_rect.width());
                    assert!(bounds.height() > shape.clip_rect.height());
                }
                assert_eq!(app.host.status.cck, 0);
            }
            appearance(&mut app, view).screen_scale = ScreenScale::Fit;
            let output = render(&mut app, &ctx, view, width, dpi);
            assert_eq!(
                sampler_update(&output).unwrap_or(options),
                TextureOptions::LINEAR
            );
            let (shape, bounds) = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == *id => {
                        Some((shape, mesh.calc_bounds()))
                    }
                    _ => None,
                })
                .unwrap();
            assert!(shape.clip_rect.expand(0.001).contains_rect(bounds));
            assert!(
                (bounds.width() / bounds.height() - source_size.x / source_size.y).abs() < 0.001
            );
            assert!(
                (bounds.width() - shape.clip_rect.width()).abs() < 0.001
                    || (bounds.height() - shape.clip_rect.height()).abs() < 0.001
            );
        }
    }
}

#[test]
fn selector_changes_image_scale_without_changing_machine_or_interface_zoom() {
    for view in [ViewMode::ScreenOnly, ViewMode::Developer] {
        let mut app = EmulatorApp::default();
        app.set_view_mode(view);
        let mut harness = Harness::builder()
            .with_size(vec2(1280.0, 900.0))
            .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
        common::settle_harness(&mut harness);
        for (label, expected) in [
            ("0.5x", ScreenScale::Half),
            ("2x", ScreenScale::Two),
            ("4x", ScreenScale::Four),
            ("Fit (smooth)", ScreenScale::Fit),
        ] {
            harness
                .query_all(
                    by().role(egui::accesskit::Role::ComboBox)
                        .label("Image scale"),
                )
                .next()
                .unwrap()
                .click_accesskit();
            common::settle_harness(&mut harness);
            harness.get_by_label(label).click_accesskit();
            common::settle_harness(&mut harness);
            assert!(!egui::Popup::is_any_open(&harness.ctx));
            assert_eq!(appearance(harness.state_mut(), view).screen_scale, expected);
            assert_eq!(harness.state().host.status.cck, 0);
            assert_eq!(harness.ctx.zoom_factor(), 1.0);
        }
    }
}

#[test]
fn game_filter_changes_keep_the_published_image_until_the_next_field() {
    #[path = "../src/layout/game/screen.rs"]
    #[allow(dead_code)]
    mod screen;

    let mut texture = screen::GameTexture::default();
    check_filter_changes(|ctx, frame, scale| {
        texture.set_scale(scale);
        texture.present(ctx, frame);
    });
}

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

fn check_filter_changes(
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

#[test]
fn switches_replay_the_current_image_only_into_the_incoming_texture() {
    use gui::host_commands::{HostCommand, StudioCommand};

    let ctx = Context::default();
    let mut session = Box::new(debugger::DebuggerSession::new());
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    let initial = Color32::from_rgb(0x19, 0x46, 0xa1);
    session
        .machine
        .denise
        .frame_builder
        .frame_buffer_mut()
        .fill(0xff1946a1);
    let mut app = EmulatorApp::with_session(session);
    app.set_view_mode(ViewMode::ScreenOnly);
    let output = common::wait(&mut app, &ctx, |app| {
        app.host.status.view == ViewMode::ScreenOnly && app.host.presented.is_some()
    });
    let initial_info = app.host.presented.unwrap();
    let size = [initial_info.width, initial_info.height];
    let mut game = common::ScreenCapture::new(size);
    game.apply(&output);
    let game_id = game.id.unwrap();
    assert!(game.pixels.iter().all(|pixel| *pixel == initial));

    // The new Studio texture receives the same paused picture at the same CCK.
    app.set_view_mode(ViewMode::Developer);
    let output = common::wait(&mut app, &ctx, |app| {
        app.host.status.view == ViewMode::Developer && app.host.data.is_some()
    });
    assert!(!app.host.status.running);
    assert_eq!(app.host.status.cck, initial_info.cck);
    assert!(no_texture_updates(&output, game_id));
    let mut studio = common::ScreenCapture::new(size);
    studio.apply(&output);
    let studio_id = studio.id.unwrap();
    assert_ne!(studio_id, game_id);
    assert_eq!(studio.pixels, game.pixels);

    // Step a complete field in Studio, then return to the paused machine in Game.
    app.host
        .queue(HostCommand::Studio(StudioCommand::StepField));
    let output = common::wait(&mut app, &ctx, |app| {
        app.host.presented.is_some_and(|info| {
            !app.host.status.running
                && info.cck > initial_info.cck
                && info.cck == app.host.status.cck
        })
    });
    let studio_info = app.host.presented.unwrap();
    assert!(no_texture_updates(&output, game_id));
    studio.apply(&output);
    assert_eq!(studio.id, Some(studio_id));
    assert_ne!(studio.pixels, game.pixels);

    app.set_view_mode(ViewMode::ScreenOnly);
    let output = common::wait(&mut app, &ctx, |app| {
        app.host.status.view == ViewMode::ScreenOnly
    });
    assert!(!app.host.status.running);
    assert_eq!(app.host.presented, Some(studio_info));
    assert!(no_texture_updates(&output, studio_id));
    game.apply(&output);
    assert_eq!(game.id, Some(game_id));
    assert_eq!(game.pixels, studio.pixels);

    // Running Game finishes its current field when it enters Studio. The new
    // stopped publication only updates Studio, including on an already allocated texture.
    app.host.queue(HostCommand::Run);
    let running = common::wait(&mut app, &ctx, |app| {
        app.host.status.running
            && app
                .host
                .presented
                .is_some_and(|info| info.publication > studio_info.publication)
    });
    assert!(no_texture_updates(&running, studio_id));
    game.apply(&running);
    let running_game = app.host.presented.unwrap();
    app.set_view_mode(ViewMode::Developer);
    let stopped = common::wait(&mut app, &ctx, |app| {
        app.host.status.view == ViewMode::Developer
            && !app.host.status.running
            && app.host.presented.is_some_and(|info| {
                info.publication > running_game.publication && info.cck == app.host.status.cck
            })
    });
    studio.apply(&stopped);
    assert_eq!(studio.id, Some(studio_id));
    let stopped_studio = app.host.presented.unwrap();
    assert_eq!(stopped_studio.generation, initial_info.generation);

    // Studio pauses before handing the machine back. Game receives the stopped
    // publication after acknowledgement.
    app.host.queue(HostCommand::Run);
    let running = common::wait(&mut app, &ctx, |app| {
        app.host.status.running
            && app
                .host
                .presented
                .is_some_and(|info| info.publication > stopped_studio.publication)
    });
    assert!(no_texture_updates(&running, game_id));
    let running_studio = app.host.presented.unwrap();
    app.set_view_mode(ViewMode::ScreenOnly);
    let output = common::wait(&mut app, &ctx, |app| {
        app.host.status.view == ViewMode::ScreenOnly
            && !app.host.status.running
            && app.host.presented.is_some_and(|info| {
                info.publication > running_studio.publication && info.cck == app.host.status.cck
            })
    });
    assert!(!app.host.status.running);
    assert_eq!(app.host.status.generation, initial_info.generation);
    assert!(no_texture_updates(&output, studio_id));
    game.apply(&output);
    assert_eq!(game.id, Some(game_id));
}

fn no_texture_updates(output: &egui::FullOutput, id: egui::TextureId) -> bool {
    common::texture_updates(&output.textures_delta).all(|(updated, _)| *updated != id)
}
