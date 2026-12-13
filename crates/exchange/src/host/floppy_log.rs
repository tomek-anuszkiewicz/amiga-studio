//! Append desktop floppy reports and timing warnings on a host I/O thread.

use crate::commands::{FloppyLogEntry, FrontendEvent, HostEvent, StorageFailure};
use crate::shared::queues::{EventSender, Wake};
use async_channel::{Receiver, Sender};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

impl EventSender {
    fn send_storage_failure(&self, failure: StorageFailure, wake: &Wake) {
        let Ok(mut boxes) = self.0.mailboxes.lock() else {
            return;
        };
        boxes
            .events
            .push_back(HostEvent::Frontend(FrontendEvent::StorageFailure(failure)));
        drop(boxes);
        wake.request_repaint();
    }
}

pub struct Writer {
    pub(crate) queue: Sender<FloppyLogEntry>,
    pub(crate) task: LogTask,
}

impl Writer {
    pub(crate) fn new(directory: Option<PathBuf>, events: EventSender, wake: Wake) -> Self {
        let (queue, pending) = async_channel::unbounded();
        Self {
            queue,
            task: LogTask {
                waiting: Some(PendingWriter {
                    directory,
                    events,
                    wake,
                    pending,
                }),
                thread: None,
            },
        }
    }
}

pub struct LogTask {
    waiting: Option<PendingWriter>,
    thread: Option<JoinHandle<()>>,
}

impl LogTask {
    pub(crate) fn start_if_queued(&mut self) {
        if self
            .waiting
            .as_ref()
            .is_some_and(|writer| !writer.pending.is_empty())
        {
            self.thread = self.waiting.take().and_then(PendingWriter::start);
        }
    }

    pub(crate) fn finish(mut self) {
        self.start_if_queued();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct PendingWriter {
    directory: Option<PathBuf>,
    events: EventSender,
    wake: Wake,
    pending: Receiver<FloppyLogEntry>,
}

impl PendingWriter {
    fn start(self) -> Option<JoinHandle<()>> {
        let events = self.events.clone();
        let wake = self.wake.clone();
        match thread::Builder::new()
            .name("floppy-error-log".into())
            .spawn(move || self.run())
        {
            Ok(thread) => Some(thread),
            Err(cause) => {
                let problem = StorageFailure::unpublished(
                    "Write floppy error log",
                    format!("Could not start the log writer: {cause}"),
                );
                events.send_storage_failure(problem, &wake);
                None
            }
        }
    }

    fn run(self) {
        while let Ok(entry) = self.pending.recv_blocking() {
            if let Err(cause) = append(self.directory.as_deref(), &entry) {
                let (drive, medium) = match entry {
                    FloppyLogEntry::Failure(failure) => (failure.drive, failure.medium),
                    FloppyLogEntry::ClockWarning { drive, .. } => (Some(drive), None),
                };
                let problem = StorageFailure {
                    drive,
                    medium,
                    ..StorageFailure::unpublished("Write floppy error log", cause)
                };
                self.events.send_storage_failure(problem, &self.wake);
            }
        }
    }
}

fn append(directory: Option<&Path>, record: &FloppyLogEntry) -> Result<(), String> {
    let directory = directory.ok_or("The per-user application data directory is unavailable")?;
    let path = directory.join("floppy-errors.log");
    let write = || -> io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        let entry = match record {
            FloppyLogEntry::Failure(failure) => format_failure(failure),
            FloppyLogEntry::ClockWarning { drive, message } => {
                format!("Warning | DF{drive} | {}\n", message.escape_debug())
            }
        };
        file.write_all(entry.as_bytes())
    };
    write().map_err(|error| format!("{}: {error}", path.display()))
}

fn format_failure(failure: &StorageFailure) -> String {
    let drive = failure
        .drive
        .map_or(String::new(), |drive| format!(" | DF{drive}"));
    let disk = failure
        .medium
        .as_ref()
        .map_or(String::new(), |disk| format!(" | {}", disk.escape_debug()));
    format!(
        "{}{drive}{disk} | {} | {}\n",
        failure.operation.escape_debug(),
        failure.cause.escape_debug(),
        failure.outcome.label()
    )
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_floppy_log.rs"]
mod test_floppy_log;
