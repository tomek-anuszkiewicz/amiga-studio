//! Physical drive deadlines in the connector's color-clock domain.

use crate::media::TrackSpare;
use crate::{
    ChangedTrack, DiskSignalSource, DriveConnector, DriveOutputs, FloppyController, FloppyDrive,
    FloppyInputs, FloppyRecordingProgress, Track, TrackTiming, CHANGED_TRACK_CAPACITY,
    FLOPPY_DRIVE_COUNT,
};

#[derive(Debug, Clone, Copy)]
pub enum PhysicalAction {
    HeadArrival,
    HeadSettled,
    SpindleSpeed,
    IndexEdge,
    ReadRecovery,
    ReadSurface,
    WriteSample,
    EndWrite,
    MediaChange,
}

#[derive(Debug, Clone, Copy)]
enum DriveAction {
    Physical(PhysicalAction),
    // Keep the already computed following action while the output pulse is low.
    ReleaseRead {
        following: Option<(u64, PhysicalAction)>,
    },
}

#[derive(Debug, Clone, Copy)]
struct DriveDeadline {
    cck: u64,
    drive: usize,
    action: DriveAction,
}

/// Occupied entries precede empty slots, ordered by distance from the
/// current clock (including wraparound), then by physical drive number.
#[derive(Debug, Default, Clone)]
struct DriveQueue([Option<DriveDeadline>; FLOPPY_DRIVE_COUNT]);

impl DriveQueue {
    fn remove(&mut self, drive: usize) {
        if let Some(slot) = self
            .0
            .iter()
            .position(|entry| entry.is_some_and(|e| e.drive == drive))
        {
            self.0[slot..].rotate_left(1);
            self.0[FLOPPY_DRIVE_COUNT - 1] = None;
        }
    }

    fn insert(&mut self, clock: u64, entry: DriveDeadline) {
        let key = |e: DriveDeadline| (e.cck.wrapping_sub(clock), e.drive);
        let slot = self
            .0
            .partition_point(|old| old.is_some_and(|old| key(old) < key(entry)));
        self.0[slot..].rotate_right(1);
        self.0[slot] = Some(entry);
    }

    fn pop(&mut self) {
        self.0.rotate_left(1);
        self.0[FLOPPY_DRIVE_COUNT - 1] = None;
    }
}

#[derive(Debug, Clone, Copy)]
struct DriveTiming {
    last: u64,
    output: DriveOutputs,
}

/// Live drive state. Snapshots contain mechanics and pins at the observed CCK.
#[derive(Debug, Clone)]
pub struct ScheduledFloppy {
    controller: FloppyController,
    cck: u64,
    drives: [DriveTiming; FLOPPY_DRIVE_COUNT],
    queue: DriveQueue,
    sense: u8,
    captured_sense: Option<u8>,
    sense_pending: bool,
    external_outputs: bool,
    activity: [bool; FLOPPY_DRIVE_COUNT],
    media_spares: [TrackSpare; FLOPPY_DRIVE_COUNT],
}

impl std::ops::Deref for ScheduledFloppy {
    type Target = DriveConnector;

    fn deref(&self) -> &Self::Target {
        &self.controller.connector
    }
}

/// Resolves an observed drive before a host edit and replaces its prediction
/// when the edit finishes.
#[derive(Debug)]
pub struct DriveEdit<'a> {
    floppy: &'a mut ScheduledFloppy,
    index: usize,
    media_revision: u64,
    was_writable: bool,
}

impl std::ops::Deref for DriveEdit<'_> {
    type Target = FloppyDrive;

    fn deref(&self) -> &FloppyDrive {
        &self.floppy.controller.drives[self.index]
    }
}

impl std::ops::DerefMut for DriveEdit<'_> {
    fn deref_mut(&mut self) -> &mut FloppyDrive {
        // The edit can replace the track or change the write eligibility.
        self.floppy.controller.finish_floppy_recording(self.index);
        &mut self.floppy.controller.drives[self.index]
    }
}

impl Drop for DriveEdit<'_> {
    fn drop(&mut self) {
        let drive = &self.floppy.controller.drives[self.index];
        let media_changed = drive.media_revision != self.media_revision;
        let is_writable = drive.needs_track_reserve();
        if media_changed {
            self.floppy.controller.discard_floppy_changes(self.index);
        }
        if media_changed || self.was_writable != is_writable {
            self.floppy.prepare_media(self.index);
        }
        self.floppy.after_host_edit(self.index);
    }
}

impl ScheduledFloppy {
    pub fn new(video: config::VideoStandard) -> Self {
        Self::from_state(FloppyController::new(video), 0)
    }

    pub fn from_state(mut controller: FloppyController, cck: u64) -> Self {
        for drive in &mut controller.drives {
            drive.prepare_track_clocks();
        }
        let drives = core::array::from_fn(|i| DriveTiming {
            last: cck,
            output: controller.drives[i].current_outputs(&controller.pins, i),
        });
        let sense = controller.sample_ciaa_port_a_inputs();
        let external_outputs = controller.drives[1..].iter().any(|d| d.connected);
        let mut unit = Self {
            controller,
            cck,
            drives,
            queue: DriveQueue::default(),
            sense,
            captured_sense: None,
            sense_pending: true,
            external_outputs,
            activity: [false; FLOPPY_DRIVE_COUNT],
            media_spares: Default::default(),
        };
        for index in 0..FLOPPY_DRIVE_COUNT {
            unit.predict(index, cck);
        }
        // A snapshot can fall between a host eject/insert and the following
        // drive clock. The saved connector still belongs to the previous media.
        let output = unit.combined_outputs();
        if unit.controller.media_output_active != output.has_media
            || (output.has_media
                && (unit.pins.index_high != output.index_high
                    || unit.pins.read_data_high != output.read_high))
        {
            let index = unit
                .drives
                .iter()
                .position(|d| d.output.has_media)
                .unwrap_or(0);
            unit.schedule_media_change(index);
        }
        for index in 0..FLOPPY_DRIVE_COUNT {
            unit.prepare_media(index);
        }
        unit
    }

    /// Observe physical state without copying magnetic surfaces.
    pub fn drive(&self, index: usize) -> FloppyDrive<&Option<Vec<Track>>> {
        let drive = &self.controller.drives[index];
        let mut observed = drive.with_tracks(drive.tracks());
        observed.advance_quiet(self.cck.wrapping_sub(self.drives[index].last));
        observed
    }

    pub fn drives(&self) -> [FloppyDrive<&Option<Vec<Track>>>; FLOPPY_DRIVE_COUNT] {
        core::array::from_fn(|index| self.drive(index))
    }

    fn synchronize(&mut self, index: usize) {
        self.controller.drives[index].advance_quiet(self.cck.wrapping_sub(self.drives[index].last));
        self.drives[index].last = self.cck;
    }

    pub fn drive_mut(&mut self, index: usize) -> DriveEdit<'_> {
        self.synchronize(index);
        let drive = &self.controller.drives[index];
        DriveEdit {
            media_revision: drive.media_revision,
            was_writable: drive.needs_track_reserve(),
            floppy: self,
            index,
        }
    }

    fn after_host_edit(&mut self, index: usize) {
        let drive = &self.controller.drives[index];
        let output = drive.current_outputs(&self.controller.pins, index);
        let before = self.drives[index].output;
        self.drives[index].output.sense = output.sense;
        let sense = self
            .drives
            .iter()
            .fold(crate::STATUS_RELEASED, |sense, drive| {
                sense & drive.output.sense
            });
        self.update_sense(sense);
        self.external_outputs = self.controller.drives[1..].iter().any(|d| d.connected);
        // Ownership and any change to an asserted INDEX take effect on the
        // following drive clock.
        if output.has_media != before.has_media || output.index_high != before.index_high {
            self.schedule_media_change(index);
        } else {
            self.queue.remove(index);
            self.predict(index, self.cck);
        }
    }

    fn schedule_media_change(&mut self, index: usize) {
        self.queue.remove(index);
        self.queue.insert(
            self.cck,
            DriveDeadline {
                cck: self.cck.wrapping_add(1),
                drive: index,
                action: DriveAction::Physical(PhysicalAction::MediaChange),
            },
        );
    }

    pub fn tracks(&self, index: usize) -> &Option<Vec<Track>> {
        self.controller.drives[index].tracks()
    }

    pub fn reset(&mut self) {
        for i in 0..FLOPPY_DRIVE_COUNT {
            self.synchronize(i);
        }
        self.controller.reset();
        self.activity.fill(false);
        self.cck = 0;
        self.queue = DriveQueue::default();
        self.drives.fill(DriveTiming {
            last: 0,
            output: DriveOutputs::RELEASED,
        });
        self.sense = crate::STATUS_RELEASED;
        self.captured_sense = None;
        self.sense_pending = true;
        for index in 0..FLOPPY_DRIVE_COUNT {
            self.after_host_edit(index);
        }
    }

    pub fn set_connections(&mut self, connected: [bool; FLOPPY_DRIVE_COUNT]) -> Result<(), String> {
        let affected: [bool; FLOPPY_DRIVE_COUNT] = core::array::from_fn(|i| {
            self.controller.drives[i].connected != connected[i] || !connected[i]
        });
        for (index, &changed) in affected.iter().enumerate() {
            if changed {
                self.synchronize(index);
            }
        }
        self.controller.set_connections(connected)?;
        for (index, changed) in affected.into_iter().enumerate() {
            if changed {
                self.prepare_media(index);
                self.after_host_edit(index);
            }
        }
        Ok(())
    }

    pub fn enable_floppy_recording_observer(&mut self) {
        self.controller.start_floppy_recording_observer();
    }

    /// Borrow each eligible track once and refill the write reserve outside emulated clocks.
    pub fn collect_changed_tracks(&mut self, fill: impl FnMut(ChangedTrack<'_>)) {
        self.controller.collect_changed_tracks(fill);
        for (drive, spare) in self.controller.drives.iter().zip(&mut self.media_spares) {
            if drive.needs_track_reserve() {
                spare.refill(drive.motion.clock_hz);
            }
        }
    }

    pub fn finish_floppy_recording(&mut self, index: usize) {
        self.controller.finish_floppy_recording(index);
    }

    pub fn finish_floppy_recordings(&mut self) {
        self.controller.finish_floppy_recordings();
    }

    pub fn reuse_floppy_recording_observer(&mut self, previous: &mut Self) {
        self.controller
            .reuse_floppy_recording_observer(&mut previous.controller);
    }

    pub fn restore_manual_recording_progress(&mut self, progress: FloppyRecordingProgress) {
        for index in 0..FLOPPY_DRIVE_COUNT {
            self.synchronize(index);
        }
        self.controller.restore_manual_recording_progress(progress);
        for index in 0..FLOPPY_DRIVE_COUNT {
            self.after_host_edit(index);
        }
    }

    pub fn restore_floppy_recording_progress(&mut self, progress: FloppyRecordingProgress) {
        self.controller.restore_floppy_recording_progress(progress);
    }

    pub fn with_track_storage<Output>(
        &self,
        mut tracks: impl FnMut(usize) -> Output,
    ) -> FloppyController<FloppyDrive<Output>> {
        let mut state = self.controller.with_track_storage(&mut tracks);
        for (drive, deadline) in state.drives.iter_mut().zip(&self.drives) {
            drive.advance_quiet(self.cck.wrapping_sub(deadline.last));
        }
        state
    }

    /// Take the drives that started a seek, produced READ or accepted a write sample.
    pub fn take_activity(&mut self) -> [bool; FLOPPY_DRIVE_COUNT] {
        core::mem::take(&mut self.activity)
    }

    pub fn floppy_recording_progress(&self) -> FloppyRecordingProgress {
        self.controller.floppy_recording_progress()
    }

    /// Check for open or uncollected recordings without changing their state.
    pub fn recording_pending(&self, drive: usize) -> bool {
        self.controller.recording.has_pending(drive)
    }

    pub fn has_eligible_track_changes(&self, drive: usize) -> bool {
        self.controller.recording.has_eligible(drive)
    }

    /// Count changed tracks still attached to their mounts.
    pub fn pending_track_count(&self) -> Option<usize> {
        self.controller.recording.pending_track_count()
    }

    pub fn sample_ciaa_port_a_inputs(&self) -> u8 {
        self.sense
    }

    fn update_sense(&mut self, levels: u8) {
        if self.sense != levels {
            self.sense = levels;
            self.sense_pending = self.captured_sense != Some(levels);
        }
    }

    /// Take the final resolved levels at the motherboard capture boundary.
    pub fn take_drive_sense_change(&mut self) -> Option<u8> {
        if self.sense_pending {
            self.sense_pending = false;
            self.captured_sense = Some(self.sense);
            Some(self.sense)
        } else {
            None
        }
    }

    /// Restore the capture baseline from the receiver's pending or delivered port byte.
    pub fn restore_captured_drive_sense(&mut self, port_a: u8) {
        let captured = port_a & crate::STATUS_RELEASED;
        self.captured_sense = Some(captured);
        self.sense_pending = self.sense != captured;
    }

    /// Set the source levels that will arrive together at the next input phase.
    pub fn capture_inputs(&mut self, inputs: FloppyInputs) {
        self.controller.pins.incoming = Some(inputs);
    }

    /// Publish READ and INDEX together. Mounted media owns both lines until the
    /// drive phase publishes its release. An external source can then drive them.
    pub fn publish_disk_signals(
        &mut self,
        source: DiskSignalSource,
        read_data_high: bool,
        index_high: bool,
    ) {
        let media_output_active = &mut self.controller.media_output_active;
        let publish = match source {
            DiskSignalSource::SimulatedDrives { has_media } => {
                let had_media = *media_output_active;
                *media_output_active = has_media;
                had_media || has_media
            }
            DiskSignalSource::ExternalConnector => !*media_output_active,
        };
        if publish {
            self.controller.pins.read_data_high = read_data_high;
            self.controller.pins.index_high = index_high;
        }
    }

    /// Deliver the previous capture together, before this CCK's engines run.
    pub fn sample_input_pins(&mut self) {
        let pins = &mut self.controller.connector.pins;
        let Some(input) = pins.incoming.take() else {
            return;
        };
        pins.write_data_high = input.write_data_high;
        let gate_changed = input.write_enable_high != pins.write_enable_high;
        if input.control == pins.control_input && !gate_changed {
            return;
        }
        pins.control_input = input.control;
        pins.write_enable_high = input.write_enable_high;
        self.deliver_controls(input.control, gate_changed);
    }

    fn deliver_controls(&mut self, levels: u8, gate_changed: bool) {
        let controls = self.controller.control_states(levels);
        let now = self.cck.wrapping_add(1);
        let mut pins_changed = false;
        for (index, control) in controls.into_iter().enumerate() {
            let drive = &self.controller.drives[index];
            if control.selected == drive.selected
                && control.motor_on == drive.motor_on
                && !(control.selected
                    && (gate_changed || control.side != drive.side || control.step.is_some()))
            {
                continue;
            }
            // Apply the incoming levels at the boundary. The first tick of
            // travel, recording and recovery still belongs to the drive phase.
            self.synchronize(index);
            let drive = &mut self.controller.drives[index];
            self.activity[index] |= drive.apply_control(control);
            let output = &mut self.drives[index].output;
            let sense = drive.sense_output(index != 0);
            let index_high = drive.index_high();
            let has_media = drive.connected && drive.tracks().is_some();
            pins_changed |= output.sense != sense
                || output.index_high != index_high
                || output.has_media != has_media;
            output.has_media = has_media;
            output.sense = sense;
            output.index_high = index_high;
            self.queue.remove(index);
            self.predict(index, self.cck);
        }
        self.controller.prev_ciab_prb = levels;
        // When a physical action is also due, that tick resolves all drives
        // together after performing it. Otherwise the input supplies the edge.
        if pins_changed && self.queue.0[0].is_none_or(|entry| entry.cck != now) {
            self.resolve_outputs();
        }
    }

    fn prepare_media(&mut self, index: usize) {
        let drive = &mut self.controller.drives[index];
        let spare = &mut self.media_spares[index];
        if !drive.needs_track_reserve() {
            *spare = TrackSpare::default();
            return;
        }
        let clock_hz = drive.motion.clock_hz;
        if let Some(tracks) = &mut drive.track_data {
            let mut silent = 0;
            for track in tracks {
                track.prepare_for_write(clock_hz);
                silent += usize::from(track.timing() == TrackTiming::Silent);
            }
            // Keep one physical buffer available for the write that detects
            // an overflowing changed-track list, even if every track used one.
            let surfaces = CHANGED_TRACK_CAPACITY + 1;
            spare.prepare(clock_hz, silent.min(surfaces), surfaces);
        }
    }

    /// Clock an independent connector.
    pub fn step_cck(&mut self) {
        self.sample_input_pins();
        self.step_at(self.cck.wrapping_add(1));
    }

    /// Attach an independently clocked mechanism to the motherboard at this instant.
    pub fn rebase_cck(&mut self, cck: u64) {
        let offset = cck.wrapping_sub(self.cck);
        for timing in &mut self.drives {
            timing.last = timing.last.wrapping_add(offset);
        }
        for entry in self.queue.0.iter_mut().flatten() {
            entry.cck = entry.cck.wrapping_add(offset);
            if let DriveAction::ReleaseRead {
                following: Some((cck, _)),
            } = &mut entry.action
            {
                *cck = cck.wrapping_add(offset);
            }
        }
        self.cck = cck;
    }

    /// Advance to the next motherboard CCK after the input delivery phase.
    pub fn step_at(&mut self, now: u64) {
        self.cck = now;
        if self.queue.0[0].is_some_and(|entry| entry.cck == now) {
            self.service_due(now);
        }
    }

    fn service_due(&mut self, now: u64) {
        while let Some(entry) = self.queue.0[0].filter(|entry| entry.cck == now) {
            self.service(entry);
        }
        self.resolve_outputs();
    }

    fn service(&mut self, entry: DriveDeadline) {
        self.queue.pop();
        match entry.action {
            DriveAction::ReleaseRead { following } => {
                self.drives[entry.drive].output.read_high = true;
                if let Some((cck, action)) = following {
                    self.queue.insert(
                        self.cck,
                        DriveDeadline {
                            cck,
                            drive: entry.drive,
                            action: DriveAction::Physical(action),
                        },
                    );
                }
            }
            DriveAction::Physical(_reason) => {
                // One physical tick handles coincident head, spindle and surface effects in order.
                self.step_drive(entry.drive, entry.cck);
            }
        }
    }

    fn step_drive(&mut self, index: usize, now: u64) {
        let drive = &mut self.controller.drives[index];
        let timing = &mut self.drives[index];
        drive.advance_quiet(now.wrapping_sub(1).wrapping_sub(timing.last));
        timing.output = drive.step_outputs(
            &self.controller.connector.pins,
            &mut self.controller.recording,
            &mut self.media_spares[index],
            index,
            &mut self.activity[index],
        );
        timing.last = now;
        self.predict(index, now);
    }

    fn predict(&mut self, index: usize, now: u64) {
        let drive = &self.controller.drives[index];
        let following = drive.next_event(!self.controller.pins.write_enable_high);
        let next = if !self.drives[index].output.read_high
            && following.is_none_or(|(ticks, _)| ticks > 1)
        {
            Some((
                1,
                DriveAction::ReleaseRead {
                    following: following.map(|(ticks, action)| (now.wrapping_add(ticks), action)),
                },
            ))
        } else {
            following.map(|(ticks, action)| (ticks, DriveAction::Physical(action)))
        };
        if let Some((ticks, action)) = next {
            self.queue.insert(
                self.cck,
                DriveDeadline {
                    cck: now.wrapping_add(ticks),
                    drive: index,
                    action,
                },
            );
        }
    }

    fn combined_outputs(&self) -> DriveOutputs {
        let mut output = self.drives[0].output;
        if self.external_outputs {
            for drive in &self.drives[1..] {
                output.merge(drive.output);
            }
        }
        output
    }

    fn resolve_outputs(&mut self) {
        let output = self.combined_outputs();
        self.publish_disk_signals(
            DiskSignalSource::SimulatedDrives {
                has_media: output.has_media,
            },
            output.read_high,
            output.index_high,
        );
        self.update_sense(output.sense);
    }
}
impl Default for ScheduledFloppy {
    fn default() -> Self {
        Self::new(config::VideoStandard::Pal)
    }
}

impl PartialEq for ScheduledFloppy {
    fn eq(&self, other: &Self) -> bool {
        let observe = |unit: &Self| unit.with_track_storage(|_| ());
        self.captured_sense == other.captured_sense
            && observe(self) == observe(other)
            && self
                .controller
                .drives
                .iter()
                .zip(&other.controller.drives)
                .all(|(left, right)| left.tracks() == right.tracks())
            && self.controller.recording == other.controller.recording
    }
}
