#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]

use super::video_read::{InspectPicture, VideoRead};
use super::MachineOwner;
use crate::host_commands::{
    HostCommand, HostObservation, HostRequest, HostValue, StudioCommand, StudioValue, ViewMode,
};
use crate::host_video::{PictureChoice, VideoExchange};
use crate::machine_config::DeviceKind;
use crate::media::MachineSetup;
use debugger::DebuggerSession;

fn session() -> Box<DebuggerSession> {
    let mut session = Box::new(DebuggerSession::new());
    session
        .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfc], true)
        .unwrap();
    session
}

fn invalid_rom_launch(size: usize) -> HostCommand {
    HostCommand::Launch {
        read_only: [true; 4],
        disk_files: Default::default(),
        setup: MachineSetup {
            config: Default::default(),
            ports: [DeviceKind::Disconnected; 2],
            drives: [false; 4],
            rom: vec![0; size],
            disks: Default::default(),
        },
        association: Default::default(),
        rom_name: None,
        disk_names: Default::default(),
    }
}

fn request_stopped_picture(owner: &mut MachineOwner) {
    let status = owner.status();
    let reply =
        owner.execute(status.request(u64::MAX, HostCommand::CurrentPicture { cck: status.cck }));
    assert!(reply.value.is_ok(), "{:?}", reply.value);
    assert_eq!(reply.status, status);
}

#[test]
fn obsolete_generation_rejects_memory_writes_without_advancing_the_machine() {
    let mut owner = MachineOwner::from_debugger(*session(), ViewMode::Developer);
    let original_generation = owner.status().generation;
    let reset = owner.execute(HostRequest {
        id: 1,
        generation: original_generation,
        view_epoch: 0,
        command: HostCommand::ResetWarm,
    });
    assert!(reset.value.is_ok());
    assert_eq!(reset.status.generation, original_generation + 1);
    assert!(owner
        .execute(HostRequest {
            id: 2,
            generation: reset.status.generation,
            view_epoch: 0,
            command: HostCommand::Studio(StudioCommand::WriteMemory {
                address: 0xfc2000,
                bytes: vec![0xab],
                restart_instruction: false,
            }),
        })
        .value
        .is_ok());
    let before = owner.status();
    let rejected = owner.execute(HostRequest {
        id: 3,
        generation: original_generation,
        view_epoch: 0,
        command: HostCommand::Studio(StudioCommand::WriteMemory {
            address: 0xfc2000,
            bytes: vec![0xcd],
            restart_instruction: false,
        }),
    });
    assert_eq!(rejected.id, 3);
    assert_eq!(
        rejected.value.unwrap_err(),
        "Command belongs to an obsolete runtime generation"
    );
    assert_eq!(rejected.status.generation, before.generation);
    assert_eq!(rejected.status.cck, before.cck);
    let read = owner.execute(HostRequest {
        id: 4,
        generation: reset.status.generation,
        view_epoch: 0,
        command: HostCommand::Studio(StudioCommand::ReadMemory {
            address: 0xfc2000,
            length: 1,
        }),
    });
    let Ok(HostValue::Studio(StudioValue::Memory { address, bytes })) = read.value else {
        panic!("Missing retained memory");
    };
    assert_eq!(address, 0xfc2000);
    assert_eq!(bytes, [0xab]);
}

#[test]
fn targeted_owner_reads_preserve_machine_state_and_reject_obsolete_generations() {
    let address = 0xc00100;
    let mut source = session();
    source
        .machine
        .physical_memory
        .write_word_debug(address, 0xcafe);
    source.machine.cpu.state.set_d_long(0, 0x1234_5678);
    source.machine.keyboard.key_down(0x20);
    source.machine.step_cycles(3);
    let exact = source.machine.save_state();
    let mut owner = MachineOwner::from_debugger(*source, ViewMode::Developer);
    let generation = owner.status().generation;
    let request = |id, generation, command| HostRequest {
        id,
        generation,
        view_epoch: 0,
        command,
    };
    let execution = || {
        HostCommand::Observe(HostObservation::Execution {
            data_register: 0,
            word_address: Some(address),
        })
    };
    let input = || HostCommand::Observe(HostObservation::Input { key: Some(0x20) });
    let run = owner.execute(request(1, generation, HostCommand::Run));
    assert!(run.value.is_ok() && run.status.running);
    let live = owner.execute(request(2, generation, execution()));
    assert_eq!(live.id, 2);
    assert_eq!(live.status, run.status);
    assert!(matches!(
        live.value,
        Ok(HostValue::Execution {
            data_register: 0x1234_5678,
            memory_word: Some(0xcafe),
        })
    ));
    let keys = owner.execute(request(3, generation, input()));
    assert_eq!(keys.id, 3);
    assert_eq!(keys.status, run.status);
    let Ok(HostValue::Input(keys)) = keys.value else {
        panic!("Missing held-key observation");
    };
    assert_eq!(keys.key_held, Some(true));
    assert!(owner
        .execute(request(
            4,
            generation,
            HostCommand::Studio(StudioCommand::Inspect)
        ))
        .value
        .is_err());
    let saved = owner.execute(request(5, generation, HostCommand::SaveSnapshot));
    assert_eq!(saved.status, run.status);
    let Ok(HostValue::Snapshot(json)) = saved.value else {
        panic!("Missing unchanged machine state");
    };
    assert_eq!(
        *save_state::SaveState::from_json(&json)
            .unwrap()
            .restore(&save_state::MediaSources::default())
            .unwrap(),
        exact
    );

    let reset = owner.execute(request(6, generation, HostCommand::Reset));
    assert!(reset.value.is_ok());
    assert_eq!(reset.status.generation, generation + 1);
    assert_eq!(reset.status.cck, 0);
    let obsolete = owner.execute(request(7, generation, execution()));
    assert_eq!(obsolete.id, 7);
    assert_eq!(obsolete.status, reset.status);
    assert_eq!(
        obsolete.value.unwrap_err(),
        "Command belongs to an obsolete runtime generation"
    );
    let fresh = owner.execute(request(8, reset.status.generation, execution()));
    assert_eq!(fresh.id, 8);
    assert_eq!(fresh.status, reset.status);
    assert!(matches!(
        fresh.value,
        Ok(HostValue::Execution {
            data_register: 0,
            memory_word: Some(0),
        })
    ));
    let keys = owner.execute(request(9, reset.status.generation, input()));
    assert_eq!(keys.status, reset.status);
    let Ok(HostValue::Input(keys)) = keys.value else {
        panic!("Missing reset key state");
    };
    assert_eq!(keys.key_held, Some(false));

    let mut checkpoint = session();
    checkpoint.machine.step_cycles(11);
    let checkpoint_cck = checkpoint.machine.cck;
    checkpoint.machine.cpu.state.set_d_long(0, 0xa1b2_c3d4);
    checkpoint
        .machine
        .physical_memory
        .write_word_debug(address, 0xbeef);
    let restored = owner.execute(request(
        10,
        reset.status.generation,
        HostCommand::RestorePlayer {
            media: crate::host_commands::RestoreMedia::default(),
            json: save_state::SaveState::capture(&checkpoint.machine, &checkpoint.sources)
                .unwrap()
                .to_json()
                .unwrap(),
            game_id: None,
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            resume: true,
        },
    ));
    assert_eq!(restored.id, 10);
    assert!(matches!(restored.value, Ok(HostValue::PlayerRestored(_))));
    assert_eq!(restored.status.generation, reset.status.generation + 1);
    assert_eq!(restored.status.cck, checkpoint_cck);
    assert!(restored.status.running);

    let obsolete = owner.execute(request(11, reset.status.generation, execution()));
    assert_eq!(obsolete.id, 11);
    assert_eq!(obsolete.status, restored.status);
    assert_eq!(
        obsolete.value.unwrap_err(),
        "Command belongs to an obsolete runtime generation"
    );
    let fresh = owner.execute(request(12, restored.status.generation, execution()));
    assert_eq!(fresh.id, 12);
    assert_eq!(fresh.status, restored.status);
    assert!(matches!(
        fresh.value,
        Ok(HostValue::Execution {
            data_register: 0xa1b2_c3d4,
            memory_word: Some(0xbeef),
        })
    ));
}

#[test]
fn invalid_rom_does_not_mutate_any_running_machine_state_at_the_command_boundary() {
    let mut owner = MachineOwner::from_debugger(*session(), ViewMode::Developer);
    owner.execute(HostRequest {
        id: 1,
        generation: 1,
        view_epoch: 0,
        command: HostCommand::Run,
    });
    owner.advance(0.0, || 0.0);
    let before = owner.execute(HostRequest {
        id: 2,
        generation: 1,
        view_epoch: 0,
        command: HostCommand::SaveSnapshot,
    });
    let invalid = owner.execute(HostRequest {
        id: 3,
        generation: 1,
        view_epoch: 0,
        command: invalid_rom_launch(1024),
    });
    assert!(invalid.value.unwrap_err().contains("received 1024 bytes"));
    assert!(invalid.status.running);
    assert_eq!(invalid.status.cck, before.status.cck);
    assert_eq!(invalid.status.generation, before.status.generation);
    let after = owner.execute(HostRequest {
        id: 4,
        generation: 1,
        view_epoch: 0,
        command: HostCommand::SaveSnapshot,
    });
    let (Ok(HostValue::Snapshot(before)), Ok(HostValue::Snapshot(after))) =
        (before.value, after.value)
    else {
        panic!("Missing complete machine snapshots");
    };
    let before = save_state::SaveState::from_json(&before).unwrap();
    let mut after = save_state::SaveState::from_json(&after).unwrap();
    // Separate saves can cross a UTC second without advancing the machine.
    after.header.timestamp = before.header.timestamp;
    assert_eq!(
        before, after,
        "Rejected ROM load modified the running machine"
    );
}

#[test]
fn a_rejected_memory_edit_keeps_the_previous_image_during_an_unfinished_field() {
    let mut session = session();
    // MOVE.W #0,$DFF02C; BRA.S $1000 continuously restarts the beam position.
    session
        .load_binary(
            0x1000,
            &[0x33, 0xfc, 0, 0, 0, 0xdf, 0xf0, 0x2c, 0x60, 0xf6],
            true,
        )
        .unwrap();
    let mut owner = MachineOwner::from_debugger(*session, ViewMode::Developer);
    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&exchange).unwrap());
    assert!(matches!(
        exchange.try_consume(1, |_, _| ()).unwrap(),
        VideoRead::Frame(())
    ));
    owner.execute(HostRequest {
        id: 1,
        generation: 1,
        view_epoch: 0,
        command: HostCommand::Run,
    });
    owner.advance(0.0, || 0.0);
    assert!(owner.status().cck > 0);
    assert_eq!(owner.status().field_number, 0);
    let edited = owner.execute(HostRequest {
        id: 2,
        generation: 1,
        view_epoch: 0,
        command: HostCommand::Studio(StudioCommand::WriteMemory {
            address: 0x2000,
            bytes: vec![0x4e, 0x71],
            restart_instruction: false,
        }),
    });
    assert!(edited.value.unwrap_err().contains("Pause execution"));
    assert!(edited.status.running);
    assert_eq!(edited.status.generation, 1);
    assert!(
        !owner.publish(&exchange).unwrap(),
        "Running machine published an unfinished field"
    );
    assert_eq!(
        exchange.try_consume(1, |_, _| ()).unwrap(),
        VideoRead::Pending
    );
}

#[test]
fn guest_reset_changes_generation_without_publishing_a_completed_field() {
    for previous_field in [0, 1] {
        let mut source = session();
        while source.machine.denise.frame_builder.frame_number < previous_field {
            source.machine.step_cck();
            assert!(source.machine.cck < 72_000);
        }
        source.machine.step_cycles(7);
        source
            .load_binary(0x1000, &[0x4e, 0x70, 0x60, 0xfe], true)
            .unwrap();
        let mut reference = source.machine.clone();
        let before = reference.disk_activity_generation;
        while reference.disk_activity_generation == before {
            reference.step_cck();
            assert!(reference.cck - source.machine.cck < 100);
        }

        for pause in [false, true] {
            let mut owner = MachineOwner::from_debugger(*source.clone(), ViewMode::ScreenOnly);
            let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
            let generation = owner.status().generation;
            request_stopped_picture(&mut owner);
            assert!(owner.publish(&video).unwrap());
            assert_eq!(
                video.try_consume(generation, |_, _| ()).unwrap(),
                VideoRead::Frame(())
            );
            let original_publication = owner.status().publication;
            owner
                .execute(owner.status().request(1, HostCommand::Run))
                .value
                .unwrap();
            if pause {
                owner
                    .execute(owner.status().request(2, HostCommand::Pause))
                    .value
                    .unwrap();
            }
            owner.advance(1.0, || 0.0);
            let status = owner.status();
            assert_eq!(status.cck, reference.cck);
            assert_eq!(status.generation, generation + 1);
            assert_eq!(status.field_number, 0);
            let stopped = previous_field != 0 && pause;
            assert_eq!(status.running, !stopped);
            assert_eq!(status.pause_pending, pause && !stopped);
            assert!(!owner.publish(&video).unwrap());
            assert_eq!(
                video.try_consume(status.generation, |_, _| ()).unwrap(),
                VideoRead::Pending
            );
            if stopped {
                request_stopped_picture(&mut owner);
                assert!(owner.publish(&video).unwrap());
            }
            assert_eq!(
                owner.status().publication,
                original_publication + u64::from(stopped)
            );
            let image = video
                .try_consume(status.generation, |info, _| (info.cck, info.complete))
                .unwrap();
            assert_eq!(
                image,
                if stopped {
                    VideoRead::Frame((reference.cck, false))
                } else {
                    VideoRead::Pending
                }
            );
        }
    }
}

#[test]
fn machine_owner_finishes_fields_pause_and_shutdown_during_an_older_read() {
    let mut owner = MachineOwner::from_debugger(*session(), ViewMode::Developer);
    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&video).unwrap());
    let read = video
        .try_consume(1, |initial, pixels| {
            let original = pixels.to_vec();
            assert_eq!(initial.field_number, 0);
            let request = |id, command| HostRequest {
                id,
                generation: 1,
                view_epoch: 0,
                command,
            };
            assert!(owner.execute(request(1, HostCommand::Run)).value.is_ok());
            let mut publications = 0;
            let mut tick = 0;
            while owner.status().field_number < 3 {
                owner.advance(f64::from(tick) / 1000.0, || 0.0);
                publications += u64::from(owner.publish(&video).unwrap());
                tick += 1;
                assert!(tick < 500);
            }
            assert_eq!(publications, 1);
            assert!(owner.execute(request(2, HostCommand::Pause)).value.is_ok());
            assert!(!owner.status().running);
            assert!(!owner.publish(&video).unwrap());
            request_stopped_picture(&mut owner);
            assert!(!owner.publish(&video).unwrap());
            let mut released_field = None;
            let (frame, released) = video
                .take(
                    |info| {
                        released_field = Some(info.field_number);
                        PictureChoice::Discard
                    },
                    false,
                    || {},
                )
                .unwrap();
            assert!(frame.is_none() && released);
            assert_eq!(released_field, Some(1));
            assert!(owner.publish(&video).unwrap());
            assert!(
                owner
                    .execute(request(3, HostCommand::Shutdown))
                    .status
                    .shutdown
            );
            assert_eq!(pixels, original);
        })
        .unwrap();
    assert_eq!(read, VideoRead::Frame(()));
    let status = owner.status();
    assert_eq!(
        video
            .try_consume(1, |info, _| (info.publication, info.cck, info.field_number))
            .unwrap(),
        VideoRead::Frame((status.publication, status.cck, 3))
    );
}

#[test]
fn stepping_one_interlaced_field_and_editing_while_paused_show_the_exact_machine_image() {
    let mut source = session();
    assert!(source.machine.memory_bus().write_custom_word(
        config::custom_reg::denise::REGISTER_BPLCON0,
        config::mask::bplcon0::BIT_LACE,
        "CPU"
    ));
    source.machine.denise.color[0] = 0xf24;
    let mut expected = source.machine.clone();
    let initial = expected.denise.frame_builder.frame_number;
    while expected.denise.frame_builder.frame_number == initial {
        expected.step_cck();
    }
    let mut owner = MachineOwner::from_debugger(*source, ViewMode::Developer);
    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&video).unwrap());
    assert_eq!(
        video.try_consume(1, |_, _| ()).unwrap(),
        VideoRead::Frame(())
    );
    let request = |id, command| HostRequest {
        id,
        generation: 1,
        view_epoch: 0,
        command,
    };
    assert!(owner
        .execute(request(1, HostCommand::Studio(StudioCommand::StepField)))
        .value
        .is_ok());
    for tick in 0..100 {
        owner.advance(f64::from(tick) / 1000.0, || 0.0);
        owner.publish(&video).unwrap();
        if !owner.status().running {
            break;
        }
    }
    assert!(!owner.status().running);
    assert_eq!(owner.status().cck, expected.cck);
    assert!(!owner.publish(&video).unwrap());
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&video).unwrap());
    assert_eq!(
        video
            .try_consume(1, |info, pixels| {
                assert_eq!(
                    pixels,
                    expected.denise.frame_builder.frame_buffer().as_ref()
                );
                (info.cck, info.complete, info.interlaced, info.field_number)
            })
            .unwrap(),
        VideoRead::Frame((expected.cck, true, true, initial + 1))
    );
    expected.step_cck();
    assert!(owner
        .execute(request(2, HostCommand::Studio(StudioCommand::StepCck)))
        .value
        .is_ok());
    assert!(owner
        .execute(request(
            3,
            HostCommand::Studio(StudioCommand::WriteMemory {
                address: 0x2000,
                bytes: vec![0x4e, 0x71],
                restart_instruction: false,
            })
        ))
        .value
        .is_ok());
    assert!(!owner.publish(&video).unwrap());
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&video).unwrap());
    assert_eq!(
        video
            .try_consume(1, |info, pixels| {
                assert_eq!(
                    pixels,
                    expected.denise.frame_builder.frame_buffer().as_ref()
                );
                (info.cck, info.complete)
            })
            .unwrap(),
        VideoRead::Frame((expected.cck, false))
    );
}

#[test]
fn a_prolonged_line_step_ignores_input_and_can_be_cancelled_at_a_slice() {
    use crate::host_input::HostInputEvent;
    use machine_loop::paula::audio::StereoSample;

    let mut source = session();
    // MOVE.W #0,$DFF02C; BRA.S $1000. Repeated VHPOSW writes keep the line open.
    source
        .load_binary(
            0x1000,
            &[0x33, 0xfc, 0, 0, 0, 0xdf, 0xf0, 0x2c, 0x60, 0xf6],
            true,
        )
        .unwrap();
    let mut owner = MachineOwner::from_debugger(*source, ViewMode::Developer);
    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&video).unwrap());
    let initial = owner.status();
    let step = owner.execute(initial.request(1, HostCommand::Studio(StudioCommand::StepLine)));
    assert!(step.value.is_ok());
    assert!(step.status.running && !step.status.gameplay_enabled());

    let mut audio = [StereoSample::default(); 64];
    for tick in 0..3 {
        owner.collect_input(HostInputEvent::Key {
            code: 0x20,
            pressed: true,
        });
        owner.advance(f64::from(tick), || 0.0);
        assert!(owner.status().running);
        assert_eq!(owner.read_audio_samples(&mut audio), 0);
    }
    let running = owner.status();
    assert!(running.cck > 3 * 227);
    assert_eq!(running.field_number, initial.field_number);
    let state = owner.machine.save_state();
    assert_eq!(state.agnus.vpos, 0);
    assert!(state.agnus.hpos < 227);
    assert!(!state.keyboard.is_key_held(0x20));
    assert!(state.paula.audio.samples_available() > 0);

    let stopped = owner.execute(running.request(3, HostCommand::Pause));
    assert!(stopped.value.is_ok());
    assert!(!stopped.status.running);
    assert_eq!(stopped.status.cck, running.cck);
    assert!(!stopped.status.gameplay_enabled());
    let inspect = owner.execute(
        stopped
            .status
            .request(4, HostCommand::Studio(StudioCommand::Inspect)),
    );
    let Ok(HostValue::Studio(StudioValue::Inspection(inspection))) = inspect.value else {
        panic!("Missing the cancelled step inspection");
    };
    assert_eq!(inspection.cck, running.cck);
    assert!(!inspection.trace.is_empty());
}

#[test]
fn returning_to_game_during_a_line_step_publishes_at_the_stopped_cck() {
    let mut source = session();
    // MOVE.W #0,$DFF02C; BRA.S $1000. Repeated VHPOSW writes keep the line open.
    source
        .load_binary(
            0x1000,
            &[0x33, 0xfc, 0, 0, 0, 0xdf, 0xf0, 0x2c, 0x60, 0xf6],
            true,
        )
        .unwrap();
    let mut owner = MachineOwner::from_debugger(*source, ViewMode::Developer);
    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&video).unwrap());
    let initial = owner.status();
    assert_eq!(
        video
            .try_consume(initial.generation, |info, _| info.cck)
            .unwrap(),
        VideoRead::Frame(initial.cck)
    );
    let step = owner.execute(initial.request(1, HostCommand::Studio(StudioCommand::StepLine)));
    assert!(step.value.is_ok());
    owner.advance(0.0, || 0.0);
    let running = owner.status();
    assert!(running.running);
    assert!(running.cck > initial.cck);
    assert_eq!(running.field_number, initial.field_number);

    let game = owner.execute(running.request(2, HostCommand::SwitchView(ViewMode::ScreenOnly)));
    assert!(game.value.is_ok());
    assert_eq!(game.status.view, ViewMode::ScreenOnly);
    assert!(!game.status.running);
    assert_eq!(game.status.generation, initial.generation);
    assert_eq!(game.status.cck, running.cck);
    assert!(!owner.publish(&video).unwrap());
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&video).unwrap());
    assert_eq!(
        video
            .try_consume(initial.generation, |info, _| info.cck)
            .unwrap(),
        VideoRead::Frame(game.status.cck)
    );
}

#[test]
fn continuous_run_delivers_fresh_paula_samples_and_steps_are_silent() {
    use crate::host_commands::InputObservation;
    use crate::host_input::HostInputEvent;
    use machine_loop::paula::audio::StereoSample;

    let mut source = session();
    source
        .load_binary(0x1000, &[0x4e, 0x72, 0x27, 0], true)
        .unwrap();
    for (offset, word) in [(6, 300), (8, 64), (10, 0x4080)] {
        assert!(source
            .machine
            .memory_bus()
            .write_custom_word(0xa0 + offset, word, "DMA"));
    }
    let mut expected = source.machine.clone();
    let mut owner = MachineOwner::from_debugger(*source, ViewMode::ScreenOnly);
    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    request_stopped_picture(&mut owner);
    assert!(owner.publish(&video).unwrap());
    let mut sample = [StereoSample::default(); 1024];
    let mut reference = sample;
    let mut clock = 0.0;
    let mut advance = |owner: &mut MachineOwner| {
        owner.advance(clock, || 0.0);
        owner.publish(&video).unwrap();
        clock += 1.0;
    };
    let command = |owner: &mut MachineOwner, command| {
        let reply = owner.execute(owner.status().request(1, command));
        assert!(reply.value.is_ok());
        reply.status
    };

    assert_eq!(owner.read_audio_samples(&mut sample), 0);
    command(&mut owner, HostCommand::Run);
    advance(&mut owner);
    expected.step_cycles(owner.status().cck);
    let count = owner.read_audio_samples(&mut sample);
    assert_eq!(count, expected.read_audio_samples(&mut reference));
    assert!(sample[..count].iter().any(|sample| sample.right != 0));
    assert_eq!(sample[..count], reference[..count]);

    // Leave unconsumed PCM in Game, then request Studio from a running slice.
    advance(&mut owner);
    let status = command(&mut owner, HostCommand::SwitchView(ViewMode::Developer));
    assert!(status.switch_pending);
    assert_eq!(owner.read_audio_samples(&mut sample), 0);
    for _ in 0..64 {
        if !owner.status().switch_pending {
            break;
        }
        advance(&mut owner);
    }
    assert_eq!(owner.status().view, ViewMode::Developer);
    assert!(!owner.status().running);
    assert_eq!(owner.read_audio_samples(&mut sample), 0);

    command(&mut owner, HostCommand::Studio(StudioCommand::StepField));
    assert!(owner.status().running);
    owner.collect_input(HostInputEvent::Key {
        code: 0x20,
        pressed: true,
    });
    for _ in 0..64 {
        if !owner.status().running {
            break;
        }
        advance(&mut owner);
        assert_eq!(owner.read_audio_samples(&mut sample), 0);
    }
    assert!(!owner.status().running);
    let status = owner.status();
    expected.step_cycles(status.cck - expected.cck);
    expected.discard_audio_samples();

    command(&mut owner, HostCommand::Run);
    assert!(owner.status().gameplay_enabled());
    assert_eq!(owner.read_audio_samples(&mut sample), 0);
    owner.collect_input(HostInputEvent::Key {
        code: 0x21,
        pressed: true,
    });
    advance(&mut owner);
    expected.step_cycles(owner.status().cck - expected.cck);
    let count = owner.read_audio_samples(&mut sample);
    assert!(count > 0);
    assert_eq!(count, expected.read_audio_samples(&mut reference));
    assert_eq!(sample[..count], reference[..count]);
    let input = owner.execute(owner.status().request(
        2,
        HostCommand::Observe(HostObservation::Input { key: Some(0x21) }),
    ));
    assert!(matches!(
        input.value,
        Ok(HostValue::Input(InputObservation {
            key_held: Some(true),
            ..
        }))
    ));

    // Studio runs to the ordinary pause boundary before handing over to Game.
    advance(&mut owner);
    let studio = owner.status();
    let pending = command(&mut owner, HostCommand::SwitchView(ViewMode::ScreenOnly));
    assert_eq!(pending.view, ViewMode::Developer);
    assert_eq!(pending.view_epoch, studio.view_epoch);
    assert_eq!(pending.cck, studio.cck);
    assert!(pending.running && pending.pause_pending && pending.switch_pending);
    assert!(!pending.gameplay_enabled());
    assert_eq!(owner.read_audio_samples(&mut sample), 0);
    for _ in 0..64 {
        let status = owner.status();
        if !status.switch_pending {
            break;
        }
        assert_eq!(status.view, ViewMode::Developer);
        assert_eq!(status.view_epoch, studio.view_epoch);
        advance(&mut owner);
        assert_eq!(owner.read_audio_samples(&mut sample), 0);
    }
    let game = owner.status();
    assert_eq!(game.view, ViewMode::ScreenOnly);
    assert_eq!(game.view_epoch, studio.view_epoch + 1);
    assert_eq!(game.generation, studio.generation);
    assert_eq!(game.field_number, studio.field_number + 1);
    assert!(game.cck > studio.cck);
    assert!(!game.running && !game.switch_pending);
    advance(&mut owner);
    assert_eq!(owner.status().cck, game.cck);
    expected.step_cycles(game.cck - expected.cck);
    assert!(expected.denise.frame_cursor.field_finished);
    expected.discard_audio_samples();
    command(&mut owner, HostCommand::Run);
    assert!(owner.status().gameplay_enabled());
    assert_eq!(owner.read_audio_samples(&mut sample), 0);
    advance(&mut owner);
    expected.step_cycles(owner.status().cck - expected.cck);
    let count = owner.read_audio_samples(&mut sample);
    assert!(count > 0);
    assert_eq!(count, expected.read_audio_samples(&mut reference));
    assert_eq!(sample[..count], reference[..count]);

    let status = command(&mut owner, HostCommand::Pause);
    assert!(!status.gameplay_enabled());
    assert_eq!(owner.read_audio_samples(&mut sample), 0);
    for _ in 0..64 {
        if !owner.status().running {
            break;
        }
        advance(&mut owner);
    }
    let stopped_studio = command(&mut owner, HostCommand::SwitchView(ViewMode::Developer));
    assert_eq!(stopped_studio.view, ViewMode::Developer);
    assert!(!stopped_studio.running);
    let game = command(&mut owner, HostCommand::SwitchView(ViewMode::ScreenOnly));
    assert_eq!(game.view, ViewMode::ScreenOnly);
    assert!(!game.running);
    assert_eq!(owner.read_audio_samples(&mut sample), 0);
    expected.step_cycles(game.cck - expected.cck);
    expected.discard_audio_samples();
    owner.publish(&video).unwrap();
    command(&mut owner, HostCommand::Run);
    advance(&mut owner);
    assert!(owner.status().cck > game.cck);
    expected.step_cycles(owner.status().cck - expected.cck);
    let count = owner.read_audio_samples(&mut sample);
    assert!(count > 0);
    assert_eq!(count, expected.read_audio_samples(&mut reference));
    assert_eq!(sample[..count], reference[..count]);
}

#[test]
fn head_moves_survive_partial_fields_a_rejected_load_and_an_undisplayed_interlaced_field() {
    for interlaced in [false, true] {
        let mut source = session();
        source
            .machine
            .floppy
            .set_connections([true, true, false, false])
            .unwrap();
        if interlaced {
            assert!(source.machine.memory_bus().write_custom_word(
                config::custom_reg::denise::REGISTER_BPLCON0,
                config::mask::bplcon0::BIT_LACE,
                "CPU",
            ));
        }
        // The guest starts one inward step on both empty drives, then loops.
        let mut program = Vec::new();
        for (port, value) in [
            (0xbfd100_u32, 0xff),
            (0xbfd300, 0xff),
            (0xbfd100, 0xe4),
            (0xbfd100, 0xe5),
        ] {
            program.extend([0x13, 0xfc, 0, value]);
            program.extend(port.to_be_bytes());
        }
        program.extend([0x60, 0xfe]);
        source.load_binary(0x1000, &program, true).unwrap();
        source.machine.run();
        let mut owner = MachineOwner::from_debugger(*source, ViewMode::ScreenOnly);
        let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
        assert!(owner.status().running);
        owner.advance(0.0, || 0.0);
        let partial = owner.status();
        assert!(partial.cck > 10_641 && partial.field_number == 0);
        assert_eq!(partial.drives.map(|drive| drive.activity_sequence), [0; 4]);
        let bad = owner.execute(partial.request(
            1,
            HostCommand::RestorePlayer {
                media: Default::default(),
                json: "invalid".into(),
                game_id: None,
                ports: [DeviceKind::Mouse, DeviceKind::Joystick],
                resume: true,
            },
        ));
        assert!(bad.value.is_err());
        assert_eq!(bad.status.cck, partial.cck);
        assert_eq!(
            bad.status.drive_reset_sequence,
            partial.drive_reset_sequence
        );
        let mut completed = 0;
        for tick in 1..100 {
            owner.advance(f64::from(tick) / 1000.0, || 0.0);
            let status = owner.status();
            let published = owner.publish(&video).unwrap();
            if status.field_number == completed {
                continue;
            }
            completed = status.field_number;
            if completed == 1 {
                assert_eq!(published, !interlaced);
                assert_eq!(
                    status.drives.map(|drive| drive.activity_sequence),
                    [1, 1, 0, 0]
                );
                // A slow player reads neither the status nor the first picture.
            } else {
                assert_eq!(completed, 2);
                assert_eq!(
                    status.drives.map(|drive| drive.activity_sequence),
                    [1, 1, 0, 0]
                );
                break;
            }
        }
        assert_eq!(completed, 2);
    }
}
