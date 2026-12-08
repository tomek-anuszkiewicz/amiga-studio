//! Detached startup values and worker-side machine construction.
#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
use super::ExecutionGate;
use super::{HostStatus, MachineOwner};

#[derive(Debug, Default)]
pub struct Startup {
    pub config: crate::machine_config::MachineConfig,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub native_fixture: Option<crate::test_support::NativeFixture>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub execution_gate: Option<ExecutionGate>,
    pub utc: i64,
    pub battery: crate::rtc_battery::RtcBattery,
    pub boot: Option<crate::media::MachineSetup>,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) prepared: Option<Box<MachineOwner>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub view: crate::host_commands::ViewMode,
    #[cfg(not(target_arch = "wasm32"))]
    pub floppy_log_directory: Option<Option<std::path::PathBuf>>,
    #[cfg(all(windows, feature = "native-app-tests"))]
    pub vigilante_checkpoint: Option<(std::path::PathBuf, u64)>,
}

impl Startup {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn from_owner(owner: MachineOwner) -> Self {
        Self {
            prepared: Some(Box::new(owner)),
            ..Default::default()
        }
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub fn with_native_fixture(mut self, fixture: crate::test_support::NativeFixture) -> Self {
        self.native_fixture = Some(fixture);
        self
    }

    #[cfg(all(windows, feature = "native-app-tests"))]
    pub fn for_vigilante_checkpoint(directory: std::path::PathBuf, cck: u64) -> Self {
        Self {
            view: crate::host_commands::ViewMode::ScreenOnly,
            vigilante_checkpoint: Some((directory, cck)),
            ..Self::default()
        }
    }

    /// Initial presentation values while the first owner status is in transit.
    pub fn initial_status(&self) -> HostStatus {
        HostStatus {
            generation: 0,
            revision: 0,
            cck: 0,
            field_number: 0,
            publication: 0,
            #[cfg(not(target_arch = "wasm32"))]
            view: self.view,
            #[cfg(not(target_arch = "wasm32"))]
            view_epoch: 0,
            #[cfg(not(target_arch = "wasm32"))]
            switch_pending: false,
            running: false,
            continuous_run: false,
            pause_pending: false,
            manually_paused: false,
            speed: 1.0,
            fps: 0.0,
            input_deliveries: 0,
            last_input_cck: 0,
            input_poll_seconds: 0.0,
            #[cfg(feature = "fps-benchmark")]
            fps_peak_ready: false,
            battery: self.battery,
            rtc_time: self.utc,
            shutdown: false,
            halted: false,
            stopped: false,
            storage_exhausted: false,
            drive_reset_sequence: 0,
            drives: [crate::host_commands::DriveStatus {
                connected: false,
                inserted: false,
                read_only: false,
                write_source: false,
                write_access: false,
                write_failed: false,
                activity_sequence: 0,
            }; crate::machine_config::FLOPPY_DRIVE_COUNT],
            ports: [
                crate::machine_config::DeviceKind::Mouse,
                crate::machine_config::DeviceKind::Joystick,
            ],
            has_quicksave: false,
        }
    }

    pub(super) fn build(self) -> Result<MachineOwner, String> {
        #[cfg(all(test, not(target_arch = "wasm32")))]
        if let Some(owner) = self.prepared {
            return Ok(*owner);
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
