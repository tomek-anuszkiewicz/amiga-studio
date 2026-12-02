//! Filesystem notifications for one native library root.

use async_channel::{Receiver, Sender};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::Path;
use std::time::{Duration, Instant};

pub const REFRESH_DELAY: Duration = Duration::from_millis(80);
const WRITE_PROBE_PREFIX: &str = ".library-write-check-";

/// The watcher sends hints to one selected root. Each kind occupies one slot.
#[derive(Debug, Clone)]
pub struct LibraryNotifications {
    changed: Sender<()>,
    rescan: Sender<()>,
    error: Sender<String>,
}

impl LibraryNotifications {
    /// Returns whether the caller needs to wake the frontend.
    pub fn changed(&self) -> bool {
        self.changed.try_send(()).is_ok()
    }

    /// A root replacement or missed events need a new watch and a full scan.
    pub fn rescan(&self) -> bool {
        self.rescan.try_send(()).is_ok()
    }

    pub fn failed(&self, error: String) -> bool {
        let error_pending = self.error.try_send(error).is_ok();
        self.rescan() || error_pending
    }
}

#[derive(Debug)]
pub struct LibraryRefreshSchedule {
    sender: LibraryNotifications,
    changed: Receiver<()>,
    rescan: Receiver<()>,
    error: Receiver<String>,
    deadline: Option<Instant>,
    needs_rescan: bool,
}

impl Default for LibraryRefreshSchedule {
    fn default() -> Self {
        let (changed_tx, changed) = async_channel::bounded(1);
        let (rescan_tx, rescan) = async_channel::bounded(1);
        let (error_tx, error) = async_channel::bounded(1);
        Self {
            sender: LibraryNotifications {
                changed: changed_tx,
                rescan: rescan_tx,
                error: error_tx,
            },
            changed,
            rescan,
            error,
            deadline: None,
            needs_rescan: false,
        }
    }
}

impl LibraryRefreshSchedule {
    pub fn notifications(&self) -> LibraryNotifications {
        self.sender.clone()
    }

    /// Collects bounded hints. The first event sets the deadline even in a sustained burst.
    pub fn receive(&mut self, now: Instant) {
        let changed = self.changed.try_recv().is_ok();
        let rescan = self.rescan.try_recv().is_ok();
        if changed || rescan {
            self.deadline.get_or_insert(now + REFRESH_DELAY);
        }
        self.needs_rescan |= rescan;
    }

    pub fn take_error(&self) -> Option<String> {
        self.error.try_recv().ok()
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn needs_rescan(&self) -> bool {
        self.needs_rescan
    }

    /// At the deadline, returns whether the next discovery also needs to rebind.
    pub fn take_ready(&mut self, now: Instant) -> Option<bool> {
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.deadline = None;
            Some(std::mem::take(&mut self.needs_rescan))
        } else {
            None
        }
    }
}

#[derive(Debug)]
pub(super) struct Watch {
    watcher: Option<RecommendedWatcher>,
    warning: Option<String>,
    write_error: Option<String>,
}

impl Watch {
    pub(super) fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    pub(super) fn write_error(&self) -> Option<&str> {
        self.write_error.as_deref()
    }

    pub(super) fn close(mut self) {
        drop(self.watcher.take());
    }

    pub(super) fn attach(
        root: &Path,
        notifications: LibraryNotifications,
        ctx: egui::Context,
    ) -> Self {
        use notify::event::{AccessKind, AccessMode, MetadataKind, ModifyKind};
        use notify::EventKind;

        let write_error = tempfile::Builder::new()
            .prefix(WRITE_PROBE_PREFIX)
            .tempfile_in(root)
            .and_then(tempfile::NamedTempFile::close)
            .err()
            .map(|error| error.to_string());
        if matches!(RecommendedWatcher::kind(), notify::WatcherKind::PollWatcher) {
            return Self {
                watcher: None,
                warning: Some("This platform has no supported notification backend".into()),
                write_error,
            };
        }
        let watched = root.to_path_buf();
        let callback = move |result: notify::Result<notify::Event>| {
            let wake = match result {
                Err(error) => notifications.failed(error.to_string()),
                Ok(event) if event.need_rescan() => notifications.rescan(),
                Ok(event) if matches!(event.kind, EventKind::Access(kind) if kind != AccessKind::Close(AccessMode::Write)) => {
                    false
                }
                Ok(event)
                    if matches!(
                        event.kind,
                        EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime))
                    ) =>
                {
                    false
                }
                Ok(event) => {
                    let root_changed = event.paths.iter().any(|p| p == &watched)
                        && matches!(
                            event.kind,
                            EventKind::Any
                                | EventKind::Create(_)
                                | EventKind::Remove(_)
                                | EventKind::Modify(ModifyKind::Name(_) | ModifyKind::Metadata(_))
                        );
                    if root_changed {
                        notifications.rescan()
                    } else if event.paths.is_empty()
                        || event.paths.iter().any(|p| {
                            p.starts_with(&watched)
                                && !p.strip_prefix(&watched).ok().is_some_and(|relative| {
                                    relative.components().count() == 1
                                        && relative
                                            .as_os_str()
                                            .to_string_lossy()
                                            .starts_with(WRITE_PROBE_PREFIX)
                                })
                        })
                    {
                        notifications.changed()
                    } else {
                        false
                    }
                }
            };
            if wake {
                ctx.request_repaint();
            }
        };
        match notify::recommended_watcher(callback) {
            Ok(mut watcher) => {
                // A parent watch observes replacement even if the old root watch is lost.
                let parent_error = root
                    .parent()
                    .and_then(|parent| watcher.watch(parent, RecursiveMode::NonRecursive).err());
                let root_error = watcher.watch(root, RecursiveMode::Recursive).err();
                Self {
                    watcher: Some(watcher),
                    warning: root_error.or(parent_error).map(|error| error.to_string()),
                    write_error,
                }
            }
            Err(error) => Self {
                watcher: None,
                warning: Some(error.to_string()),
                write_error,
            },
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            blocking::unblock(move || drop(watcher)).detach();
        }
    }
}
