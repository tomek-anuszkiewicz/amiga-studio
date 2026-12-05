//! Stage disk reads and wait for pending writes before executing a worker command.

use super::super::restore::FileLoad;
use super::MachineOwner;
use crate::host_commands::HostCommand;

impl MachineOwner {
    fn prepare_disk_reads(&mut self, command: &HostCommand) -> bool {
        let mut files = Vec::new();
        match command {
            HostCommand::Launch { disk_files, .. } => {
                files.extend(disk_files.iter().flatten().cloned())
            }
            HostCommand::MountDisk { file, disk_id, .. } => {
                files.extend(
                    file.as_ref()
                        .or_else(|| self.disks.authorized_file(disk_id.as_deref()))
                        .cloned(),
                );
            }
            HostCommand::SetDiskReadOnly {
                drive,
                read_only: false,
            } => {
                if let Some(Some(binding)) = self.disks.mounted.get(*drive) {
                    files.push(binding.file.clone());
                }
            }
            HostCommand::RestorePlayer {
                json,
                media,
                game_id,
                ..
            } => {
                files =
                    self.file_restore_files(json, game_id.as_deref(), FileLoad::Explicit, media);
            }
            HostCommand::LoadPlayerQuick {
                json,
                media,
                game_id,
                ..
            } => {
                files = self.file_restore_files(json, Some(game_id), FileLoad::Quick, media);
            }
            HostCommand::QuickLoad { media, .. } => {
                files = self.manual_restore_files(media);
            }
            HostCommand::ResetPlayer(Some(startup)) => {
                files.extend(
                    startup
                        .disks
                        .iter()
                        .zip(&startup.disk_files)
                        .enumerate()
                        .filter_map(|(drive, (disk, file))| {
                            let id = disk.as_ref().map(|disk| disk.id.as_str());
                            (!self.same_mounted_disk(drive, id, file.as_ref()))
                                .then(|| {
                                    file.as_ref()
                                        .or_else(|| self.disks.authorized_file(id))
                                        .cloned()
                                })
                                .flatten()
                        }),
                );
            }
            _ => {}
        }
        self.disks.reads.prepare(files)
    }

    pub(crate) fn clear_disk_reads(&mut self) {
        self.disks.reads.clear();
    }

    pub(crate) fn prepare_disk_command(&mut self, command: &HostCommand) -> bool {
        if let Some(drive) = Self::disk_barrier(command) {
            self.finish_disk_writes(drive);
            if self.disks.waiting_for_write() {
                return false;
            }
            if self.disk_barrier_result(drive).is_err() {
                return true;
            }
        }
        self.prepare_disk_reads(command)
    }
}
