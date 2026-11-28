use super::{desktop::GuestFrame, Case, Desktop};
use std::time::Duration;

const DF1: usize = 1;
const DF2: usize = 2;
// The PAL pointer moves two framebuffer pixels per guest mouse step.
const SOURCE_DF1: (usize, usize) = (158, 232);
const TARGET_DF2: (usize, usize) = (218, 328);
const GO: (usize, usize) = (84, 142);
const CLEAR_OF_CONTROLS: (usize, usize) = (280, 375);
const CONTROL_PRESS_FIELDS: u64 = 3;
const CONTROL_RELEASE_FIELDS: u64 = 12;
const RESULT_RENDER_FIELDS: u64 = 10;
const BLACK: u32 = 0x000000;
const CONTROL_GREEN: u32 = 0x229922;
const STATUS_GREEN: u32 = 0x33ff33;
const TRACK_PENDING_YELLOW: u32 = 0xffcc00;
const TRACK_ZERO: [u8; 5] = [6, 9, 9, 9, 6];

// X-Copy v1.2 draws eight-pixel-wide characters at twice their native size.
// Each hexadecimal byte is one row of the named text, from top to bottom.
const DOSCOPY: [u64; 7] = [
    0xf86c6666666cf8,
    0x386cc6c6c66c38,
    0x3c6670380e663c,
    0x3c66c0c0c0663c,
    0x386cc6c6c66c38,
    0xfc66667c6060f0,
    0xc3c3663c18183c,
];
const CYLINDER_00: [u64; 2] = [0x78ccdcfceccc78, 0x78ccdcfceccc78];
const CYLINDER_79: [u64; 2] = [0xfccc0c18303030, 0x78cccc7c0c1870];
const BOTH: [u64; 4] = [
    0xfc66667c6666fc,
    0x386cc6c6c66c38,
    0x7e5a181818183c,
    0x6666667e666666,
];
const OPERATION_COMPLETE: [u64; 21] = [
    0x386cc6c6c66c3800,
    0x0000dc66667c60f0,
    0x00003c667e603c00,
    0x0000ec766660f000,
    0x00003c061e663b00,
    0x08183e18181a0c00,
    0x1800381818183c00,
    0x00003c6666663c00,
    0x00007c6666666600,
    0,
    0x00003c6660663c00,
    0x00003c6666663c00,
    0x000066776b636300,
    0x0000dc66667c60f0,
    0x3818181818183c00,
    0x00003c667e603c00,
    0x08183e18181a0c00,
    0x00003c667e603c00,
    0,
    0x183c3c1818001800,
    0x183c3c1818001800,
];

fn rgb(frame: &GuestFrame, x: usize, y: usize) -> u32 {
    frame.pixels[y * frame.width + x] & 0x00ff_ffff
}

fn text_at(
    frame: &GuestFrame,
    x: usize,
    y: usize,
    height: usize,
    ink: u32,
    glyphs: &[u64],
) -> bool {
    glyphs.iter().enumerate().all(|(index, glyph)| {
        (0..height).all(|row| {
            let mask = (glyph >> (8 * (height - row - 1))) as u8;
            (0..8).all(|column| {
                let expected = if mask & (0x80 >> column) == 0 {
                    BLACK
                } else {
                    ink
                };
                rgb(frame, x + 16 * index + 2 * column, y + 2 * row) == expected
            })
        })
    })
}

fn xcopy_title(frame: &GuestFrame) -> bool {
    frame.width == 720
        && frame.height == 568
        // Sample the logo and its green "RELEASE V1.2" caption.
        && rgb(frame, 200, 50) == 0x888888
        && rgb(frame, 520, 56) == 0x999999
        && rgb(frame, 506, 380) == 0x336633
}

fn doscopy_settings(frame: &GuestFrame) -> bool {
    xcopy_title(frame)
        && text_at(frame, 288, 160, 7, CONTROL_GREEN, &CYLINDER_00)
        && text_at(frame, 374, 160, 7, CONTROL_GREEN, &CYLINDER_79)
        && text_at(frame, 446, 160, 7, CONTROL_GREEN, &BOTH)
        && text_at(frame, 112, 160, 7, CONTROL_GREEN, &DOSCOPY)
        && text_at(frame, 224, 160, 7, CONTROL_GREEN, &[0])
}

fn copy_drives_selected(frame: &GuestFrame) -> bool {
    rgb(frame, 161, 236) == 0xffff00
        && rgb(frame, 99, 236) == 0xdddddd
        && rgb(frame, 223, 236) == 0xdddddd
        && rgb(frame, 99, 336) == 0x999999
        && rgb(frame, 161, 336) == 0x999999
}

fn verify_selected(frame: &GuestFrame) -> bool {
    copy_drives_selected(frame)
        // The second target click draws a white V on the red-orange bulb.
        && rgb(frame, 221, 331) == 0xffffff
        && rgb(frame, 221, 333) == 0xffffff
        && rgb(frame, 223, 335) == 0xffff00
        && rgb(frame, 222, 338) == 0xee2200
}

fn track_results(
    frame: &GuestFrame,
    invalid_since: &mut [[Option<u64>; 80]; 2],
) -> ([usize; 2], Option<(usize, usize, u64)>) {
    let mut completed = [0, 0];
    let mut persistent = None;
    for (side, (left, invalid_tracks)) in [340, 528].into_iter().zip(invalid_since).enumerate() {
        for (cylinder, first_invalid) in invalid_tracks.iter_mut().enumerate() {
            let x = left + 16 * (cylinder % 10);
            let y = 238 + 16 * (cylinder / 10);
            let mut blank = true;
            let mut complete_zero = true;
            let mut pending_zero = true;
            for (row, mask) in TRACK_ZERO.into_iter().enumerate() {
                for column in 0..4 {
                    let pixel = rgb(frame, x + 2 * column, y + 2 * row);
                    blank &= pixel == BLACK;
                    let is_ink = mask & (8 >> column) != 0;
                    let expected = if is_ink { STATUS_GREEN } else { BLACK };
                    complete_zero &= pixel == expected;
                    pending_zero &= pixel == expected || (is_ink && pixel == TRACK_PENDING_YELLOW);
                }
            }
            if complete_zero {
                completed[side] += 1;
            }
            // Yellow is an intermediate result. A green zero counts as complete.
            if pending_zero || blank {
                *first_invalid = None;
            } else {
                let first = *first_invalid.get_or_insert(frame.field);
                if frame.field.saturating_sub(first) >= RESULT_RENDER_FIELDS {
                    persistent.get_or_insert((side, cylinder, first));
                }
            }
        }
    }
    (completed, persistent)
}

fn status_visible(frame: &GuestFrame) -> bool {
    (404..420)
        .step_by(2)
        .any(|y| (74..682).step_by(2).any(|x| rgb(frame, x, y) != BLACK))
}

pub(super) fn copy(case: &Case, desktop: &mut Desktop) -> Result<(), String> {
    desktop.wait_for(
        "X-Copy v1.2 with DOSCOPY, both sides and cylinders 00–79",
        Duration::from_secs(90),
        doscopy_settings,
    )?;
    desktop.set_writable(DF2)?;
    desktop.calibrate_pointer()?;

    select_drives(desktop)?;
    desktop.click_for_fields(TARGET_DF2.0, TARGET_DF2.1, CONTROL_PRESS_FIELDS)?;
    desktop.move_pointer(CLEAR_OF_CONTROLS.0, CLEAR_OF_CONTROLS.1)?;
    desktop.wait_for(
        "DF1 source and DF2 target with Verify",
        Duration::from_secs(5),
        |frame| doscopy_settings(frame) && verify_selected(frame),
    )?;
    complete_copy(case, desktop)
}

fn select_drives(desktop: &mut Desktop) -> Result<(), String> {
    let source_released =
        desktop.click_for_fields(SOURCE_DF1.0, SOURCE_DF1.1, CONTROL_PRESS_FIELDS)?;
    desktop.move_pointer(CLEAR_OF_CONTROLS.0, CLEAR_OF_CONTROLS.1)?;
    desktop.wait_for(
        "DF1 source and cleared target lamps after releasing the source button",
        Duration::from_secs(5),
        |frame| {
            frame.field.saturating_sub(source_released) >= CONTROL_RELEASE_FIELDS
                && doscopy_settings(frame)
                && copy_drives_selected(frame)
                && rgb(frame, 222, 338) == 0x999999
        },
    )?;

    desktop.click_for_fields(TARGET_DF2.0, TARGET_DF2.1, CONTROL_PRESS_FIELDS)?;
    desktop.move_pointer(CLEAR_OF_CONTROLS.0, CLEAR_OF_CONTROLS.1)?;
    desktop.wait_for(
        "DF1 source and amber DF2 target lamp",
        Duration::from_secs(5),
        |frame| {
            doscopy_settings(frame)
                && copy_drives_selected(frame)
                && rgb(frame, 222, 338) == 0xee9900
        },
    )
}

fn complete_copy(case: &Case, desktop: &mut Desktop) -> Result<(), String> {
    let selected = desktop.frame().ok_or("Missing X-Copy selection frame")?;
    desktop.save_frame(
        &case
            .directory
            .join(format!("xcopy-selection-{}.png", selected.field)),
    )?;

    desktop.click_for_fields(GO.0, GO.1, CONTROL_PRESS_FIELDS)?;
    let mut progress = [0, 0];
    let mut observed_copy = false;
    let mut outcome = Ok(());
    let mut invalid_tracks = [[None; 80]; 2];
    let mut invalid_status = None;
    let wait = desktop.wait_for("completed X-Copy DOSCOPY and Verify", Duration::from_secs(420), |frame| {
        if !xcopy_title(frame) {
            invalid_tracks = [[None; 80]; 2];
            invalid_status = None;
            return false;
        }
        let (counts, persistent_track) = track_results(frame, &mut invalid_tracks);
        progress = counts;
        if let Some((side, cylinder, first)) = persistent_track {
            let side = ["upper", "lower"][side];
            outcome = Err(format!(
                "X-Copy showed a persistent track issue at cylinder {cylinder}, {side} side, from field {first} through {} with {progress:?} completed tracks. See the last guest framebuffer for the code.",
                frame.field
            ));
            return true;
        }
        let complete = text_at(frame, 74, 404, 8, STATUS_GREEN, &OPERATION_COMPLETE);
        if progress[0] > 0 && progress[1] > 0 && !observed_copy {
            observed_copy = progress != [80, 80];
            if observed_copy {
                println!("X-Copy showed completed tracks on both sides at field {}: {progress:?}", frame.field);
            }
        }
        if complete && progress == [80, 80] && observed_copy {
            return true;
        }
        if !complete && !status_visible(frame) {
            invalid_status = None;
            return false;
        }
        let (previously_complete, first) = invalid_status.get_or_insert((complete, frame.field));
        if complete != *previously_complete {
            (*previously_complete, *first) = (complete, frame.field);
        }
        if frame.field.saturating_sub(*first) < RESULT_RENDER_FIELDS {
            return false;
        }
        outcome = Err(if complete {
            format!(
                "X-Copy displayed Operation complete !! from field {first} through {} with {progress:?} completed tracks and observed progress {observed_copy}",
                frame.field
            )
        } else {
            format!(
                "X-Copy displayed a guest status other than Operation complete !! from field {first} through {} with {progress:?} completed tracks. See the last guest framebuffer for the message.",
                frame.field
            )
        });
        true
    });
    wait.map_err(|error| {
        format!("{error}. Last completed track counts (upper, lower): {progress:?}")
    })?;
    outcome?;
    let complete = desktop.frame().ok_or("Missing X-Copy completion frame")?;
    desktop.save_frame(
        &case
            .directory
            .join(format!("xcopy-complete-{}.png", complete.field)),
    )?;
    println!("X-Copy DOSCOPY and Verify displayed Operation complete !! and 80 green zeroes on each side");
    desktop.verify_mounted_copy(case, DF2, false)?;
    if !desktop.read_only(DF1) {
        return Err("DF1 source was writable after the copy".into());
    }
    Ok(())
}
