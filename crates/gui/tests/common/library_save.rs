use save_state::launch::{DeviceKind, MachineSetup};
use save_state::SaveState;

pub fn prepared_save(game_id: &str, rom: Vec<u8>, d7: u32) -> SaveState {
    let mut prepared = MachineSetup {
        config: config::A500Config::default(),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true, false, false, false],
        rom,
        disks: Default::default(),
    }
    .prepare()
    .unwrap();
    prepared.machine.cpu.state.set_d_long(7, d7);
    let mut save = SaveState::capture(&prepared.machine, &prepared.sources).unwrap();
    save.header.association.game_id = Some(game_id.to_owned());
    save
}
