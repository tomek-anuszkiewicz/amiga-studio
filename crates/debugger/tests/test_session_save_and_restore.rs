#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Unit tests for DebuggerSession save state and quicksave features

#[path = "support/binary_fixture.rs"]
mod binary_fixture;

use binary_fixture::LoadBinaryFixture;
use config::{A500Config, A500Preset, VideoStandard};
use debugger::DebuggerSession;
use save_state::disk_image::{prepare_adf, FORMATTED_DISK_BYTES};
use save_state::launch::{mount, mount_with_name};
use save_state::{MediaSources, SaveStateError, SourceImage};

#[test]
fn test_debugger_session_save_and_load() {
    let mut session = DebuggerSession::from_config(A500Config::from_preset(
        A500Preset::Bare512k,
        VideoStandard::Pal,
    ));

    // Execute 400 CCKs
    for _ in 0..400 {
        session.control().step_cck();
    }
    assert_eq!(session.studio.debugger.current_cck, 400);

    // Save state
    let saved_state = session.save_state();
    assert_eq!(saved_state.cck, 400);

    // Step further to 1000 CCKs
    for _ in 0..600 {
        session.control().step_cck();
    }
    assert_eq!(session.studio.debugger.current_cck, 1000);

    // Load state back
    session.load_state(&saved_state);

    assert_eq!(session.machine.cck, 400);
    assert_eq!(session.studio.debugger.current_cck, 400);
    assert_eq!(session.machine.cpu.state, saved_state.cpu);
    assert!(!session.machine.running);
}

#[test]
fn quicksave_replaces_the_previous_state_and_restores_the_newest_capture() {
    let mut session = DebuggerSession::from_config(A500Config::from_preset(
        A500Preset::Bare512k,
        VideoStandard::Pal,
    ));
    assert!(session.quicksave().is_none());
    assert!(session.quick_load().is_err());
    assert_eq!(session.machine.cck, 0);
    for _ in 0..250 {
        session.control().step_cck();
    }
    session.quick_save();
    let first = session.save_state();
    assert_eq!(session.quicksave(), Some(&first));
    for _ in 0..500 {
        session.control().step_cck();
    }
    session.quick_load().unwrap();
    assert_eq!(session.save_state(), first);
    assert_eq!(session.studio.debugger.current_cck, 250);

    for _ in 0..500 {
        session.control().step_cck();
    }
    session.quick_save();
    let second = session.save_state();
    assert_eq!(second.cck, 750);
    assert_ne!(first, second);
    session.control().step_cck();
    session.quick_load().unwrap();
    assert_eq!(session.save_state(), second);
    assert_eq!(session.studio.debugger.current_cck, 750);
}

#[test]
fn test_debugger_session_json_and_file() {
    let mut session = DebuggerSession::from_config(A500Config::from_preset(
        A500Preset::Bare512k,
        VideoStandard::Pal,
    ));

    for _ in 0..180 {
        session.control().step_cck();
    }

    // JSON roundtrip
    let json_str = session
        .save_state_to_json()
        .expect("Failed to serialize session to JSON");
    assert!(!json_str.is_empty());

    let mut other_session = DebuggerSession::from_config(A500Config::from_preset(
        A500Preset::Bare512k,
        VideoStandard::Pal,
    ));
    other_session
        .load_state_from_json(&json_str)
        .expect("Failed to load session from JSON");
    assert_eq!(other_session.machine.cck, 180);
    assert_eq!(other_session.studio.debugger.current_cck, 180);

    // File roundtrip
    let temp_dir = std::env::temp_dir();
    let temp_file = temp_dir.join(format!("dbg_session_test_{}.json", std::process::id()));

    std::fs::write(&temp_file, &json_str).expect("Failed to save state to file");

    let mut file_session = DebuggerSession::from_config(A500Config::from_preset(
        A500Preset::Bare512k,
        VideoStandard::Pal,
    ));
    file_session
        .load_state_from_json(
            &std::fs::read_to_string(&temp_file).expect("Failed to read state file"),
        )
        .expect("Failed to load state from file");
    assert_eq!(file_session.machine.cck, 180);
    assert_eq!(file_session.studio.debugger.current_cck, 180);

    let _ = std::fs::remove_file(&temp_file);
}

#[test]
fn debugger_json_restore_resolves_swapped_names_and_reads_current_bytes() {
    let mut session = DebuggerSession::new();
    session
        .machine
        .floppy
        .set_connections([true, true, false, true])
        .unwrap();
    let first = vec![0x31; FORMATTED_DISK_BYTES];
    let second = vec![0x72; FORMATTED_DISK_BYTES];
    let updated_first = vec![0x19; FORMATTED_DISK_BYTES];
    let first_path = "Games/SuperFrog 1.adf";
    let second_path = "Games/SuperFrog 2.adf";
    let copy_path = "Backup/SuperFrog 1.adf";
    mount_with_name(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(&first),
        Some(first_path),
    )
    .unwrap();
    mount_with_name(
        &mut session.machine,
        &mut session.sources,
        1,
        Some(&second),
        Some(second_path),
    )
    .unwrap();
    session.machine.step_cycles(120);
    let saved = session.save_state();
    let json = session.save_state_to_json().unwrap();

    mount_with_name(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(&second),
        Some(second_path),
    )
    .unwrap();
    mount_with_name(
        &mut session.machine,
        &mut session.sources,
        1,
        Some(&updated_first),
        Some(first_path),
    )
    .unwrap();
    mount_with_name(
        &mut session.machine,
        &mut session.sources,
        3,
        Some(&first),
        Some(copy_path),
    )
    .unwrap();
    session.machine.step_cycles(40);
    let swapped_sources = session.sources.clone();
    let expected_sources = MediaSources {
        disks: [
            swapped_sources.disks[1].clone(),
            swapped_sources.disks[0].clone(),
            None,
            None,
        ],
        ..MediaSources::default()
    };
    let mut expected = saved;
    expected.floppy.drives[0] = expected.floppy.drives[0]
        .with_tracks(Some(prepare_adf(&updated_first).unwrap().into_tracks()));

    session.load_state_from_json(&json).unwrap();
    assert!(session.save_state() == expected);
    assert_eq!(&session.sources, &expected_sources);
    assert_eq!(session.studio.debugger.current_cck, 120);
    assert!(!session.machine.running);

    let mut reopened = DebuggerSession::new();
    reopened
        .load_state_from_json_with_sources(&json, swapped_sources)
        .unwrap();
    assert!(reopened.save_state() == expected);
    assert_eq!(&reopened.sources, &expected_sources);
}

#[test]
fn debugger_json_restore_preserves_the_session_when_a_named_disk_is_unavailable() {
    let mut session = DebuggerSession::new();
    session
        .machine
        .floppy
        .set_connections([true, true, false, true])
        .unwrap();
    let first = vec![0x31; FORMATTED_DISK_BYTES];
    let second = vec![0x72; FORMATTED_DISK_BYTES];
    let second_path = "Games/SuperFrog 2.adf";
    mount_with_name(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(&first),
        Some("Games/SuperFrog 1.adf"),
    )
    .unwrap();
    mount_with_name(
        &mut session.machine,
        &mut session.sources,
        1,
        Some(&second),
        Some(second_path),
    )
    .unwrap();
    let json = session.save_state_to_json().unwrap();

    let wrong_disk = vec![0x19; FORMATTED_DISK_BYTES];
    mount(
        &mut session.machine,
        &mut session.sources,
        1,
        Some(&wrong_disk),
    )
    .unwrap();
    mount_with_name(
        &mut session.machine,
        &mut session.sources,
        3,
        Some(&second),
        Some("Backup/SuperFrog 2.adf"),
    )
    .unwrap();
    session
        .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfc], true)
        .unwrap();
    session.control().step_instruction();
    session.control().run();
    session.control().run_slice(1);
    session.control().request_pause();
    assert!(session.machine.instruction_started && session.pause_pending());

    let previous = session.save_state();
    let previous_sources = session.sources.clone();
    let previous_instructions = session.machine.instructions;
    let previous_studio_clock = session.studio.debugger.current_cck;
    let previous_studio_instructions = session.studio.instructions_executed;
    let assert_unchanged = |session: &DebuggerSession| {
        assert!(session.save_state() == previous);
        assert_eq!(&session.sources, &previous_sources);
        assert!(session.machine.running);
        assert!(session.machine.instruction_started && session.pause_pending());
        assert_eq!(session.machine.instructions, previous_instructions);
        assert_eq!(session.studio.debugger.current_cck, previous_studio_clock);
        assert_eq!(
            session.studio.instructions_executed,
            previous_studio_instructions
        );
    };

    let error = session.load_state_from_json(&json).unwrap_err();
    assert!(matches!(error, SaveStateError::MediaUnavailable(message)
        if message == "ADF for DF1 (Games/SuperFrog 2.adf) source is unavailable"));
    assert_unchanged(&session);

    let mut malformed = previous_sources.clone();
    malformed.disks[1] = Some(SourceImage {
        name: Some(second_path.into()),
        bytes: vec![0; FORMATTED_DISK_BYTES - 1],
    });
    let error = session
        .load_state_from_json_with_sources(&json, malformed)
        .unwrap_err();
    assert!(matches!(error, SaveStateError::MediaUnavailable(message)
        if message == "ADF for DF1 (Games/SuperFrog 2.adf): Unsupported ADF length: 901119 bytes"));
    assert_unchanged(&session);

    let mut legacy: serde_json::Value = serde_json::from_str(&json).unwrap();
    legacy["state"]["floppy"]["drives"][1]["track_data"] = serde_json::json!({
        "name": second_path,
        "sha256": "0".repeat(64),
    });
    let error = session
        .load_state_from_json(&legacy.to_string())
        .unwrap_err();
    assert!(
        matches!(error, SaveStateError::DeserializationFailed(message)
        if message.contains("unknown field `name`"))
    );
    assert_unchanged(&session);
}

#[test]
fn debugger_json_restore_uses_anonymous_bytes_only_from_the_saved_drive() {
    let mut session = DebuggerSession::new();
    session
        .machine
        .floppy
        .set_connections([true, true, false, false])
        .unwrap();
    let original = vec![0x31; FORMATTED_DISK_BYTES];
    let current = vec![0x72; FORMATTED_DISK_BYTES];
    mount(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(&original),
    )
    .unwrap();
    session.machine.step_cycles(120);
    let saved = session.save_state();
    let json = session.save_state_to_json().unwrap();

    mount(&mut session.machine, &mut session.sources, 0, None).unwrap();
    mount(
        &mut session.machine,
        &mut session.sources,
        1,
        Some(&original),
    )
    .unwrap();
    session.machine.step_cycles(40);
    let previous = session.save_state();
    let previous_sources = session.sources.clone();
    let error = session.load_state_from_json(&json).unwrap_err();
    assert!(matches!(error, SaveStateError::MediaUnavailable(message)
        if message == "ADF for DF0 source is unavailable"));
    assert!(session.save_state() == previous);
    assert_eq!(&session.sources, &previous_sources);

    let mut current_sources = previous_sources;
    current_sources.disks[0] = Some(SourceImage {
        name: None,
        bytes: current.clone(),
    });
    session
        .load_state_from_json_with_sources(&json, current_sources)
        .unwrap();
    let mut expected = saved;
    expected.floppy.drives[0] =
        expected.floppy.drives[0].with_tracks(Some(prepare_adf(&current).unwrap().into_tracks()));
    assert!(session.save_state() == expected);
    assert_eq!(session.sources.disks[0].as_ref().unwrap().bytes, current);
    assert!(session.sources.disks[1].is_none());
    assert_eq!(session.studio.debugger.current_cck, 120);
}

#[test]
fn test_debugger_session_save_state_preserves_kickstart_rom() {
    let mut session = DebuggerSession::from_config(A500Config::from_preset(
        A500Preset::Bare512k,
        VideoStandard::Pal,
    ));
    let dummy_rom = vec![0x33; 256 * 1024];
    session
        .machine
        .physical_memory
        .write_bytes_debug(0xF80000, &dummy_rom)
        .unwrap();

    let saved = session.save_state();
    assert_eq!(saved.physical_memory.kickstart_rom(), dummy_rom);

    let mut new_session = DebuggerSession::from_config(A500Config::from_preset(
        A500Preset::Bare512k,
        VideoStandard::Pal,
    ));
    new_session.load_state(&saved);
    assert_eq!(
        new_session.machine.physical_memory.kickstart_rom(),
        dummy_rom
    );
}

#[test]
fn file_export_requires_the_current_rom_source_and_in_memory_quicksave_keeps_patches() {
    let mut session = DebuggerSession::new();
    let mut rom = vec![0x4e; physical_memory::KICKSTART_ROM_SIZE];
    rom[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    save_state::launch::install_rom(
        &mut session.machine,
        &mut session.sources,
        save_state::SourceImage {
            name: None,
            bytes: rom.clone(),
        },
    )
    .unwrap();
    session.machine.step_cycles(300);
    let original = session.machine.save_state();
    let json = session.save_state_to_json().unwrap();
    let mut reopened = DebuggerSession::new();
    let before = reopened.machine.save_state();
    let error = reopened.load_state_from_json(&json).unwrap_err();
    assert!(matches!(error, SaveStateError::MediaUnavailable(_)));
    assert_eq!(reopened.machine.save_state(), before);

    // Advance the receiving machine without updating Studio's inspection.
    reopened.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    reopened.machine.run();
    reopened.machine.run_slice(100);
    let receiving_instructions = reopened.machine.instructions;
    assert!(receiving_instructions > reopened.studio.instructions_executed);
    reopened
        .load_state_from_json_with_sources(&json, session.sources.clone())
        .unwrap();
    assert_eq!(reopened.machine.save_state(), original);
    assert_eq!(reopened.machine.instructions, receiving_instructions);
    assert_eq!(
        reopened.studio.instructions_executed,
        receiving_instructions
    );

    let patched_address = config::address_map::KICKSTART_BASE + 0x200;
    session
        .machine
        .physical_memory
        .write_byte_debug(patched_address, 0x63);
    rom[0x200] = 0x63;
    let patched = session.machine.save_state();
    let manual = save_state::ManualProgress::capture(&session.machine, &session.sources).unwrap();
    let manual_sources = MediaSources {
        rom: manual.rom_source().cloned(),
        ..MediaSources::default()
    };
    let manual_state = manual.restore(&manual_sources).unwrap();
    reopened.load_player_state(manual_state, manual_sources);
    assert_eq!(reopened.machine.save_state(), patched);
    assert_eq!(&reopened.sources.rom, &session.sources.rom);
    assert!(matches!(
        reopened.save_state_to_json(),
        Err(SaveStateError::MediaUnavailable(_))
    ));
    session.quick_save();
    let quicksave_sources = session.sources.clone();
    let error = session.save_state_to_json().unwrap_err();
    assert!(error
        .to_string()
        .contains("Kickstart ROM source is unavailable"));
    assert_eq!(session.machine.save_state(), patched);

    let sources = MediaSources {
        rom: Some(SourceImage {
            name: Some("Patched Kickstart".into()),
            bytes: rom,
        }),
        ..MediaSources::default()
    };
    let json = session.save_state_to_json_with_sources(&sources).unwrap();
    let previous = reopened.machine.save_state();
    let error = reopened.load_state_from_json(&json).unwrap_err();
    assert!(error.to_string().contains("content does not match"));
    assert_eq!(reopened.machine.save_state(), previous);
    reopened
        .load_state_from_json_with_sources(&json, sources.clone())
        .unwrap();
    assert_eq!(reopened.machine.save_state(), patched);
    session.machine.step_cycles(13);
    session
        .machine
        .physical_memory
        .write_byte_debug(patched_address, 0xaa);
    session.sources = sources;
    assert_ne!(session.sources, quicksave_sources);
    session.quick_load().unwrap();
    assert_eq!(session.machine.save_state(), patched);
    assert_eq!(session.bus().read_byte_debug(patched_address), 0x63);
    assert_eq!(session.sources, quicksave_sources);
}

#[test]
fn restore_and_warm_reset_keep_receiving_instruction_count_while_cold_reset_clears_it() {
    let mut session = DebuggerSession::new();
    session
        .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfc], true)
        .unwrap();
    session.control().step_instruction();
    let saved = session.save_state();
    let at_capture = session.machine.instructions;
    session.control().step_instruction();
    session.control().run();
    session.control().run_slice(1);
    session.control().request_pause();
    assert!(session.machine.instruction_started && session.pause_pending());
    let receiving = session.machine.instructions;
    assert!(receiving > at_capture);
    for operation in 0..3 {
        let mut target = session.clone();
        match operation {
            0 => target.load_state(&saved),
            1 => target.reset_warm(),
            _ => target.reset(),
        }
        assert!(
            !target.machine.running
                && !target.machine.instruction_started
                && !target.pause_pending()
        );
        assert_eq!(
            target.machine.instructions,
            if operation == 2 { 0 } else { receiving }
        );
        if operation == 0 {
            assert_eq!(target.studio.instructions_executed, receiving);
            assert_eq!(target.studio.debugger.current_cck, saved.cck);
        }
    }
}
