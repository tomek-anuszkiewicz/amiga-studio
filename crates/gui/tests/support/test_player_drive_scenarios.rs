//! Native Player disk scenarios using the real GUI host and neutral Exchange messages.

use super::{GuiDiskHost, PublicationObserver};
use crate::disk_storage::{disk_file, prepare_disk};

impl GuiDiskHost {
    pub(super) fn with_publication_observer(self, observer: Box<PublicationObserver>) -> Self {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .publication_observer = Some(observer.into());
        self
    }
}

fn run(name: &str) -> Result<(), String> {
    exchange::test_support::run_player_disk_scenario(
        name,
        |observer| Box::new(GuiDiskHost::default().with_publication_observer(observer)),
        disk_file,
        prepare_disk,
    )
}

#[test]
fn player_reset_keeps_unchanged_writable_media_and_reopens_changed_startup_assignments(
) -> Result<(), String> {
    run("player_reset_keeps_unchanged_writable_media_and_reopens_changed_startup_assignments")
}

#[test]
fn mounts_exclude_the_same_file_with_either_protection_setting() -> Result<(), String> {
    run("mounts_exclude_the_same_file_with_either_protection_setting")
}

#[cfg(windows)]
#[test]
fn failed_atomic_publication_reports_once_and_does_not_replay() -> Result<(), String> {
    run("failed_atomic_publication_reports_once_and_does_not_replay")
}

#[test]
fn native_reservation_follows_publication_and_survives_write_protection() -> Result<(), String> {
    run("native_reservation_follows_publication_and_survives_write_protection")
}

#[test]
fn refused_replacement_ejects_the_drive_and_refused_startup_releases_only_candidates(
) -> Result<(), String> {
    run("refused_replacement_ejects_the_drive_and_refused_startup_releases_only_candidates")
}

#[test]
fn manual_quick_load_rejects_an_unavailable_later_drive_and_retries_the_same_slot(
) -> Result<(), String> {
    run("manual_quick_load_rejects_an_unavailable_later_drive_and_retries_the_same_slot")
}

#[test]
fn id_only_replacement_reopens_the_previously_authorized_file() -> Result<(), String> {
    run("id_only_replacement_reopens_the_previously_authorized_file")
}

#[test]
fn replacement_at_the_mounted_path_protects_the_guest_and_preserves_both_files(
) -> Result<(), String> {
    run("replacement_at_the_mounted_path_protects_the_guest_and_preserves_both_files")
}

#[test]
fn a_host_read_only_file_protects_the_guest_and_keeps_its_reservation() -> Result<(), String> {
    run("a_host_read_only_file_protects_the_guest_and_keeps_its_reservation")
}

#[cfg(windows)]
#[test]
fn denied_file_access_prevents_writes_at_mount_toggle_and_publication() -> Result<(), String> {
    run("denied_file_access_prevents_writes_at_mount_toggle_and_publication")
}

#[cfg(windows)]
#[test]
fn denied_destination_open_protects_the_guest_and_keeps_its_reservation() -> Result<(), String> {
    run("denied_destination_open_protects_the_guest_and_keeps_its_reservation")
}

#[test]
fn refused_manual_quick_load_rolls_back_candidate_writers_and_retries_the_slot(
) -> Result<(), String> {
    run("refused_manual_quick_load_rolls_back_candidate_writers_and_retries_the_slot")
}

#[test]
fn refused_library_restore_rolls_back_candidate_writers_and_retries_the_save() -> Result<(), String>
{
    run("refused_library_restore_rolls_back_candidate_writers_and_retries_the_save")
}

#[test]
fn refused_library_quick_load_rolls_back_candidate_writers_and_retries_the_save(
) -> Result<(), String> {
    run("refused_library_quick_load_rolls_back_candidate_writers_and_retries_the_save")
}

#[test]
fn protected_library_mount_keeps_its_reservation_and_writes_after_rename() -> Result<(), String> {
    run("protected_library_mount_keeps_its_reservation_and_writes_after_rename")
}

#[cfg(windows)]
#[test]
fn protection_settles_the_recording_and_keeps_its_reservation() -> Result<(), String> {
    run("protection_settles_the_recording_and_keeps_its_reservation")
}

#[cfg(windows)]
#[test]
fn eject_invalidates_the_recording_and_releases_its_writer() -> Result<(), String> {
    run("eject_invalidates_the_recording_and_releases_its_writer")
}

#[cfg(windows)]
#[test]
fn replacement_attributes_the_invalidated_recording_to_its_original_disk() -> Result<(), String> {
    run("replacement_attributes_the_invalidated_recording_to_its_original_disk")
}

#[cfg(windows)]
#[test]
fn replacement_logs_the_old_disks_failed_recording_once() -> Result<(), String> {
    run("replacement_logs_the_old_disks_failed_recording_once")
}

#[cfg(windows)]
#[test]
fn reset_settles_the_recording_and_keeps_its_writer() -> Result<(), String> {
    run("reset_settles_the_recording_and_keeps_its_writer")
}

#[test]
fn rejects_same_file_at_startup_without_replacing_the_live_session() -> Result<(), String> {
    run("rejects_same_file_at_startup_without_replacing_the_live_session")
}

#[test]
fn rejects_same_file_at_reset_without_protecting_the_retained_writer() -> Result<(), String> {
    run("rejects_same_file_at_reset_without_protecting_the_retained_writer")
}

#[test]
fn rejects_same_file_at_restore_and_can_retry_with_distinct_equal_bytes() -> Result<(), String> {
    run("rejects_same_file_at_restore_and_can_retry_with_distinct_equal_bytes")
}

#[cfg(unix)]
#[test]
fn permission_refresh_keeps_the_mounted_image_format_for_writes() -> Result<(), String> {
    run("permission_refresh_keeps_the_mounted_image_format_for_writes")
}

#[cfg(unix)]
#[test]
fn raw_track_length_change_rejects_the_recording_without_replay() -> Result<(), String> {
    run("raw_track_length_change_rejects_the_recording_without_replay")
}

#[cfg(windows)]
#[test]
fn protected_mount_blocks_external_adf_format_and_track_length_changes() -> Result<(), String> {
    run("protected_mount_blocks_external_adf_format_and_track_length_changes")
}

#[test]
fn extended_adf_logs_raw_bit_collision_and_preserves_both_mounted_pulses() -> Result<(), String> {
    run("extended_adf_logs_raw_bit_collision_and_preserves_both_mounted_pulses")
}

#[test]
fn manual_quick_load_finishes_a_short_extended_adf_write() -> Result<(), String> {
    run("manual_quick_load_finishes_a_short_extended_adf_write")
}

#[test]
fn playback_keeps_source_bytes_until_field_end_then_publishes_to_the_original_disk(
) -> Result<(), String> {
    run("playback_keeps_source_bytes_until_field_end_then_publishes_to_the_original_disk")
}

#[test]
fn copies_extended_adf_surfaces_80_and_159_through_chip_ram() -> Result<(), String> {
    run("copies_extended_adf_surfaces_80_and_159_through_chip_ram")
}

#[test]
fn cia_selection_routes_short_chip_ram_writes_to_each_drive() -> Result<(), String> {
    run("cia_selection_routes_short_chip_ram_writes_to_each_drive")
}

#[test]
fn read_only_ends_effective_writing_while_the_original_file_settles() -> Result<(), String> {
    run("read_only_ends_effective_writing_while_the_original_file_settles")
}

#[test]
fn plain_eject_invalidates_a_recording_before_host_delivery() -> Result<(), String> {
    run("plain_eject_invalidates_a_recording_before_host_delivery")
}

#[test]
fn pending_publication_and_late_event_report_only_the_original_mount() -> Result<(), String> {
    run("pending_publication_and_late_event_report_only_the_original_mount")
}

#[cfg(windows)]
#[test]
fn a_later_complete_surface_publishes_changes_still_present_after_a_failed_rename(
) -> Result<(), String> {
    run("a_later_complete_surface_publishes_changes_still_present_after_a_failed_rename")
}

#[test]
fn subcell_change_acknowledges_original_bytes_without_publishing_a_new_file() -> Result<(), String>
{
    run("subcell_change_acknowledges_original_bytes_without_publishing_a_new_file")
}

#[test]
fn completed_original_write_and_later_stale_event_cannot_update_replacement() -> Result<(), String>
{
    run("completed_original_write_and_later_stale_event_cannot_update_replacement")
}

#[test]
fn a_new_surface_has_its_own_track_id_and_open_gate_survives_stopped_inspection(
) -> Result<(), String> {
    run("a_new_surface_has_its_own_track_id_and_open_gate_survives_stopped_inspection")
}
