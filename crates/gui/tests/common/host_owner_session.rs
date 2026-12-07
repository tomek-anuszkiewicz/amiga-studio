#![allow(clippy::unwrap_used)]

use debugger::DebuggerSession;
use gui::host_commands::HostCommand;

pub fn session() -> Box<DebuggerSession> {
    let mut session = Box::new(DebuggerSession::new());
    session
        .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfc], true)
        .unwrap();

    session
}

pub fn invalid_rom_launch(size: usize) -> HostCommand {
    HostCommand::Launch {
        read_only: [true; 4],
        disk_files: Default::default(),
        setup: save_state::launch::MachineSetup {
            config: config::A500Config::default(),
            ports: [save_state::launch::DeviceKind::Disconnected; 2],
            drives: [false; 4],
            rom: vec![0; size],
            disks: [None, None, None, None],
        },
        association: save_state::SaveAssociation::default(),
        rom_name: None,
        disk_names: [None, None, None, None],
    }
}
