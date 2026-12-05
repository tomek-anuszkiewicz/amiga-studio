//! Hold a real native file commit acknowledgement for a desktop integration test.

use super::{commit_file, BoundAdf, FloppyRecording};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::task::Poll;

#[derive(Debug)]
struct WriteDelay {
    path: PathBuf,
    commits: AtomicUsize,
    released: AtomicBool,
}

static WRITE_DELAY: OnceLock<WriteDelay> = OnceLock::new();

/// Controls the acknowledgement for the integration test's own ADF path.
#[derive(Debug)]
pub struct DelayedAdfAcknowledgement(&'static WriteDelay);

/// Arms one ADF path in this test process before its owner starts writing.
pub fn delay_native_adf_acknowledgement(path: &Path) -> io::Result<DelayedAdfAcknowledgement> {
    let path = path.canonicalize()?;
    WRITE_DELAY
        .set(WriteDelay {
            path,
            commits: AtomicUsize::new(0),
            released: AtomicBool::new(false),
        })
        .map_err(|_| io::Error::other("This process already has an ADF acknowledgement fixture"))?;
    WRITE_DELAY
        .get()
        .map(DelayedAdfAcknowledgement)
        .ok_or_else(|| io::Error::other("The ADF acknowledgement fixture was not armed"))
}

impl DelayedAdfAcknowledgement {
    pub fn commits(&self) -> usize {
        self.0.commits.load(Ordering::Acquire)
    }

    pub fn release(&self) {
        self.0.released.store(true, Ordering::Release);
    }
}

impl Drop for DelayedAdfAcknowledgement {
    fn drop(&mut self) {
        self.release();
    }
}

pub(super) fn commit(
    binding: &mut BoundAdf,
    recording: &FloppyRecording,
) -> Poll<Result<Vec<u8>, String>> {
    let Some(delay) = WRITE_DELAY.get().filter(|delay| delay.path == binding.path) else {
        return Poll::Ready(commit_file(binding, recording));
    };
    let result = binding.delayed_result.take().unwrap_or_else(|| {
        let result = commit_file(binding, recording);
        delay.commits.fetch_add(1, Ordering::Release);
        result
    });
    if delay.released.load(Ordering::Acquire) {
        Poll::Ready(result)
    } else {
        binding.delayed_result = Some(result);
        Poll::Pending
    }
}
