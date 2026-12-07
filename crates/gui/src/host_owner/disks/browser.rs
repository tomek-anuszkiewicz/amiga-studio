//! Prepare asynchronous browser reads and reservations before installing a command.

use super::MachineOwner;
use crate::host_commands::HostCommand;

impl MachineOwner {
    fn prepare_disk_reads(&mut self, command: &HostCommand) -> bool {
        if let Some(ready) = self.disks.reads.poll() {
            return ready;
        }
        let mut files = Vec::new();
        let mut allow_contention = false;
        match command {
            HostCommand::Launch {
                disk_files,
                read_only,
                ..
            } => {
                for (file, protected) in disk_files.iter().zip(read_only) {
                    if let Some(file) = file {
                        files.push((file.clone(), !protected));
                    }
                }
            }
            HostCommand::MountDisk {
                drive,
                file,
                disk_id,
                read_only,
                ..
            } => {
                if *drive >= config::FLOPPY_DRIVE_COUNT
                    || self.same_mounted_disk(*drive, disk_id.as_deref(), file.as_ref())
                {
                    return true;
                }
                if self.eject_for_replacement(*drive).is_err() {
                    return true;
                }
                if let Some(file) = file
                    .as_ref()
                    .or_else(|| self.disks.authorized_file(disk_id.as_deref()))
                {
                    files.push((file.clone(), !read_only));
                }
            }
            HostCommand::SetDiskReadOnly {
                drive,
                read_only: false,
            } => {
                if let Some(Some(binding)) = self.disks.mounted.get(*drive) {
                    files.push((binding.file.clone(), true));
                }
            }
            HostCommand::RestorePlayer { json, media, .. }
            | HostCommand::LoadPlayerQuick { json, media, .. } => {
                // Inspect only the header here. The owner validates the complete
                // machine document once after all asynchronous reads have settled.
                #[derive(serde::Deserialize)]
                struct Header {
                    header: Drives,
                }
                #[derive(serde::Deserialize)]
                struct Drives {
                    association: save_state::SaveAssociation,
                    read_only: [bool; 4],
                }
                allow_contention = true;
                if let Ok(saved) = serde_json::from_str::<Header>(json) {
                    for (id, protected) in saved
                        .header
                        .association
                        .mounted
                        .iter()
                        .zip(saved.header.read_only)
                    {
                        if let Some((_, file)) = media
                            .disk_files
                            .iter()
                            .find(|(key, _)| Some(key) == id.as_ref())
                        {
                            files.push((file.clone(), !protected));
                        }
                    }
                }
            }
            HostCommand::QuickLoad { media, .. } => {
                files.extend(
                    self.manual_restore_files(media)
                        .into_iter()
                        .map(|file| (file, false)),
                );
            }
            HostCommand::ResetPlayer(Some(startup)) => {
                for (drive, file) in startup.disk_files.iter().enumerate() {
                    let id = startup.disks[drive].as_ref().map(|disk| disk.id.as_str());
                    if !self.same_mounted_disk(drive, id, file.as_ref()) {
                        if let Some(file) = file {
                            files.push((file.clone(), !startup.read_only[drive]));
                        }
                    }
                }
            }
            _ => {}
        }
        self.disks.reads.prepare(files, allow_contention)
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
        }
        if Self::captures_progress(command) {
            self.service_disk_writes();
            if self.disks.waiting_for_write() {
                return false;
            }
        }
        self.storage_exhausted || self.prepare_disk_reads(command)
    }
}
