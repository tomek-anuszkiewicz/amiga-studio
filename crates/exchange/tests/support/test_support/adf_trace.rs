//! Observe a native media operation on either side of Exchange.

use crate::host_commands::{DriveStatus, HostRequest};
use crate::host_media::PreparedAdfs;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug)]
pub enum AdfObservation {
    ReplacementReady {
        request: u64,
        generation: u64,
        drive: usize,
        status: DriveStatus,
    },
    BeforeRead {
        request: u64,
        generation: u64,
    },
    Image {
        request: u64,
        generation: u64,
        drive: usize,
        disk: Option<String>,
        bytes: Vec<u8>,
    },
    Reply {
        request: u64,
        accepted: bool,
    },
}

#[derive(Debug, Default)]
struct Trace {
    observed: Vec<AdfObservation>,
    hold: bool,
    waiting: bool,
}

#[derive(Debug, Default, Clone)]
pub struct AdfTrace(Arc<(Mutex<Trace>, Condvar)>);

impl AdfTrace {
    pub fn hold_next_read(&self) {
        if let Ok(mut state) = self.0 .0.lock() {
            state.hold = true;
        }
    }

    pub fn read_is_held(&self) -> bool {
        self.0 .0.lock().is_ok_and(|state| state.waiting)
    }

    pub fn release_read(&self) {
        if let Ok(mut state) = self.0 .0.lock() {
            state.hold = false;
            self.0 .1.notify_one();
        }
    }

    pub fn take(&self) -> Vec<AdfObservation> {
        self.0 .0.lock().map_or_else(
            |_| Vec::new(),
            |mut state| std::mem::take(&mut state.observed),
        )
    }

    pub(in crate::host_runtime) fn record(&self, event: AdfObservation) {
        if let Ok(mut state) = self.0 .0.lock() {
            state.observed.push(event);
        }
    }

    pub(in crate::host_runtime) fn before_read(&self, request: u64, generation: u64) {
        if let Ok(mut state) = self.0 .0.lock() {
            state.observed.push(AdfObservation::BeforeRead {
                request,
                generation,
            });
            state.waiting = state.hold;
            if let Ok(mut state) = self.0 .1.wait_while(state, |state| state.hold) {
                state.waiting = false;
            }
        }
    }

    pub(in crate::host_runtime) fn ingress(
        &self,
        request: &HostRequest,
        prepared: &Result<PreparedAdfs, String>,
    ) -> bool {
        let Ok(prepared) = prepared else {
            return false;
        };
        let mut recorded = false;
        for (drive, image) in prepared.drives.iter().enumerate() {
            let Some(image) = image else { continue };
            self.record(AdfObservation::Image {
                request: request.id,
                generation: request.generation,
                drive,
                disk: image.disk_id.clone(),
                bytes: image.bytes.clone(),
            });
            recorded = true;
        }
        recorded
    }
}
