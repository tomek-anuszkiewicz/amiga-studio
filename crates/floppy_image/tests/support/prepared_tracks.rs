//! Compare prepared timing and magnetic bits with an ADF source in codec tests.

use floppy_image::{prepare_tracks, PreparedTrack, VideoStandard};

pub fn prepared_tracks_match_adf(
    tracks: &[PreparedTrack],
    bytes: &[u8],
    standard: VideoStandard,
) -> Result<bool, String> {
    let source = prepare_tracks(bytes, standard)?;
    let sector_bits = match standard {
        VideoStandard::Pal => 101_339,
        VideoStandard::Ntsc => 102_272,
    };
    Ok(tracks.len() == source.len()
        && tracks
            .iter()
            .zip(&source)
            .all(|(track, source)| tracks_match(track, source, sector_bits)))
}

fn tracks_match(track: &PreparedTrack, source: &PreparedTrack, sector_bits: u32) -> bool {
    match (track, source) {
        (PreparedTrack::Empty, PreparedTrack::Empty) => true,
        (
            PreparedTrack::Sector { packed_bits },
            PreparedTrack::Sector {
                packed_bits: source,
            },
        ) => equal_meaningful_bits(packed_bits, source, sector_bits),
        (
            PreparedTrack::Raw {
                bit_count,
                packed_bits,
            },
            PreparedTrack::Raw {
                bit_count: source_count,
                packed_bits: source,
            },
        ) => bit_count == source_count && equal_meaningful_bits(packed_bits, source, *bit_count),
        _ => false,
    }
}

fn equal_meaningful_bits(left: &[u8], right: &[u8], count: u32) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let complete = (count / u8::BITS) as usize;
    let tail = count % u8::BITS;
    left[..complete] == right[..complete]
        && (tail == 0 || (left[complete] ^ right[complete]) >> (u8::BITS - tail) == 0)
}
