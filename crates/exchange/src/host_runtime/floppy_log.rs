//! Append desktop floppy error reports on a dedicated host I/O thread.

use super::{EventSender, Wake};
use crate::host_commands::StorageFailure;
use async_channel::{Receiver, Sender};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

pub(super) struct Writer {
    pub(super) queue: Sender<StorageFailure>,
    pub(super) task: LogTask,
}

impl Writer {
    pub(super) fn new(directory: Option<PathBuf>, events: EventSender, wake: Wake) -> Self {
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

pub(super) struct LogTask {
    waiting: Option<PendingWriter>,
    thread: Option<JoinHandle<()>>,
}

impl LogTask {
    pub(super) fn start_if_queued(&mut self) {
        if self
            .waiting
            .as_ref()
            .is_some_and(|writer| !writer.pending.is_empty())
        {
            self.thread = self.waiting.take().and_then(PendingWriter::start);
        }
    }

    pub(super) fn finish(mut self) {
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
    pending: Receiver<StorageFailure>,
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
        while let Ok(failure) = self.pending.recv_blocking() {
            if let Err(cause) = append(self.directory.as_deref(), &failure) {
                let problem = StorageFailure {
                    drive: failure.drive,
                    medium: failure.medium,
                    ..StorageFailure::unpublished("Write floppy error log", cause)
                };
                self.events.send_storage_failure(problem, &self.wake);
            }
        }
    }
}

fn append(directory: Option<&Path>, failure: &StorageFailure) -> Result<(), String> {
    let directory = directory.ok_or("The per-user application data directory is unavailable")?;
    let path = directory.join("floppy-errors.log");
    let write = || -> io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        let drive = failure
            .drive
            .map_or(String::new(), |drive| format!(" | DF{drive}"));
        let disk = failure
            .medium
            .as_ref()
            .map_or(String::new(), |disk| format!(" | {}", disk.escape_debug()));
        let entry = format!(
            "{}{drive}{disk} | {} | {}\n",
            failure.operation.escape_debug(),
            failure.cause.escape_debug(),
            failure.outcome.label()
        );
        file.write_all(entry.as_bytes())
    };
    write().map_err(|error| format!("{}: {error}", path.display()))
}
