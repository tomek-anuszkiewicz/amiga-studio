#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
use common::TestContext as _;
use egui::{pos2, vec2, Color32, Context, RawInput, Rect, TextureOptions, ViewportId};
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
            let id = *id;
            drop(initial);
            let sampler_update = |output: &common::FrameOutput| {
                Some(output.textures_delta.set.get(&id)?.last()?.options)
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
                        egui::Shape::Mesh(mesh) if mesh.texture_id == id => {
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
                    egui::Shape::Mesh(mesh) if mesh.texture_id == id => {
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
fn switches_replay_the_current_image_only_into_the_incoming_texture() {
    use exchange::commands::{HostCommand, StudioCommand};
    use exchange::test_support::NativeFixture;

    let ctx = Context::default();
    let initial = Color32::from_rgb(0x19, 0x46, 0xa1);
    let mut app = common::app_with_fixture(
        NativeFixture::default()
            .program(0x1000, &[0x60, 0xfe])
            .picture_color(0xff1946a1),
    );
    app.set_view_mode(ViewMode::ScreenOnly);
    let output = common::wait(&mut app, &ctx, |app| {
        app.host.status.view == ViewMode::ScreenOnly && app.host.presented.is_some()
    });
    let initial_info = app.host.presented.unwrap();
    let size = [initial_info.width, initial_info.height];
    let (game_id, game_pixels) = drawn_screen_upload(&output, size);
    assert!(game_pixels.iter().all(|pixel| *pixel == initial));
    drop(output);

    // The new Studio texture receives the same paused picture at the same CCK.
    app.set_view_mode(ViewMode::Developer);
    let output = common::wait(&mut app, &ctx, |app| {
        app.host.status.view == ViewMode::Developer && app.host.data.is_some()
    });
    assert!(!app.host.status.running);
    assert_eq!(app.host.status.cck, initial_info.cck);
    assert!(no_texture_updates(&output, game_id));
    let (studio_id, studio_pixels) = drawn_screen_upload(&output, size);
    assert_ne!(studio_id, game_id);
    assert_eq!(studio_pixels, game_pixels);
    drop(output);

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
    let (stepped_id, stepped_pixels) = drawn_screen_upload(&output, size);
    assert_eq!(stepped_id, studio_id);
    assert_ne!(stepped_pixels, game_pixels);
    drop(output);

    app.set_view_mode(ViewMode::ScreenOnly);
    let output = common::wait(&mut app, &ctx, |app| {
        app.host.status.view == ViewMode::ScreenOnly
    });
    assert!(!app.host.status.running);
    let incoming = app.host.presented.unwrap();
    assert_eq!(incoming.cck, studio_info.cck);
    assert_eq!(incoming.generation, studio_info.generation);
    assert_eq!(incoming.view_epoch, studio_info.view_epoch + 1);
    assert!(incoming.publication > studio_info.publication);
    assert_ne!(incoming.request_id, studio_info.request_id);
    assert!(no_texture_updates(&output, studio_id));
    let (replayed_id, replayed_pixels) = drawn_screen_upload(&output, size);
    assert_eq!(replayed_id, game_id);
    assert_eq!(replayed_pixels, stepped_pixels);
    drop(output);

    // Running Game finishes its current field when it enters Studio. The new
    // stopped publication only updates Studio, including on an already allocated texture.
    app.host.queue(HostCommand::Run);
    let running = common::wait(&mut app, &ctx, |app| {
        app.host.status.running
            && app.host.presented.is_some_and(|info| {
                info.publication > incoming.publication && info.request_id.is_none()
            })
    });
    assert!(no_texture_updates(&running, studio_id));
    assert_eq!(drawn_screen_upload(&running, size).0, game_id);
    drop(running);
    let running_game = app.host.presented.unwrap();
    let stopped = switch_running_view(
        &mut app,
        &ctx,
        ViewMode::Developer,
        game_id,
        studio_id,
        running_game.publication,
    );
    assert_eq!(drawn_screen_upload(&stopped, size).0, studio_id);
    drop(stopped);
    let stopped_studio = app.host.presented.unwrap();
    assert_eq!(stopped_studio.generation, initial_info.generation);

    // Studio pauses before handing the machine back. Game receives the stopped
    // publication after acknowledgement.
    app.host.queue(HostCommand::Run);
    let running = common::wait(&mut app, &ctx, |app| {
        app.host.status.running
            && app.host.presented.is_some_and(|info| {
                info.publication > stopped_studio.publication && info.request_id.is_none()
            })
    });
    assert!(no_texture_updates(&running, game_id));
    assert_eq!(drawn_screen_upload(&running, size).0, studio_id);
    drop(running);
    let running_studio = app.host.presented.unwrap();
    let output = switch_running_view(
        &mut app,
        &ctx,
        ViewMode::ScreenOnly,
        studio_id,
        game_id,
        running_studio.publication,
    );
    assert!(!app.host.status.running);
    assert_eq!(app.host.status.generation, initial_info.generation);
    assert_eq!(drawn_screen_upload(&output, size).0, game_id);
}

fn drawn_screen_upload(
    output: &egui::FullOutput,
    size: [usize; 2],
) -> (egui::TextureId, Vec<Color32>) {
    // Both views can upload the same image during startup. The final draw
    // identifies the texture used by the acknowledged view.
    let mut drawn_uploads = output
        .textures_delta
        .set
        .iter()
        .filter_map(|(id, updates)| {
            let is_drawn = output.shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == *id),
            );
            if !is_drawn {
                return None;
            }
            let full_image = updates
                .iter()
                .rposition(|delta| delta.pos.is_none() && delta.image.resolution() == size)?;
            Some((*id, &updates[full_image..]))
        });
    let (id, updates) = drawn_uploads
        .next()
        .expect("No screen image uploaded to the texture drawn by the active view");
    assert!(
        drawn_uploads.next().is_none(),
        "Multiple screen textures drawn"
    );
    let egui::ImageData::Color(image) = &updates[0].image;
    let mut pixels = image.pixels().to_vec();
    for update in &updates[1..] {
        let [x, y] = update
            .pos
            .expect("Expected a partial update after the full image");
        let egui::ImageData::Color(image) = &update.image;
        let [width, _] = image.resolution();
        for (row, texels) in image.pixels().chunks_exact(width).enumerate() {
            let start = (y + row) * size[0] + x;
            pixels[start..start + width].copy_from_slice(texels);
        }
    }
    (id, pixels)
}

fn switch_running_view(
    app: &mut EmulatorApp,
    ctx: &Context,
    incoming: ViewMode,
    outgoing_id: egui::TextureId,
    incoming_id: egui::TextureId,
    previous_publication: u64,
) -> common::FrameOutput {
    app.set_view_mode(incoming);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut acknowledged = common::FrameOutput::default();
    loop {
        let output = ctx.run_test_ui(
            RawInput {
                time: Some(ctx.input(|input| input.time)),
                ..RawInput::default()
            },
            |ui| app.update_ui(ui),
        );
        // While the owner finishes the current field, the outgoing view may
        // still update. Check the inactive texture on each side of the switch.
        if app.host.status.view == incoming {
            assert!(no_texture_updates(&output, outgoing_id));
            acknowledged.append(output);
            if app.host.is_idle()
                && (incoming != ViewMode::Developer || app.host.data.is_some())
                && !app.host.status.running
                && app.host.presented.is_some_and(|info| {
                    info.publication > previous_publication && info.cck == app.host.status.cck
                })
            {
                return acknowledged;
            }
        } else {
            assert!(no_texture_updates(&output, incoming_id));
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Screen was not ready after switching to {incoming:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn no_texture_updates(output: &egui::FullOutput, id: egui::TextureId) -> bool {
    common::texture_updates(&output.textures_delta).all(|(updated, _)| *updated != id)
}
