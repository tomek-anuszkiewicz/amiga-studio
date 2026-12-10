//! Select and open the disk sources referenced by saved player progress.

use super::{source_locator, BoundAdf, DiskFile, DriveArray, MachineOwner};
use crate::commands::RestoreMedia;
use config::FLOPPY_DRIVE_COUNT;
use save_state::{SaveAssociation, SavedDrive, SourceImage};

#[cfg(target_arch = "wasm32")]
#[path = "browser/platform.rs"]
mod platform;
#[cfg(not(target_arch = "wasm32"))]
#[path = "native/platform.rs"]
mod platform;

type ResolvedDisks = (
    DriveArray<Option<SourceImage>>,
    DriveArray<Option<BoundAdf>>,
);

/// One authorized disk source offered to the Manual restore resolver.
#[derive(Debug, Clone, Copy)]
pub struct DiskChoice<'a> {
    drive: Option<usize>,
    id: Option<&'a str>,
    image: Option<SourceImageRef<'a>>,
    pub(in crate::worker::machine) file: Option<&'a DiskFile>,
}

#[derive(Debug, Clone, Copy)]
struct SourceImageRef<'a> {
    name: Option<&'a str>,
    bytes: &'a [u8],
}

impl<'a> DiskChoice<'a> {
    fn mounted_image(drive: usize, id: Option<&'a str>, image: &'a SourceImage) -> Self {
        Self {
            drive: Some(drive),
            id,
            image: Some(SourceImageRef {
                name: image.name.as_deref(),
                bytes: &image.bytes,
            }),
            file: None,
        }
    }
}

impl MachineOwner {
    pub(in crate::worker::machine) fn player_disk_choices<'a>(
        &'a self,
        drives: DriveArray<SavedDrive<'a>>,
        association: &'a SaveAssociation,
        candidates: &'a RestoreMedia,
        from_ram: bool,
    ) -> Result<DriveArray<Option<DiskChoice<'a>>>, String> {
        let mut choices = [None; FLOPPY_DRIVE_COUNT];
        if association.game_id.is_some() {
            for (drive, choice) in choices.iter_mut().enumerate() {
                if !drives[drive].inserted {
                    continue;
                }
                let id = association.mounted[drive].as_deref().ok_or_else(|| {
                    format!("The save has no library disk assignment for DF{drive}")
                })?;
                let file = candidates
                    .disk_files
                    .iter()
                    .find(|(key, _)| key == id)
                    .map(|(_, file)| file)
                    .ok_or_else(|| format!("Library disk {id} for DF{drive} is unavailable"))?;
                *choice = Some(DiskChoice {
                    drive: None,
                    id: Some(id),
                    image: None,
                    file: Some(file),
                });
            }
            return Ok(choices);
        }

        let file_for = |id: &str| {
            candidates
                .disk_files
                .iter()
                .find(|(key, _)| key == id)
                .map(|(_, file)| file)
                .or_else(|| {
                    if self.association.game_id.is_none() {
                        self.disks.authorized_file(Some(id))
                    } else {
                        None
                    }
                })
        };
        let mut available = Vec::new();
        for (id, image) in &candidates.disks {
            available.push(DiskChoice {
                drive: None,
                id: Some(id),
                image: Some(SourceImageRef {
                    name: image.name.as_deref(),
                    bytes: &image.bytes,
                }),
                file: file_for(id),
            });
        }
        for (id, file) in &candidates.disk_files {
            if !candidates.disks.iter().any(|(key, _)| key == id) {
                available.push(DiskChoice {
                    drive: None,
                    id: Some(id),
                    image: None,
                    file: Some(file),
                });
            }
        }

        let current = &self.sources;
        if self.association.game_id.is_none() {
            for (drive, image) in current.disks.iter().enumerate() {
                if let Some(image) = image {
                    let id = self.association.mounted[drive].as_deref();
                    if id.is_none() || !available.iter().any(|disk| disk.id == id) {
                        available.push(DiskChoice {
                            file: self.disks.mounted[drive]
                                .as_ref()
                                .map(|binding| &binding.file),
                            ..DiskChoice::mounted_image(drive, id, image)
                        });
                    }
                }
            }
            for (id, binding) in platform::additional_authorized_files(&self.disks) {
                if !available.iter().any(|disk| disk.id == Some(id)) {
                    available.push(DiskChoice {
                        drive: None,
                        id: Some(id),
                        image: None,
                        file: Some(&binding.file),
                    });
                }
            }
        }

        select_manual_disks(
            drives,
            association,
            &self.association,
            candidates,
            from_ram,
            &available,
        )
    }

    pub(in crate::worker::machine) fn restore_adf_reads(
        &self,
        drives: DriveArray<SavedDrive<'_>>,
        association: &SaveAssociation,
        media: &RestoreMedia,
        read_only: DriveArray<bool>,
        from_ram: bool,
    ) -> Result<Vec<crate::shared::storage::AdfRead>, String> {
        let choices = self.player_disk_choices(drives, association, media, from_ram)?;
        choices
            .into_iter()
            .enumerate()
            .filter_map(|(drive, choice)| {
                let disk = choice?;
                let file = disk.file?;
                let label = platform::file_label(&disk)
                    .unwrap_or_else(|| drives[drive].locator.unwrap_or("ADF").to_owned());
                let source = super::read_adf(
                    drive,
                    disk.id.map(str::to_owned),
                    file,
                    read_only[drive],
                    format!("Disk source {label} for DF{drive} is unavailable"),
                );
                #[cfg(target_arch = "wasm32")]
                let source = {
                    let expected_base = media.saved_bases.as_ref().map(|bases| {
                        disk.id
                            .and_then(|id| bases.get(id))
                            .cloned()
                            .ok_or_else(|| {
                                format!(
                                    "This save requires different disk bytes: {}",
                                    disk.id.unwrap_or("ADF")
                                )
                            })
                    });
                    let expected_base = match expected_base.transpose() {
                        Ok(base) => base,
                        Err(error) => return Some(Err(error)),
                    };
                    crate::shared::storage::AdfRead {
                        allow_contention: !from_ram,
                        expected_base,
                        ..source
                    }
                };
                Some(Ok(source))
            })
            .collect()
    }

    pub(in crate::worker::machine) fn resolve_player_disks(
        &self,
        drives: DriveArray<SavedDrive<'_>>,
        association: &mut SaveAssociation,
        candidates: &RestoreMedia,
        opened: &mut crate::shared::storage::PreparedMedia,
        from_ram: bool,
    ) -> Result<ResolvedDisks, String> {
        let mut bindings = DriveArray::<Option<BoundAdf>>::default();
        let mut disks = DriveArray::<Option<SourceImage>>::default();
        let choices = self.player_disk_choices(drives, association, candidates, from_ram)?;
        let remapped = (from_ram && association.game_id.is_none())
            .then(|| choices.map(|disk| disk?.id.map(str::to_owned)));
        for (drive, disk) in choices.into_iter().enumerate() {
            let Some(disk) = disk else { continue };
            if opened.drives[drive].as_ref().is_some_and(|opened| {
                opened.disk_id.as_deref() != disk.id || disk.file != Some(&opened.binding.file)
            }) {
                return Err(format!(
                    "The disk source reply for DF{drive} does not match the request"
                ));
            }
            let name = source_locator(
                association.game_id.as_deref(),
                disk.id,
                platform::filename(&disk).map(str::to_owned),
                disk.file,
            )?;
            let bytes = disk
                .image
                .filter(|_| disk.file.is_none())
                .map(|image| image.bytes.to_vec());
            let (source, binding) =
                super::PlayerDisks::resolve(disk.file, bytes, name, opened.drives[drive].take())
                    .map_err(|error| {
                        let label = platform::file_label(&disk)
                            .unwrap_or_else(|| drives[drive].locator.unwrap_or("ADF").to_owned());
                        format!("Disk source {label} for DF{drive} is unavailable: {error}")
                    })?;
            disks[drive] = source;
            super::check_unique_mount(
                drive,
                binding.as_ref(),
                bindings.each_ref().map(Option::as_ref),
            )?;
            bindings[drive] = binding;
        }
        if let Some(mounted) = remapped {
            association.mounted = mounted;
        }
        for (drive, saved) in drives.into_iter().enumerate() {
            if !saved.inserted {
                association.mounted[drive] = None;
            }
        }
        Ok((disks, bindings))
    }
}

/// Select sources in saved drive order for a Manual restore. The owner gathers
/// authorized sources before resolving them here and opens the returned choices.
pub fn select_manual_disks<'a>(
    drives: DriveArray<SavedDrive<'_>>,
    association: &SaveAssociation,
    current: &SaveAssociation,
    candidates: &RestoreMedia,
    from_ram: bool,
    available: &[DiskChoice<'a>],
) -> Result<DriveArray<Option<DiskChoice<'a>>>, String> {
    let mut choices = [None; FLOPPY_DRIVE_COUNT];
    for (drive, (saved, choice)) in drives.into_iter().zip(&mut choices).enumerate() {
        if !saved.inserted {
            continue;
        }
        let current_id = current
            .game_id
            .is_none()
            .then_some(current.mounted[drive].as_deref())
            .flatten();
        let setup_id = candidates.manual_assignments[drive].as_deref();
        let saved_id = association.mounted[drive].as_deref();
        let label = saved.locator.unwrap_or("without a name");
        let (locator, saved_selection) =
            platform::interpret_locator(saved.locator, saved_id, from_ram);

        let mut matching = available.iter().copied().filter(|disk| {
            if saved_selection.is_some_and(|id| disk.id != Some(id)) {
                return false;
            }
            if let Some(locator) = &locator {
                return locator.matches(disk);
            }
            if disk.file.is_some() || disk.image.is_none_or(|image| image.name.is_some()) {
                return false;
            }
            disk.drive == Some(drive)
                || disk.id.is_some_and(|id| {
                    Some(id) == setup_id
                        || Some(id) == current_id
                        || Some(id) == saved_selection
                        || (!from_ram && Some(id) == saved_id)
                })
        });
        let selected = matching
            .next()
            .ok_or_else(|| format!("Disk source {label} for DF{drive} is unavailable"))?;
        if locator
            .as_ref()
            .is_some_and(platform::Locator::is_exact_path)
        {
            // All matches name the same path. Preserve the saved selection
            // when the player picked that path under more than one ID.
            *choice = Some(
                saved_id
                    .and_then(|id| {
                        std::iter::once(selected)
                            .chain(matching)
                            .find(|disk| disk.id == Some(id))
                    })
                    .unwrap_or(selected),
            );
            continue;
        }
        if matching
            .clone()
            .all(|disk| selected.file.is_some() && selected.file == disk.file)
        {
            *choice = Some(selected);
        } else {
            *choice = [current_id, setup_id].into_iter().flatten().find_map(|id| {
                std::iter::once(selected)
                    .chain(matching.clone())
                    .find(|disk| disk.id == Some(id))
            });
            if choice.is_none() {
                return Err(format!("Disk source {label} for DF{drive} is ambiguous"));
            }
        }
    }
    Ok(choices)
}
