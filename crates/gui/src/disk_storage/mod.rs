//! Prepare media and publish recordings on the GUI host independently of drawing.

use exchange::commands::{CompletedTrack, MediaPrepared, ReadMedia, StorageFailure};
use exchange::machine_config::VideoStandard;
use exchange::media::{DiskSource, PreparedDisk, PreparedTrack};
use floppy_image::{DiskImageFormat, RecordedTrack, UniformTrackGrid};

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
use browser as platform;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::register_packaged_disk;
#[cfg(not(target_arch = "wasm32"))]
use native as platform;
#[cfg(not(target_arch = "wasm32"))]
pub use native::disk_file;
#[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
pub use native::native_disk_observation::native_disk_path;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{read_native_adf, same_native_file};
pub(crate) use platform::GuiDiskHost;

fn codec_video(video: VideoStandard) -> floppy_image::VideoStandard {
    match video {
        VideoStandard::Pal => floppy_image::VideoStandard::Pal,
        VideoStandard::Ntsc => floppy_image::VideoStandard::Ntsc,
    }
}

/// Convert bytes for a caller supplying an in-memory disk fixture or source.
pub fn prepare_disk(
    bytes: &[u8],
    video: VideoStandard,
    name: Option<String>,
) -> Result<PreparedDisk, String> {
    prepare_disk_with_format(bytes, video, name).map(|(disk, _)| disk)
}

fn prepare_disk_with_format(
    bytes: &[u8],
    video: VideoStandard,
    name: Option<String>,
) -> Result<(PreparedDisk, DiskImageFormat), String> {
    let (tracks, format) = floppy_image::prepare_tracks_with_format(bytes, codec_video(video))?;
    let tracks = tracks
        .into_iter()
        .map(|track| match track {
            floppy_image::PreparedTrack::Empty => PreparedTrack::Empty,
            floppy_image::PreparedTrack::Sector { packed_bits } => PreparedTrack::Sector {
                clock_hz: video.color_clock_hz(),
                packed_bits,
            },
            floppy_image::PreparedTrack::Raw {
                bit_count,
                packed_bits,
            } => PreparedTrack::Raw {
                bit_count,
                packed_bits,
            },
        })
        .collect();
    Ok((PreparedDisk { tracks, name }, format))
}

/// Register an in-memory source for validation when the worker requests it.
pub fn disk_image(bytes: Vec<u8>, name: Option<String>) -> DiskSource {
    platform::inline_disk(bytes, name)
}

fn apply_recording(
    format: &DiskImageFormat,
    bytes: &mut Vec<u8>,
    track: &CompletedTrack,
) -> Result<bool, String> {
    let video = [VideoStandard::Pal, VideoStandard::Ntsc]
        .into_iter()
        .find(|standard| standard.color_clock_hz() == track.clock_hz())
        .ok_or("Unsupported video standard in completed disk recording")?;
    let grid = UniformTrackGrid::new(video.color_clock_hz());
    if track.turn_cck() != grid.turn_cck() || track.bit_count() != grid.bit_count() {
        return Err("The recording geometry does not match the video standard".into());
    }
    format.apply_recorded_track(
        bytes,
        track.surface(),
        RecordedTrack {
            standard: codec_video(video),
            packed_bits: track.packed_bits(),
            exceptional_positions: track.exceptional_positions(),
        },
    )
}

fn media_reply(
    request: ReadMedia,
    result: Result<
        (
            Option<PreparedDisk>,
            Option<exchange::media::DiskBinding>,
            Option<String>,
        ),
        String,
    >,
) -> MediaPrepared {
    let (disk, binding, selected_id, error) = match result {
        Ok((disk, binding, selected_id)) => (disk, binding, selected_id, None),
        Err(error) => (None, None, None, Some(error)),
    };
    MediaPrepared {
        request: request.request,
        generation: request.generation,
        drive: request.drive,
        disk_id: request.disk_id,
        video: request.video,
        disk,
        binding,
        selected_id,
        error,
    }
}

fn unauthorized() -> StorageFailure {
    StorageFailure::unpublished(
        "Write disk recording",
        "The original disk mount is no longer authorized",
    )
}
