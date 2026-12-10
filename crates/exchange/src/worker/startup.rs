//! Construct the machine on its emulation worker.

use super::machine::MachineOwner;
use crate::shared::startup::Startup;

impl Startup {
    pub(in crate::worker) fn build(self) -> Result<MachineOwner, String> {
        #[cfg(all(test, not(target_arch = "wasm32")))]
        if let Some(owner) = self.prepared {
            return owner
                .downcast::<MachineOwner>()
                .map(|owner| *owner)
                .map_err(|_| "Invalid prepared machine fixture".into());
        }

        #[cfg(all(windows, feature = "native-app-tests"))]
        if let Some((directory, cck)) = self.vigilante_checkpoint {
            return MachineOwner::for_vigilante_checkpoint(directory, cck);
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
        if let Some(fixture) = self.native_fixture {
            let (mut session, reports) = fixture.build(self.config)?;
            session.machine.rtc.supply_host_utc(self.utc);
            session.machine.rtc.load_battery(self.battery.into_core());
            let mut owner = MachineOwner::from_debugger(session, self.view);
            for report in reports {
                owner.report_storage_failure(report);
            }
            return Ok(owner);
        }
        let (mut machine, sources) = if let Some(boot) = self.boot {
            let prepared = boot.into_core().prepare()?;
            (prepared.machine, prepared.sources)
        } else {
            (
                Box::new(machine_loop::A500Machine::new(self.config.into_core())),
                Default::default(),
            )
        };
        machine.rtc.supply_host_utc(self.utc);
        machine.rtc.load_battery(self.battery.into_core());
        let mut owner = MachineOwner::new(
            machine,
            #[cfg(not(target_arch = "wasm32"))]
            self.view,
        );
        owner.set_startup_sources(sources);
        Ok(owner)
    }
}
