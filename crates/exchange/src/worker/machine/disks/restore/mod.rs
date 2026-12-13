//! Request current disk images for the saved drives and validate detached replies.

use super::{check_unique_mount, DriveArray, MachineOwner};
use crate::commands::{MediaPrepared, MediaReadKind, RestoreMedia};
use crate::machine_config::VideoStandard;
use crate::media::{DiskBinding, DiskSource, PreparedDisk};
use crate::shared::storage::{MediaPlan, PreparedMedia};
use save_state::{machine, SaveAssociation, SavedDrive};

pub(in crate::worker::machine) struct RestoreDisks<'a> {
    pub drives: DriveArray<SavedDrive<'a>>,
    pub association: &'a SaveAssociation,
    pub media: &'a RestoreMedia,
    pub read_only: DriveArray<bool>,
    pub video: VideoStandard,
    pub from_ram: bool,
}

impl MachineOwner {
    fn restore_source_candidates(&self, restore: &RestoreDisks<'_>) -> Vec<(String, DiskSource)> {
        let mut candidates = restore.media.disk_files.clone();
        if self.association.game_id.is_none() && restore.association.game_id.is_none() {
            for (id, source) in &self.disks.authorized {
                if !candidates.iter().any(|(candidate, _)| candidate == id) {
                    candidates.push((id.clone(), *source));
                }
            }
        }
        candidates
    }

    fn inline_restore_disk<'a>(
        &self,
        restore: &'a RestoreDisks<'_>,
        drive: usize,
    ) -> Option<(&'a str, &'a PreparedDisk)> {
        if restore.association.game_id.is_some() {
            return None;
        }
        let saved_id = restore.association.mounted[drive].as_deref();
        let selection = restore.media.manual_assignments[drive].as_deref();
        let locator = restore.drives[drive].locator;
        restore.media.disks.iter().find_map(|(id, disk)| {
            if restore.media.disk_files.iter().any(|(key, _)| key == id)
                || (self.association.game_id.is_none()
                    && self.disks.authorized_file(Some(id)).is_some())
            {
                return None;
            }
            (disk.name.as_deref() == locator
                && (Some(id.as_str()) == saved_id || Some(id.as_str()) == selection))
                .then_some((id.as_str(), disk))
        })
    }

    pub(in crate::worker::machine) fn plan_restore_disks(
        &self,
        plan: &mut MediaPlan,
        restore: RestoreDisks<'_>,
    ) -> Result<(), String> {
        let candidates = self.restore_source_candidates(&restore);
        for (drive, saved_drive) in restore.drives.iter().enumerate() {
            if !saved_drive.inserted || self.inline_restore_disk(&restore, drive).is_some() {
                continue;
            }
            let saved_id = restore.association.mounted[drive].clone();
            let game_id = restore.association.game_id.clone();
            if game_id.is_some() && saved_id.is_none() {
                return Err(format!(
                    "The save has no library disk assignment for DF{drive}"
                ));
            }
            let label = saved_drive
                .locator
                .or(saved_id.as_deref())
                .unwrap_or("ADF")
                .to_owned();
            let current_id = self
                .association
                .game_id
                .is_none()
                .then(|| self.association.mounted[drive].clone())
                .flatten();
            let expected_base = None;
            #[cfg(target_arch = "wasm32")]
            let expected_base = if let Some(bases) = &restore.media.saved_bases {
                Some(
                    saved_id
                        .as_ref()
                        .and_then(|id| bases.get(id))
                        .cloned()
                        .ok_or_else(|| {
                            format!("This save requires different disk bytes: {label}")
                        })?,
                )
            } else {
                expected_base
            };
            plan.read(
                drive,
                saved_id.clone().unwrap_or_default(),
                restore.video,
                restore.read_only[drive],
                MediaReadKind::Restore {
                    game_id,
                    locator: saved_drive.locator.map(str::to_owned),
                    saved_id,
                    current_id,
                    setup_id: restore.media.manual_assignments[drive].clone(),
                    candidates: candidates.clone(),
                    expected_base,
                    from_ram: restore.from_ram,
                },
                format!("Disk source {label} for DF{drive} is unavailable"),
            );
        }
        Ok(())
    }

    pub(in crate::worker::machine) fn resolve_player_disks(
        &self,
        restore: RestoreDisks<'_>,
        opened: &mut PreparedMedia,
    ) -> Result<
        (
            DriveArray<Option<machine::PreparedDisk>>,
            DriveArray<Option<DiskBinding>>,
            SaveAssociation,
            DriveArray<bool>,
        ),
        String,
    > {
        let mut association = restore.association.clone();
        let mut clock_mismatches = [false; config::FLOPPY_DRIVE_COUNT];
        let mut bindings = DriveArray::<Option<DiskBinding>>::default();
        let mut disks = DriveArray::<Option<machine::PreparedDisk>>::default();
        let candidates = self.restore_source_candidates(&restore);
        for (drive, saved) in restore.drives.iter().enumerate() {
            if !saved.inserted {
                association.mounted[drive] = None;
                continue;
            }
            let (mut disk, binding, selected_id) =
                if let Some((id, disk)) = self.inline_restore_disk(&restore, drive) {
                    (disk.clone(), None, Some(id.to_owned()))
                } else {
                    resolve_reply(
                        drive,
                        &association,
                        &candidates,
                        opened.drives[drive].take(),
                    )?
                };
            if association.game_id.is_some() {
                disk.name = association.mounted[drive].clone();
            } else if restore.from_ram {
                association.mounted[drive] = selected_id;
            }
            clock_mismatches[drive] = disk.uses_different_clock(restore.video);
            disks[drive] = Some(
                disk.into_core()
                    .map_err(|error| format!("Disk for DF{drive}: {error}"))?,
            );
            check_unique_mount(
                drive,
                binding.as_ref(),
                bindings.each_ref().map(Option::as_ref),
            )?;
            bindings[drive] = binding;
        }
        Ok((disks, bindings, association, clock_mismatches))
    }
}

fn resolve_reply(
    drive: usize,
    association: &SaveAssociation,
    candidates: &[(String, DiskSource)],
    reply: Option<MediaPrepared>,
) -> Result<(PreparedDisk, Option<DiskBinding>, Option<String>), String> {
    let reply = reply.ok_or_else(|| format!("The host did not prepare the disk for DF{drive}"))?;
    let expected_id = association.mounted[drive].as_deref();
    if association.game_id.is_some()
        && (reply.selected_id.as_deref() != expected_id || reply.binding.is_none())
    {
        return Err(format!(
            "The disk source reply for DF{drive} does not match the saved assignment"
        ));
    }
    if reply.binding.as_ref().is_some_and(|binding| {
        !candidates
            .iter()
            .any(|(id, source)| *source == binding.source && reply.selected_id.as_ref() == Some(id))
    }) {
        return Err(format!(
            "The disk source reply for DF{drive} is not authorized"
        ));
    }
    let disk = reply
        .disk
        .ok_or_else(|| format!("The host did not prepare tracks for DF{drive}"))?;
    Ok((disk, reply.binding, reply.selected_id))
}
