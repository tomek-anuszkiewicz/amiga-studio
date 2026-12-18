#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Execute the packaged boot block with stubbed Exec calls to exercise failure paths.

#[path = "../../../../crates/machine_loop/tests/common/mod.rs"]
mod common;

use common::MachineHarness;
use machine_loop::MachineBus;

const DISK: &[u8] = include_bytes!("../fixtures/mixed_load_fps.adf");
const EXEC: u32 = 0x3000;
const ALLOC_ABS: u32 = EXEC - 204;
const FREE_MEM: u32 = EXEC - 210;
const DO_IO: u32 = EXEC - 456;
const BOOT: u32 = 0x4000;
const REQUEST: u32 = 0x6000;
const FIRMWARE_RETURN: u32 = 0x7000;
const STACK: u32 = 0x70000;
const STAGING: u32 = 0x74000;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Allocate,
    Read,
    MotorOff,
    Free,
}

fn read_long(memory: &MachineBus, address: u32) -> u32 {
    (u32::from(memory.read_storage_word_debug(address)) << 16)
        | u32::from(memory.read_storage_word_debug(address + 2))
}

fn run_loader(expected_calls: &[(Call, u32)], boot_result: u32) {
    let mut harness = MachineHarness::new();
    let machine = &mut harness.machine;
    let memory = &mut machine.memory_bus;
    memory
        .write_storage_bytes_debug(4, &EXEC.to_be_bytes())
        .unwrap();
    memory
        .write_storage_bytes_debug(BOOT, &DISK[..1024])
        .unwrap();
    memory
        .write_storage_bytes_debug(STACK, &FIRMWARE_RETURN.to_be_bytes())
        .unwrap();
    for vector in [ALLOC_ABS, FREE_MEM, DO_IO] {
        memory.write_word_debug(vector, 0x4e75); // RTS, with its result supplied below.
    }
    memory.write_word_debug(FIRMWARE_RETURN, 0x4e71); // NOP at the return address.
    machine.cpu.state.set_ssp(STACK);
    machine.cpu.state.set_a_long(1, REQUEST);
    machine.set_pc_and_prime_prefetch(BOOT + 12);

    let mut expected = expected_calls.iter();
    for _ in 0..2048 {
        if !machine.step_cck() {
            continue;
        }
        let pc = machine.cpu.state.instruction_pc();
        let request = machine.cpu.state.a_long(1);
        let observed = match pc {
            ALLOC_ABS | FREE_MEM => {
                assert_eq!(machine.cpu.state.d_long(0), 0x600);
                assert_eq!(request, STAGING);
                if pc == ALLOC_ABS {
                    Call::Allocate
                } else {
                    Call::Free
                }
            }
            DO_IO => {
                assert_eq!(request, REQUEST, "Exec must receive the firmware request");
                let memory = &machine.memory_bus;
                let length = read_long(memory, request + 36);
                match memory.read_storage_word_debug(request + 28) {
                    2 => {
                        assert_eq!(length, 0x600);
                        assert_eq!(read_long(memory, request + 40), STAGING);
                        assert_eq!(read_long(memory, request + 44), 0x400);
                        Call::Read
                    }
                    9 => {
                        assert_eq!(length, 0, "TD_MOTOR must request motor off");
                        Call::MotorOff
                    }
                    cmd => panic!("unexpected trackdisk command {cmd}"),
                }
            }
            FIRMWARE_RETURN => {
                assert!(expected.next().is_none(), "loader skipped an Exec call");
                assert_eq!(machine.cpu.state.a_long(7), STACK + 4);
                assert_eq!(machine.cpu.state.d_long(0), boot_result);
                if boot_result == 0 {
                    assert_eq!(machine.cpu.state.a_long(0), STAGING);
                }
                return;
            }
            STAGING | 0x1000 => panic!("loader jumped to guest before returning to firmware"),
            _ => continue,
        };
        let (call, result) = expected.next().expect("loader issued an extra Exec call");
        assert_eq!(&observed, call);
        // Exec may overwrite both scratch address registers, even on success.
        machine.cpu.state.set_a_long(0, 0);
        machine.cpu.state.set_a_long(1, 0);
        machine.cpu.state.set_d_long(0, *result);
    }
    panic!("loader failed to return to firmware");
}

#[test]
fn successful_read_and_motor_off_return_the_continuation() {
    run_loader(
        &[
            (Call::Allocate, STAGING),
            (Call::Read, 0),
            (Call::MotorOff, 0),
        ],
        0,
    );
}

#[test]
fn allocation_failure_returns_without_io_or_free() {
    run_loader(&[(Call::Allocate, 0)], u32::MAX);
}

#[test]
fn failed_read_releases_staging_once_and_returns_failure() {
    run_loader(
        &[(Call::Allocate, STAGING), (Call::Read, 1), (Call::Free, 0)],
        u32::MAX,
    );
}

#[test]
fn failed_motor_command_releases_staging_once_and_returns_failure() {
    run_loader(
        &[
            (Call::Allocate, STAGING),
            (Call::Read, 0),
            (Call::MotorOff, 1),
            (Call::Free, 0),
        ],
        u32::MAX,
    );
}
