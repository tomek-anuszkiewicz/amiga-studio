//! Select and open the disk sources referenced by saved player progress.

#[cfg(target_arch = "wasm32")]
use super::super::PlayerProgress;
use super::{source_locator, BoundAdf, DiskFile, DriveArray, MachineOwner};
use crate::host_commands::RestoreMedia;
use config::FLOPPY_DRIVE_COUNT;
use save_state::{SaveAssociation, SavedDrive, SourceImage};

type ResolvedDisks = (
    DriveArray<Option<SourceImage>>,
    DriveArray<Option<BoundAdf>>,
);

/// One authorized disk source offered to the Manual restore resolver.
#[derive(Debug, Clone, Copy)]
pub struct DiskChoice<'a> {
    drive: Option<usize>,
    id: Option<&'a str>,
    image: Option<&'a SourceImage>,
    file: Option<&'a DiskFile>,
}

impl<'a> DiskChoice<'a> {
    pub fn mounted_image(drive: usize, id: Option<&'a str>, image: &'a SourceImage) -> Self {
        Self {
            drive: Some(drive),
            id,
            image: Some(image),
            file: None,
        }
    }

    pub fn source_image(&self) -> Option<&'a SourceImage> {
        self.image
    }

    fn filename(&self) -> Option<&str> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(DiskFile::Native(path)) = self.file {
            return path.file_name()?.to_str();
        }
        self.image?.name.as_deref()
    }
}

impl MachineOwner {
    #[cfg(target_arch = "wasm32")]
    pub(super) fn player_restore_files(
        &self,
        saved: PlayerProgress<'_>,
        media: &RestoreMedia,
    ) -> Vec<DiskFile> {
        let (drives, association) = saved.disk_references();
        let Ok(choices) = self.player_disk_choices(
            drives,
            association,
            media,
            matches!(&saved, PlayerProgress::Manual(_)),
        ) else {
            return Vec::new();
        };
        choices
            .into_iter()
            .flatten()
            .filter_map(|disk| disk.file.cloned())
            .collect()
    }

    fn player_disk_choices<'a>(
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
                image: Some(image),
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
            #[cfg(not(target_arch = "wasm32"))]
            for (id, binding) in &self.disks.authorized {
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

    pub(in crate::host_owner) fn resolve_player_disks(
        &self,
        drives: DriveArray<SavedDrive<'_>>,
        association: &mut SaveAssociation,
        candidates: &RestoreMedia,
        from_ram: bool,
    ) -> Result<ResolvedDisks, String> {
        let mut bindings = DriveArray::<Option<BoundAdf>>::default();
        let mut disks = DriveArray::<Option<SourceImage>>::default();
        let choices = self.player_disk_choices(drives, association, candidates, from_ram)?;
        let remapped = ((candidates.remap_manual_ids || from_ram) && association.game_id.is_none())
            .then(|| choices.map(|disk| disk?.id.map(str::to_owned)));
        for (drive, disk) in choices.into_iter().enumerate() {
            let Some(disk) = disk else { continue };
            let name = source_locator(
                association.game_id.as_deref(),
                disk.id,
                disk.filename().map(str::to_owned),
                disk.file,
            )?;
            let bytes = disk
                .source_image()
                .filter(|_| disk.file.is_none())
                .map(|image| image.bytes.clone());
            let (source, binding) =
                self.disks
                    .resolve(disk.file, bytes, name)
                    .map_err(|error| {
                        let label = disk.file.map_or_else(
                            || drives[drive].locator.unwrap_or("ADF").to_owned(),
                            |file| match file {
                                #[cfg(not(target_arch = "wasm32"))]
                                DiskFile::Native(path) => path.display().to_string(),
                                #[cfg(target_arch = "wasm32")]
                                DiskFile::Browser(_) => disk.filename().unwrap_or("ADF").to_owned(),
                            },
                        );
                        format!("Disk source {label} for DF{drive} is unavailable: {error}")
                    })?;
            disks[drive] = source;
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
        let locator = saved.locator;
        let label = locator.unwrap_or("without a name");
        #[cfg(not(target_arch = "wasm32"))]
        let native_path = locator.filter(|locator| locator.contains(['/', '\\', ':']));
        #[cfg(not(target_arch = "wasm32"))]
        let saved_selection = saved_id.filter(|_| from_ram && native_path.is_none());
        // A file from this page can refer to the original selection. Across
        // pages, the filename and current drive assignments identify it.
        #[cfg(target_arch = "wasm32")]
        let saved_selection = saved_id.filter(|id| {
            from_ram
                || (!candidates.browser_selection_prefix.is_empty()
                    && id.starts_with(&candidates.browser_selection_prefix))
        });

        let mut matching = available.iter().copied().filter(|disk| {
            if saved_selection.is_some_and(|id| disk.id != Some(id)) {
                return false;
            }
            if let Some(locator) = locator {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = native_path {
                    let path = std::path::Path::new(path);
                    return disk.file.is_some_and(|DiskFile::Native(selected)| {
                        std::path::absolute(selected).is_ok_and(|absolute| absolute == path)
                    });
                }
                #[cfg(target_arch = "wasm32")]
                let locator = locator.rsplit(['/', '\\']).next().unwrap_or(locator);
                return disk.filename() == Some(locator);
            }
            if disk.file.is_some() || disk.image.is_none_or(|image| image.name.is_some()) {
                return false;
            }
            disk.drive == Some(drive)
                || disk.id.is_some_and(|id| {
                    Some(id) == setup_id
                        || Some(id) == current_id
                        || Some(id) == saved_selection
                        || (!candidates.remap_manual_ids && Some(id) == saved_id)
                })
        });
        let selected = matching
            .next()
            .ok_or_else(|| format!("Disk source {label} for DF{drive} is unavailable"))?;
        #[cfg(not(target_arch = "wasm32"))]
        if native_path.is_some() {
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
