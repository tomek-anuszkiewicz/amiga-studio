use exchange::machine_config::{DeviceKind, MachineConfig};
use exchange::media::MachineSetup;
use exchange::save_metadata::SaveAssociation;
use exchange::test_support::TestSave;

pub fn prepared_save(game_id: &str, rom: Vec<u8>, d7: u32) -> TestSave {
    let setup = MachineSetup {
        config: MachineConfig::default(),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true, false, false, false],
        rom,
        disks: Default::default(),
    };
    let association = SaveAssociation {
        game_id: Some(game_id.to_owned()),
        ..Default::default()
    };
    TestSave::prepare(setup, association, d7).unwrap()
}
