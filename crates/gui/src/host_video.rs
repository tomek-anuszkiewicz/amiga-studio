//! Host image ownership exchange, independent of GUI and machine execution APIs.
//! The machine draws in one allocation. Two reusable exchange slots can hold
//! a completed candidate, a published image or an image being converted.

use machine_loop::denise::frame_builder::allocate_exchange_buffer;
use std::sync::{Arc, Mutex, TryLockError};

/// The first interlaced field awaiting a consecutive complementary parity.
#[derive(Debug, Default)]
pub struct InterlacedPair {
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
    ready: Option<(usize, FrameInfo)>,
    candidate: Option<(usize, FrameInfo)>,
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

/// Whether a consumer released storage, including an obsolete timeline image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoRead<T> {
    Pending,
    Discarded,
    Frame(T),
}

/// One machine writer and one GUI reader. The slot lock protects selection
/// and metadata. The reader keeps a shared allocation after releasing the lock.
#[derive(Debug)]
pub struct VideoExchange {
    slots: Mutex<Slots>,
    reader: Mutex<()>,
}

impl VideoExchange {
    pub fn new(spare: Vec<u32>) -> Self {
        Self {
            slots: Mutex::new(Slots {
                pixels: [
                    allocate_exchange_buffer(spare.clone()),
                    allocate_exchange_buffer(spare),
                ],
                contents: [None; 2],
                ready: None,
                candidate: None,
                last_write: 1,
            }),
            reader: Mutex::new(()),
        }
    }

    /// Captures a complete picture or stopped inspection without notifying the GUI.
    /// An unread publication can be reclaimed only under the slot lock. A
    /// reader's allocation always has another strong reference until conversion ends.
    pub fn try_stage(
        &self,
        info: FrameInfo,
        layout: u64,
        prepare: impl FnOnce(&mut Arc<Box<[u32]>>, bool) -> bool,
    ) -> Result<bool, VideoExchangeError> {
        let mut slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        let preferred = slots.ready.map_or(1 - slots.last_write, |(i, _)| 1 - i);
        let Some(index) = [preferred, 1 - preferred]
            .into_iter()
            .find(|&index| Arc::strong_count(&slots.pixels[index]) == 1)
        else {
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
        if slots.ready.is_some_and(|(ready, _)| ready == index) {
            slots.ready = None;
        }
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

    /// Drops unread and staged images when the receiver changes timeline or layout.
    /// An active reader continues using its own immutable claim.
    pub(crate) fn try_invalidate(&self) -> Result<bool, VideoExchangeError> {
        let mut slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        slots.ready = None;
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
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        let Some((index, mut info)) = slots.candidate.take() else {
            return Ok(Some(false));
        };
        if slots.contents[index] != Some((generation, layout)) {
            return Ok(Some(false));
        }
        info.publication = publication;
        slots.ready = Some((index, info));
        Ok(Some(true))
    }

    pub fn try_consume<T>(
        &self,
        generation: u64,
        read: impl FnOnce(FrameInfo, &[u32]) -> T,
    ) -> Result<VideoRead<T>, VideoExchangeError> {
        let _reader = match self.reader.try_lock() {
            Ok(claim) => claim,
            Err(TryLockError::WouldBlock) => return Ok(VideoRead::Pending),
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        let mut slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(TryLockError::WouldBlock) => return Ok(VideoRead::Pending),
            Err(TryLockError::Poisoned(_)) => return Err(VideoExchangeError::PoisonedStorage),
        };
        let Some((index, info)) = slots.ready.take() else {
            return Ok(VideoRead::Pending);
        };
        if info.generation != generation {
            return Ok(VideoRead::Discarded);
        }
        let pixels = Arc::clone(&slots.pixels[index]);
        drop(slots);
        let length = info
            .visible_storage_len(pixels.len())
            .ok_or(VideoExchangeError::InvalidFrame)?;
        Ok(VideoRead::Frame(read(info, &pixels[..length])))
    }
}
