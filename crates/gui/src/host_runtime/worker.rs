//! Schedule the machine owner and publish its results to the host exchange.

use super::{SharedHost, HOST_RETRY_DELAY};
#[cfg(target_arch = "wasm32")]
use crate::host_commands::HostRequest;
use crate::host_commands::{HostCommand, HostReply, HOST_QUEUE_CAPACITY};
use crate::host_owner::MachineOwner;
use std::sync::atomic::Ordering;
use std::sync::TryLockError;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_host_runtime_storage_notification.rs"]
mod test_host_runtime_storage_notification;

pub(super) struct WorkerLoop {
    owner: MachineOwner,
    pending_reply: Option<HostReply>,
    processed_control: Option<u64>,
    #[cfg(target_arch = "wasm32")]
    pending_request: Option<HostRequest>,
    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    last_quick_restore: Option<Result<String, String>>,
}

pub(super) enum WorkerWait {
    Event,
    Delay(std::time::Duration),
    Stop,
}

impl WorkerLoop {
    pub(super) fn new(owner: MachineOwner) -> Self {
        Self {
            owner,
            pending_reply: None,
            processed_control: None,
            #[cfg(target_arch = "wasm32")]
            pending_request: None,
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            last_quick_restore: None,
        }
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(super) fn observe_browser_owner(&self, quick_restore: bool) -> Result<String, String> {
        if quick_restore {
            return self
                .last_quick_restore
                .clone()
                .unwrap_or_else(|| Err("No progress restore has completed".into()));
        }
        super::browser_owner_observation::capture(&self.owner)
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(super) fn arm_emulation_failure(&mut self) {
        self.owner.arm_emulation_failure();
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn set_game_overlap(&mut self, overlapping: bool) {
        self.owner.set_game_overlap(overlapping);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn battery(&self) -> rtc::RtcBattery {
        self.owner.status().battery
    }

    pub(super) fn tick(
        &mut self,
        shared: &SharedHost,
        now: f64,
        elapsed: impl Fn() -> f64,
    ) -> (bool, WorkerWait) {
        if shared.stop.load(Ordering::Acquire) {
            return (false, WorkerWait::Stop);
        }
        let previous = self.owner.status();
        let Self {
            owner,
            pending_reply,
            processed_control,
            #[cfg(target_arch = "wasm32")]
            pending_request,
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            last_quick_restore,
        } = self;
        let mut notify = false;
        let mut contended = false;
        for _ in 0..HOST_QUEUE_CAPACITY {
            if shared.stop.load(Ordering::Acquire) {
                break;
            }
            let request = match shared.mailboxes.try_lock() {
                Ok(mut mailboxes) => {
                    if let Some(reply) = pending_reply.take() {
                        if mailboxes.replies.len() == HOST_QUEUE_CAPACITY {
                            *pending_reply = Some(reply);
                            break;
                        }
                        mailboxes.replies.push_back(reply);
                        notify = true;
                    }
                    if owner.status().shutdown {
                        break;
                    }
                    if mailboxes.replies.len() == HOST_QUEUE_CAPACITY {
                        break;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let request = mailboxes.commands.pop_front();
                    #[cfg(target_arch = "wasm32")]
                    let request = pending_request
                        .take()
                        .or_else(|| mailboxes.commands.pop_front());
                    request
                }
                Err(TryLockError::WouldBlock) => {
                    contended = true;
                    break;
                }
                Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
            };
            let Some(request) = request else {
                break;
            };
            #[cfg(target_arch = "wasm32")]
            if request.generation == owner.status().generation
                && !owner.prepare_disk_command(&request.command)
            {
                *pending_request = Some(request);
                break;
            }
            let releases_input = matches!(
                &request.command,
                HostCommand::Pause
                    | HostCommand::PauseForNavigation
                    | HostCommand::SuspendForStorage
            );
            #[cfg(not(target_arch = "wasm32"))]
            let releases_input = releases_input
                || matches!(&request.command, HostCommand::SwitchView(view) if *view != owner.status().view);
            if releases_input {
                *processed_control = Some(request.id);
            }
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            let quick_restore = matches!(
                &request.command,
                HostCommand::QuickLoad { .. }
                    | HostCommand::RestorePlayer { .. }
                    | HostCommand::LoadPlayerQuick { .. }
            );
            let reply = owner.execute(request);
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            if quick_restore && reply.value.is_ok() {
                *last_quick_restore = Some(super::browser_owner_observation::capture(owner));
            }
            *pending_reply = Some(reply);
            #[cfg(target_arch = "wasm32")]
            owner.clear_disk_reads();
        }
        match shared.mailboxes.try_lock() {
            Ok(mut mailboxes) => {
                let status = owner.status();
                if previous.generation != status.generation
                    || mailboxes.input_generation != status.generation
                    || mailboxes.input_barrier.is_some()
                    || !status.gameplay_enabled()
                {
                    mailboxes.input.clear();
                } else {
                    while let Some(event) = mailboxes.input.pop() {
                        owner.collect_input(event);
                    }
                }
            }
            Err(TryLockError::WouldBlock) => contended = true,
            Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
        }
        #[cfg(not(target_arch = "wasm32"))]
        owner.advance(now, &elapsed);
        #[cfg(target_arch = "wasm32")]
        if pending_request.is_none() {
            owner.advance(now, &elapsed);
        }
        match shared.mailboxes.try_lock() {
            Ok(mut mailboxes) => {
                match owner.publish(&shared.video) {
                    Ok(published) => notify |= published,
                    Err(_) => return Self::fail(shared),
                }
                let status = owner.status();
                if mailboxes.status.generation != status.generation {
                    mailboxes.mapping.release();
                    mailboxes.input.clear();
                    mailboxes.input_generation = status.generation;
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        mailboxes.gamepads_started_at = std::time::SystemTime::now();
                    }
                }
                let control_complete = mailboxes.input_barrier == *processed_control;
                #[cfg(not(target_arch = "wasm32"))]
                let control_complete = control_complete && !status.switch_pending;
                if control_complete {
                    mailboxes.input_barrier = None;
                }
                // Publication can be retried in a later tick after contention.
                // Wake the GUI when any queued replies become visible.
                notify |= mailboxes
                    .replies
                    .back()
                    .is_some_and(|reply| reply.status.revision > mailboxes.status.revision);
                notify |= mailboxes.status.drive_reset_sequence != status.drive_reset_sequence
                    || mailboxes.status.drives != status.drives;
                notify |= mailboxes.publish_status(status, owner);
            }
            Err(TryLockError::WouldBlock) => contended = true,
            Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
        }
        let status = owner.status();
        notify |= previous.running != status.running;
        #[cfg(not(target_arch = "wasm32"))]
        {
            notify |= previous.view_epoch != status.view_epoch
                || previous.switch_pending != status.switch_pending;
        }
        if owner.status().shutdown && pending_reply.is_none() {
            return (notify, WorkerWait::Stop);
        }
        #[cfg(target_arch = "wasm32")]
        if pending_request.is_some() && !contended {
            return (notify, WorkerWait::Event);
        }
        let wait = if contended {
            WorkerWait::Delay(HOST_RETRY_DELAY)
        } else if pending_reply.is_some() {
            WorkerWait::Event
        } else if let Some(delay) = owner.next_delay(now + elapsed()) {
            WorkerWait::Delay(delay)
        } else {
            WorkerWait::Event
        };
        (notify, wait)
    }

    fn fail(shared: &SharedHost) -> (bool, WorkerWait) {
        shared.failure.mark_failed();
        (true, WorkerWait::Stop)
    }
}
