use super::{common, file_mount, indexed_sector_write, read_only, session_with_latched_motors};
use super::{HostCommand, HostValue, RestoreMedia, ADF_BYTES};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gui::host_commands::HostObservation;
use gui::{EmulatorApp, ViewMode};
use std::fs;
use std::time::{Duration, Instant};

#[test]
fn game_waits_for_the_real_adf_commit_before_opening_studio() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("recording.adf");
    let original = vec![0x11; ADF_BYTES];
    let recording = [0x93; 512];
    let mut expected = original.clone();
    expected[..recording.len()].copy_from_slice(&recording);
    fs::write(&path, &original).unwrap();
    let acknowledgement = gui::delay_native_adf_acknowledgement(&path).unwrap();

    let mut session = session_with_latched_motors([true, true, true, false]);
    let (sector, mut program) = indexed_sector_write(&recording);
    // Mark the live CPU after it has set up disk DMA.
    let idle_loop = program.len() - 2;
    program.splice(idle_loop..idle_loop, [0x7e, 0x55]); // MOVEQ #$55,D7
    session.load_binary(0x2000, &sector, false).unwrap();
    session.load_binary(0x10000, &program, true).unwrap();
    session.machine.cpu.state.set_d_long(7, 0x1234_5678);

    let mut app = EmulatorApp::with_session(session);
    app.set_view_mode(ViewMode::ScreenOnly);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut harness);
    for command in [file_mount(0, "recording", &path), read_only(0, false)] {
        common::idle_command(harness.state_mut(), command)
            .value
            .unwrap();
    }
    common::settle_harness(&mut harness);
    send_shortcut(&harness, "F6");
    common::settle_harness(&mut harness);
    let saved = harness.state().host.status;
    assert!(saved.has_quicksave);
    assert!(!saved.running);
    assert_eq!(fs::read(&path).unwrap(), original);

    harness.get_by_label("Resume").click_accesskit();
    pump_until(&mut harness, |app| {
        app.host.status.continuous_run && acknowledgement.commits() != 0
    });
    common::settle_harness(&mut harness);
    let writing = observe_machine(&mut harness);
    let generation = saved.generation;
    assert_eq!(harness.state().host.status.generation, generation);
    assert_eq!(writing.agnus.dskpt, 0x2440);
    assert_eq!(writing.cpu.d_long(7), 0x55);
    assert!(!writing.denise.frame_cursor.field_finished);
    assert_eq!(acknowledgement.commits(), 1);
    // The host has published the file. The owner still awaits the result of that write.
    assert_eq!(fs::read(&path).unwrap(), expected);

    send_shortcut(&harness, "F12");
    pump_until(&mut harness, |app| app.host.status.switch_pending);
    assert_eq!(harness.state().view_mode, ViewMode::Developer);
    send_shortcut(&harness, "F11");
    for _ in 0..3 {
        harness.step();
        let held = harness.state().host.status;
        assert_eq!(held.view, ViewMode::ScreenOnly);
        assert_eq!(held.view_epoch, saved.view_epoch);
        assert_eq!(held.generation, generation);
        assert_eq!(held.cck, writing.cck);
        assert!(held.running && held.switch_pending && held.pause_pending);
        assert!(!held.gameplay_enabled());
        assert!(held.has_quicksave);
        assert!(held.drives[0].inserted && held.drives[0].write_access);
        assert!(!held.drives[0].read_only && !held.drives[0].write_failed);
        assert!(harness.state().host.data.is_none());
    }
    assert_eq!(acknowledgement.commits(), 1);

    acknowledgement.release();
    wake_owner(&mut harness);
    common::settle_harness(&mut harness);
    let studio = harness.state().host.status;
    assert_eq!(studio.view, ViewMode::Developer);
    assert_eq!(studio.view_epoch, saved.view_epoch + 1);
    assert_eq!(studio.generation, generation);
    assert!(!studio.running && !studio.switch_pending);
    let stopped = observe_machine(&mut harness);
    assert!(stopped.cck > writing.cck);
    assert!(stopped.denise.frame_cursor.field_finished);
    assert_eq!(harness.state().host.data.as_ref().unwrap().cck, stopped.cck);

    send_shortcut(&harness, "F11");
    common::settle_harness(&mut harness);
    let stepped = observe_machine(&mut harness);
    assert_eq!(stepped.cck, stopped.cck + 1);
    assert_eq!(harness.state().host.data.as_ref().unwrap().cck, stepped.cck);
    assert!(!harness.state().host.status.running);

    send_shortcut(&harness, "F12");
    common::settle_harness(&mut harness);
    let returned = harness.state().host.status;
    assert_eq!(returned.view, ViewMode::ScreenOnly);
    assert_eq!(returned.view_epoch, saved.view_epoch + 2);
    assert_eq!(returned.generation, generation);
    assert!(!returned.running && !returned.switch_pending);
    assert!(returned.has_quicksave);
    assert_eq!(returned.drives, studio.drives);
    assert!(
        observe_machine(&mut harness) == stepped,
        "Returning to Game changed the complete paused machine state"
    );
    assert!(!stepped.floppy.drives[0].write_protected);
    let exported =
        save_state::SaveState::from_json(&common::snapshot_json(harness.state_mut())).unwrap();
    assert_eq!(
        exported.header.association.mounted[0].as_deref(),
        Some("recording")
    );
    assert_eq!(exported.header.read_only, [false, true, true, true]);
    let source = std::path::absolute(&path).unwrap();
    assert_eq!(exported.saved_drives()[0].locator, source.to_str());
    // A writable reopen checks the binding against the identity after the atomic replacement.
    common::idle_command(harness.state_mut(), read_only(0, false))
        .value
        .unwrap();
    assert_eq!(acknowledgement.commits(), 1);
    assert_eq!(fs::read(&path).unwrap(), expected);

    let quick_loaded = common::idle_command(
        harness.state_mut(),
        HostCommand::QuickLoad {
            ports: returned.ports,
            media: RestoreMedia::default(),
        },
    );
    let HostValue::PlayerRestored(association) = quick_loaded.value.unwrap() else {
        panic!("Missing restored quick-slot association");
    };
    assert_eq!(association, exported.header.association);
    assert_eq!(quick_loaded.status.generation, generation + 1);
    assert_eq!(quick_loaded.status.cck, saved.cck);
    let quick_cpu = observe_machine(&mut harness).cpu;
    assert_eq!(quick_cpu.d_long(7), 0x1234_5678);
    assert!(harness.state().file_error.is_none());
}

fn send_shortcut(harness: &Harness<'_, EmulatorApp>, key: &str) {
    let generation = harness.state().host.status.generation;
    for pressed in [true, false] {
        gui::keyboard_input::receive_key(
            &harness.ctx,
            common::keyboard::key(key, pressed),
            Some(generation),
        );
    }
}

fn observe_machine(harness: &mut Harness<'_, EmulatorApp>) -> Box<machine_loop::A500State> {
    let reply = common::idle_command(
        harness.state_mut(),
        HostCommand::Observe(HostObservation::MachineState),
    );
    let HostValue::MachineState(state) = reply.value.unwrap() else {
        panic!("Missing complete machine state");
    };
    state
}

fn pump_until(harness: &mut Harness<'_, EmulatorApp>, ready: impl Fn(&EmulatorApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        harness.step();
        if ready(harness.state()) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Owner did not reach the expected disk or view state: {:?}",
            harness.state().host.status
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn wake_owner(harness: &mut Harness<'_, EmulatorApp>) {
    // A pending write parks the native thread until a host event wakes it.
    let runtime = harness.state_mut().host.runtime.as_mut().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let read = HostCommand::Observe(HostObservation::Input { key: None });
        if runtime.submit(read).is_ok() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Could not wake the machine owner"
        );
        std::thread::yield_now();
    }
}
