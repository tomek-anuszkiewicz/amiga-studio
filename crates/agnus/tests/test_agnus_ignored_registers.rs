mod common;

use agnus::{Agnus, AgnusModel};
use common::TestChipRam;

#[test]
fn refresh_test_address_and_dummy_copper_fetch_do_not_inject_engine_work() {
    for model in [AgnusModel::OcsPal8371, AgnusModel::OcsNtsc8370] {
        let mut agnus = Agnus::new(model);
        let mut step_ram_agnus = TestChipRam::default();
        agnus.copper.cop1lc = 0x2000;
        agnus.copper.cop_pc = 0x2040;
        let mut control = agnus.clone();
        let mut control_ram = TestChipRam::default();
        assert!(agnus.set_refptr(0xffff));
        assert!(agnus.set_copins(0x0180));
        for _ in 0..8 {
            step_ram_agnus.next_cck();
            agnus.step_cck(&mut step_ram_agnus);
            control_ram.next_cck();
            control.step_cck(&mut control_ram);
        }
        // HRM Appendix A: REFPTR is a DRAM refresh test address; COPINS names
        // a dummy instruction fetch. Neither is a Copper injection interface.
        assert_eq!(agnus, control);
    }
}
