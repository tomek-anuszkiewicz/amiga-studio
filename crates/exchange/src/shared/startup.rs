//! Detached values that initialize one worker.
#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
use super::queues::ExecutionGate;
use crate::commands::HostStatus;

#[derive(Debug, Default)]
pub struct Startup {
    pub config: crate::machine_config::MachineConfig,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub native_fixture: Option<crate::test_support::NativeFixture>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub execution_gate: Option<ExecutionGate>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub recording_delivery: Option<super::queues::RecordingDelivery>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub adf_trace: Option<super::queues::AdfTrace>,
    pub utc: i64,
    pub battery: crate::rtc_battery::RtcBattery,
    pub boot: Option<crate::media::MachineSetup>,
    pub disk_bindings:
        [Option<crate::media::DiskBinding>; crate::machine_config::FLOPPY_DRIVE_COUNT],
    #[cfg(all(
        not(target_arch = "wasm32"),
        any(test, feature = "native-test-observation")
    ))]
    pub(crate) prepared: Option<Box<dyn std::any::Any + Send>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub view: crate::commands::ViewMode,
    #[cfg(not(target_arch = "wasm32"))]
    pub floppy_log_directory: Option<Option<std::path::PathBuf>>,
    #[cfg(all(windows, feature = "native-app-tests"))]
    pub vigilante_checkpoint: Option<(std::path::PathBuf, u64)>,
}

impl Startup {
    #[cfg(all(windows, feature = "native-app-tests"))]
    pub fn for_vigilante_checkpoint(
        directory: std::path::PathBuf,
        cck: u64,
        boot: crate::media::MachineSetup,
    ) -> Self {
        Self {
            view: crate::commands::ViewMode::ScreenOnly,
            vigilante_checkpoint: Some((directory, cck)),
            boot: Some(boot),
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
            drive_reset_sequence: 0,
            drives: [crate::commands::DriveStatus {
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
}
