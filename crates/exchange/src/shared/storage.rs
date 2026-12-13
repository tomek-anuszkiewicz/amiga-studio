//! Collect the host's detached source replies before a worker command installs anything.

use crate::commands::{MediaPrepared, MediaReadKind, ReadMedia};
use crate::machine_config::{VideoStandard, FLOPPY_DRIVE_COUNT};
use crate::media::DiskBindingId;
#[cfg(not(target_arch = "wasm32"))]
use crate::{commands::ReadRestoreRom, media::SourceImage};

#[derive(Debug)]
pub struct MediaPlan {
    pub(crate) request: u64,
    pub(crate) generation: u64,
    pub(crate) reads: Vec<ReadMedia>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) rom: Option<ReadRestoreRom>,
}

impl MediaPlan {
    pub(crate) fn new(request: u64, generation: u64) -> Self {
        Self {
            request,
            generation,
            reads: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            rom: None,
        }
    }

    pub(crate) fn read(
        &mut self,
        drive: usize,
        disk_id: String,
        video: VideoStandard,
        read_only: bool,
        kind: MediaReadKind,
        error_context: String,
    ) {
        self.reads.push(ReadMedia {
            request: self.request,
            generation: self.generation,
            drive,
            disk_id,
            video,
            read_only,
            kind,
            error_context,
        });
    }

    pub(crate) fn is_empty(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.rom.is_some() {
            return false;
        }
        self.reads.is_empty()
    }
}

#[derive(Debug, Default)]
pub struct PreparedMedia {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) rom: Option<SourceImage>,
    pub(crate) drives: [Option<MediaPrepared>; FLOPPY_DRIVE_COUNT],
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) relocations: Vec<MediaPrepared>,
}

pub struct PendingMedia {
    pub(crate) plan: MediaPlan,
    pub(crate) published: bool,
    replies: Vec<Option<MediaPrepared>>,
    #[cfg(not(target_arch = "wasm32"))]
    rom: Option<Result<SourceImage, String>>,
}

impl PendingMedia {
    pub(crate) fn new(plan: MediaPlan) -> Self {
        let replies = std::iter::repeat_with(|| None)
            .take(plan.reads.len())
            .collect();
        Self {
            plan,
            published: false,
            replies,
            #[cfg(not(target_arch = "wasm32"))]
            rom: None,
        }
    }

    pub(crate) fn key(&self) -> (u64, u64) {
        (self.plan.request, self.plan.generation)
    }

    pub(crate) fn accept(&mut self, reply: MediaPrepared) -> Option<DiskBindingId> {
        let slot = self
            .plan
            .reads
            .iter()
            .zip(&mut self.replies)
            .find_map(|(read, slot)| {
                (read.request == reply.request
                    && read.generation == reply.generation
                    && read.drive == reply.drive
                    && read.disk_id == reply.disk_id
                    && read.video == reply.video)
                    .then_some(slot)
            });
        if let Some(slot) = slot.filter(|slot| slot.is_none()) {
            *slot = Some(reply);
            None
        } else {
            reply.binding.map(|binding| binding.id).filter(|id| {
                !self.replies.iter().flatten().any(|existing| {
                    existing
                        .binding
                        .as_ref()
                        .is_some_and(|binding| binding.id == *id)
                })
            })
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn accept_rom(&mut self, reply: crate::commands::RestoreRomPrepared) {
        if self.plan.rom.is_some()
            && self.key() == (reply.request, reply.generation)
            && self.rom.is_none()
        {
            self.rom = Some(reply.rom);
        }
    }

    pub(crate) fn is_ready(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.plan.rom.is_some() && self.rom.is_none() {
            return false;
        }
        self.replies.iter().all(Option::is_some)
    }

    pub(crate) fn bindings(&self) -> impl Iterator<Item = DiskBindingId> + '_ {
        self.replies
            .iter()
            .flatten()
            .filter_map(|reply| reply.binding.as_ref().map(|binding| binding.id))
    }

    pub(crate) fn finish(self) -> Result<PreparedMedia, String> {
        let mut prepared = PreparedMedia::default();
        #[cfg(not(target_arch = "wasm32"))]
        {
            prepared.rom = self.rom.transpose()?;
        }
        for (read, reply) in self.plan.reads.into_iter().zip(self.replies) {
            let reply = reply.ok_or("A disk preparation reply is missing")?;
            #[cfg(not(target_arch = "wasm32"))]
            if matches!(
                read.kind,
                MediaReadKind::Relocate { .. } | MediaReadKind::ValidateRelocation { .. }
            ) {
                prepared.relocations.push(reply);
                continue;
            }
            if let Some(error) = &reply.error {
                return Err(format!("{}: {error}", read.error_context));
            }
            if !matches!(read.kind, MediaReadKind::Capture { .. }) {
                prepared.drives[read.drive] = Some(reply);
            }
        }
        Ok(prepared)
    }
}
