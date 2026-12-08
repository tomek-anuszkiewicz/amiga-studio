//! Host image ownership exchange, independent of GUI and machine execution APIs.
//! The machine draws in one allocation. Two reusable exchange slots can hold
//! a completed candidate, a published image or an image being converted.

use machine_loop::denise::frame_builder::allocate_exchange_buffer;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError};

/// The first interlaced field awaiting a consecutive complementary parity.
#[derive(Debug, Default)]
pub(crate) struct InterlacedPair {
    first: Option<(u64, u64, bool)>,
}

impl InterlacedPair {
    pub fn finish(&mut self, field_number: u64, layout: u64, odd: bool) -> bool {
        if self.first == Some((field_number.wrapping_sub(1), layout, !odd)) {
            self.first = None;
            true
        } else {
            self.first = Some((field_number, layout, odd));
            false
        }
    }
}

/// Geometry and timeline belonging to one complete or debugger-stopped image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameInfo {
    pub width: usize,
    pub height: usize,
    pub row_stride: usize,
    pub field_number: u64,
    pub publication: u64,
    pub cck: u64,
    pub generation: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub view_epoch: u64,
    pub request_id: Option<u64>,
    pub interlaced: bool,
    pub field_odd: bool,
    pub complete: bool,
}

impl FrameInfo {
    fn visible_storage_len(self, capacity: usize) -> Option<usize> {
        if self.width == 0 || self.height == 0 || self.width > self.row_stride {
            return None;
        }
        self.height
            .checked_mul(self.row_stride)
            .filter(|length| *length <= capacity)
    }
}

#[derive(Debug)]
struct Slots {
    pixels: [Arc<Box<[u32]>>; 2],
    // Unused NTSC rows only need synchronization after a generation or layout change.
    contents: [Option<(u64, u64)>; 2],
    ready: std::collections::VecDeque<(usize, FrameInfo)>,
    candidate: Option<(usize, FrameInfo)>,
    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    last_publication: Option<FrameInfo>,
    last_write: usize,
}

/// A failed exchange is a host runtime error, not a guest execution exception.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoExchangeError {
    InvalidFrame,
    PoisonedStorage,
}

impl std::fmt::Display for VideoExchangeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InvalidFrame => "Invalid host video frame or storage capacity",
            Self::PoisonedStorage => "Host video storage was poisoned",
        })
    }
}

impl std::error::Error for VideoExchangeError {}

/// How a queued picture relates to the latest status the GUI has accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureChoice {
    Accept,
    Discard,
    Wait,
}

#[derive(Debug)]
pub(crate) struct RawFrame {
    pub(crate) info: FrameInfo,
    pixels: Arc<Box<[u32]>>,
    length: usize,
}

impl RawFrame {
    pub(crate) fn pixels(&self) -> &[u32] {
        &self.pixels[..self.length]
    }
}

/// One machine writer and one GUI reader. The slot lock protects selection
/// and metadata. The reader keeps a shared allocation after releasing the lock.
#[derive(Debug)]
pub(crate) struct VideoExchange {
    slots: Mutex<Slots>,
    writer_contended: AtomicBool,
}

impl VideoExchange {
    pub fn new(spare: Vec<u32>) -> Self {
        Self {
            writer_contended: AtomicBool::new(false),
            slots: Mutex::new(Slots {
                pixels: [
                    allocate_exchange_buffer(spare.clone()),
                    allocate_exchange_buffer(spare),
                ],
                contents: [None; 2],
                ready: std::collections::VecDeque::with_capacity(2),
                candidate: None,
                #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
                last_publication: None,
                last_write: 1,
            }),
        }
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(crate) fn observe_publication(&self) -> Result<(usize, Option<FrameInfo>), String> {
        let slots = self
            .slots
            .lock()
            .map_err(|_| "Picture storage is poisoned".to_string())?;
        Ok((slots.ready.len(), slots.last_publication))
    }

    pub(crate) fn take_writer_contention(&self) -> bool {
        self.writer_contended.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn can_stage(&self) -> Result<bool, VideoExchangeError> {
        let slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(TryLockError::WouldBlock) => {
                self.writer_contended.store(true, Ordering::Release);
                return Ok(false);
            }
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        Ok((0..2).any(|i| {
            !slots.ready.iter().any(|(slot, _)| *slot == i)
                && Arc::strong_count(&slots.pixels[i]) == 1
        }))
    }

    /// Captures a complete picture or stopped inspection without notifying the GUI.
    /// An unread publication reserves its slot. A reader keeps its allocation
    /// immutable through its own reference after dequeuing it.
    pub fn try_stage(
        &self,
        info: FrameInfo,
        layout: u64,
        prepare: impl FnOnce(&mut Arc<Box<[u32]>>, bool) -> bool,
    ) -> Result<bool, VideoExchangeError> {
        let mut slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(TryLockError::WouldBlock) => {
                self.writer_contended.store(true, Ordering::Release);
                return Ok(false);
            }
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        let preferred = 1 - slots.last_write;
        let Some(index) = [preferred, 1 - preferred].into_iter().find(|&index| {
            !slots.ready.iter().any(|(ready, _)| *ready == index)
                && Arc::strong_count(&slots.pixels[index]) == 1
        }) else {
            return Ok(false);
        };
        if info
            .visible_storage_len(slots.pixels[index].len())
            .is_none()
        {
            return Err(VideoExchangeError::InvalidFrame);
        }
        let contents = (info.generation, layout);
        let tail_matches = slots.contents[index] == Some(contents);
        if slots
            .candidate
            .is_some_and(|(candidate, _)| candidate == index)
        {
            slots.candidate = None;
        }
        if !prepare(&mut slots.pixels[index], tail_matches)
            || info
                .visible_storage_len(slots.pixels[index].len())
                .is_none()
        {
            slots.contents[index] = None;
            return Err(VideoExchangeError::InvalidFrame);
        }
        slots.contents[index] = Some(contents);
        slots.candidate = Some((index, info));
        slots.last_write = index;
        Ok(true)
    }

    /// Discards the unpublished candidate when the timeline or layout changes.
    /// An active reader continues using its own immutable claim.
    pub(crate) fn try_invalidate(&self) -> Result<bool, VideoExchangeError> {
        let mut slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(TryLockError::WouldBlock) => {
                self.writer_contended.store(true, Ordering::Release);
                return Ok(false);
            }
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        slots.candidate = None;
        Ok(true)
    }

    /// Selects the newest compatible candidate once. None asks the caller to
    /// retry contention; false means there was no new picture for this slot.
    pub fn try_present(
        &self,
        generation: u64,
        layout: u64,
        publication: u64,
    ) -> Result<Option<bool>, VideoExchangeError> {
        let mut slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(TryLockError::WouldBlock) => {
                self.writer_contended.store(true, Ordering::Release);
                return Ok(None);
            }
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        let Some((index, mut info)) = slots.candidate.take() else {
            return Ok(Some(false));
        };
        if slots.contents[index] != Some((generation, layout)) {
            return Ok(Some(false));
        }
        info.publication = publication;
        #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
        {
            slots.last_publication = Some(info);
        }
        slots.ready.push_back((index, info));
        Ok(Some(true))
    }

    pub(crate) fn take(
        &self,
        mut choose: impl FnMut(FrameInfo) -> PictureChoice,
        newest: bool,
        retry: impl FnOnce(),
    ) -> Result<(Option<RawFrame>, bool), VideoExchangeError> {
        let mut slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(TryLockError::WouldBlock) => {
                retry();
                return Ok((None, false));
            }
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        let mut selected = None;
        let mut released = false;
        slots.ready.retain(|&(index, info)| match choose(info) {
            PictureChoice::Discard => {
                released = true;
                false
            }
            PictureChoice::Wait => true,
            PictureChoice::Accept if newest || selected.is_none() => {
                released |= selected.replace((index, info)).is_some();
                false
            }
            PictureChoice::Accept => true,
        });
        let Some((index, info)) = selected else {
            return Ok((None, released));
        };
        let pixels = Arc::clone(&slots.pixels[index]);
        let length = info
            .visible_storage_len(pixels.len())
            .ok_or(VideoExchangeError::InvalidFrame)?;
        Ok((
            Some(RawFrame {
                info,
                pixels,
                length,
            }),
            released,
        ))
    }
}
