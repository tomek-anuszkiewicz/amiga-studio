#![cfg(not(target_arch = "wasm32"))]

use gui::library_refresh::watch::{LibraryRefreshSchedule, REFRESH_DELAY};
use std::time::{Duration, Instant};

#[test]
fn bursts_coalesce_and_overflow_keeps_its_reconciliation_request() {
    let start = Instant::now();
    let mut schedule = LibraryRefreshSchedule::default();
    let callback = schedule.notifications();
    assert!(callback.changed());
    for _ in 0..500 {
        assert!(!callback.changed());
    }
    schedule.receive(start);
    assert_eq!(schedule.deadline(), Some(start + REFRESH_DELAY));
    assert!(callback.changed());
    assert!(callback.rescan());
    let before_due = start + REFRESH_DELAY - Duration::from_millis(1);
    schedule.receive(before_due);
    assert!(schedule.needs_rescan());
    assert_eq!(schedule.take_ready(before_due), None);
    assert_eq!(schedule.take_ready(start + REFRESH_DELAY), Some(true));
    assert_eq!(schedule.take_ready(start + REFRESH_DELAY), None);

    assert!(callback.failed("backend stopped".into()));
    schedule.receive(start + REFRESH_DELAY);
    assert_eq!(schedule.take_error().as_deref(), Some("backend stopped"));
    assert_eq!(schedule.take_ready(start + 2 * REFRESH_DELAY), Some(true));
    assert_eq!(schedule.take_ready(start + 3 * REFRESH_DELAY), None);
}

#[test]
fn old_root_callbacks_cannot_schedule_work_after_rebinding() {
    let start = Instant::now();
    let old = LibraryRefreshSchedule::default();
    let old_callback = old.notifications();
    assert!(old_callback.changed());
    assert!(old_callback.rescan());
    drop(old);

    let mut current = LibraryRefreshSchedule::default();
    assert!(!old_callback.changed());
    assert!(!old_callback.rescan());
    assert!(!old_callback.failed("old root".into()));
    current.receive(start);
    assert_eq!(current.take_error(), None);
    assert_eq!(current.take_ready(start + REFRESH_DELAY), None);
    assert!(current.notifications().changed());
    current.receive(start);
    assert_eq!(current.take_ready(start + REFRESH_DELAY), Some(false));
}
