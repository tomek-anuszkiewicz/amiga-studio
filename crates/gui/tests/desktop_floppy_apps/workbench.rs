use super::{desktop::GuestFrame, Case, Desktop};
use std::{fs, time::Duration};

const COPY: &str = "copy source: to target: all quiet";
const TYPE: &str = "type target:known.txt";
const PAYLOAD: &str = "DESKTOP-FLOPPY-PAYLOAD-20261126";
const BOOT_TIMEOUT: Duration = Duration::from_secs(240);
const SHELL_TIMEOUT: Duration = Duration::from_secs(45);
const COPY_TIMEOUT: Duration = Duration::from_secs(300);
const CLEAR_OF_SHELL: (usize, usize) = (480, 420);

pub(super) fn copy(case: &Case, desktop: &mut Desktop) -> Result<(), String> {
    let topaz = Topaz::read(case)?;
    wait_for_desktop(desktop, &topaz)?;
    mount_volume(case, desktop, &topaz, 1, "source.adf", "Source")?;
    mount_volume(case, desktop, &topaz, 2, "target.adf", "Target")?;
    open_shell(desktop, &topaz)?;

    desktop.type_command(COPY)?;
    let rejected =
        ["write protected", "write-protected", "Write Protected"].map(|text| topaz.pattern(text));
    let cancel = [topaz.pattern("Cancel"), topaz.pattern("CANCEL")];
    let mut requester = None;
    desktop.wait_for(
        "AmigaDOS write-protection requester with Cancel",
        SHELL_TIMEOUT,
        |frame| {
            let Some((_, rejection_row)) = rejected.iter().find_map(|text| text.find(frame)) else {
                return false;
            };
            // The requester can draw its message in an earlier field than its buttons.
            requester = cancel
                .iter()
                .find_map(|text| text.positions(frame, rejection_row + 1).next());
            requester.is_some()
        },
    )?;
    desktop.save_frame(&case.directory.join("workbench-write-protected.png"))?;
    let (x, y) = requester.ok_or("Missing Cancel label in the write-protection requester")?;
    desktop.click(x + 20, y + 7)?;
    desktop.move_pointer(CLEAR_OF_SHELL.0, CLEAR_OF_SHELL.1)?;
    let command = topaz.pattern(COPY);
    let prompts = Prompt::new(&topaz);
    desktop.wait_for(
        "Shell prompt after the protected COPY",
        SHELL_TIMEOUT,
        |frame| shell_returned(frame, &command, &prompts, 1),
    )?;
    let first_return = desktop.frame().ok_or("Missing protected COPY frame")?.field;
    desktop.verify_mounted_copy(case, 2, true)?;

    desktop.set_writable(2)?;
    desktop.log_drive_protection(2, "After the player enabled writing");
    desktop.type_command(COPY)?;
    let system_request = topaz.pattern("System Request");
    let volume = topaz.pattern("Volume");
    let target = topaz.pattern("Target");
    let protection = topaz.pattern("is write protected");
    let mut rejected_again = false;
    desktop.wait_for(
        "Shell prompt or requester after the writable COPY",
        COPY_TIMEOUT,
        |frame| {
            if frame.field <= first_return {
                return false;
            }
            // The first COPY left a write-protection error line in Shell. Look for
            // the new system requester's three aligned lines about the Target volume.
            rejected_again = system_request.find(frame).is_some_and(|(_, title_row)| {
                target.positions(frame, title_row + 21).any(|(x, row)| {
                    x + protection.width <= frame.width
                        && row + 34 < frame.height
                        && volume.at(frame, x, row - 20)
                        && protection.at(frame, x, row + 20)
                })
            });
            rejected_again || shell_returned(frame, &command, &prompts, 2)
        },
    )?;
    if rejected_again {
        let field = desktop
            .frame()
            .ok_or("Missing writable COPY requester frame")?
            .field;
        desktop.log_drive_protection(2, "After the writable COPY was rejected");
        return Err(format!(
            "Workbench rejected the writable COPY at field {field}: Volume Target is write protected"
        ));
    }
    desktop.save_frame(&case.directory.join("workbench-copy-return.png"))?;
    desktop.verify_mounted_copy(case, 2, false)
}

pub(super) fn cold_boot(case: &Case, desktop: &mut Desktop) -> Result<(), String> {
    let topaz = Topaz::read(case)?;
    wait_for_desktop(desktop, &topaz)?;
    mount_volume(case, desktop, &topaz, 2, "target.adf", "Target")?;
    open_shell(desktop, &topaz)?;
    desktop.type_command(TYPE)?;
    let type_echo = topaz.pattern(TYPE);
    let payload = topaz.pattern(PAYLOAD);
    let prompts = Prompt::new(&topaz);
    desktop.wait_for(
        "TYPE output line and following Shell prompt",
        SHELL_TIMEOUT,
        |frame| {
            let Some((_, command_y)) = type_echo.find(frame) else {
                return false;
            };
            let Some((_, output_y)) = payload.find(frame) else {
                return false;
            };
            output_y > command_y && prompts.present_after(frame, output_y)
        },
    )?;
    desktop.save_frame(&case.directory.join("workbench-cold-boot-type.png"))
}

fn wait_for_desktop(desktop: &mut Desktop, topaz: &Topaz) -> Result<(), String> {
    let title = topaz.pattern("free memory");
    let volume = topaz.pattern("Workbench1.3");
    wait_for_icon(
        desktop,
        topaz,
        "Workbench1.3 desktop",
        BOOT_TIMEOUT,
        0,
        |frame| {
            title.find(frame).is_some_and(|(_, y)| y < 60) && desktop_icon(&volume, frame).is_some()
        },
    )
}

fn mount_volume(
    case: &Case,
    desktop: &mut Desktop,
    topaz: &Topaz,
    drive: usize,
    file: &str,
    name: &str,
) -> Result<(), String> {
    let volume = topaz.pattern(name);
    desktop.mount_protected_disk(drive, &case.directory.join(file))?;
    wait_for_icon(
        desktop,
        topaz,
        &format!("{name} disk icon after inserting DF{drive}"),
        SHELL_TIMEOUT,
        50,
        |frame| desktop_icon(&volume, frame).is_some(),
    )?;
    let field = desktop
        .frame()
        .ok_or("Missing Workbench volume frame")?
        .field;
    println!("Workbench recognized the {name} disk at field {field}");
    Ok(())
}

fn desktop_icon(pattern: &Pattern, frame: &GuestFrame) -> Option<(usize, usize)> {
    // Workbench puts mounted disks with their captions along the right edge.
    pattern
        .positions(frame, 60)
        .find(|&(x, _)| x > frame.width / 2)
}

fn wait_for_icon(
    desktop: &mut Desktop,
    topaz: &Topaz,
    stage: &str,
    timeout: Duration,
    settled_fields: u64,
    present: impl Fn(&GuestFrame) -> bool,
) -> Result<(), String> {
    // The initial guest pointer can obscure the first letters of the title.
    let system_request = topaz.pattern("tem Request");
    let disk_error = topaz.pattern("has a read/write error");
    let validation_error = topaz.pattern("Error validating disk");
    let unreadable = topaz.pattern("Disk is unreadable");
    let disk_names = ["Source", "Target"].map(|name| (name, topaz.pattern(name)));
    let mut first_seen = None;
    let mut failure = None;
    desktop.wait_for(&format!("{stage} or a disk requester"), timeout, |frame| {
        if let Some((_, requester_row)) = system_request.find(frame) {
            if let Some((_, error_row)) = disk_error
                .find(frame)
                .filter(|&(_, row)| row > requester_row)
            {
                let disk = disk_names.iter().find_map(|(name, pattern)| {
                    pattern
                        .find(frame)
                        .filter(|&(_, row)| row > requester_row && row < error_row)
                        .map(|_| *name)
                });
                failure = Some(
                    disk.map_or("A floppy volume has a read/write error".into(), |name| {
                        format!("Volume {name} has a read/write error")
                    }),
                );
                return true;
            }
            if let Some((_, heading_row)) = validation_error.find(frame) {
                if heading_row > requester_row
                    && unreadable
                        .find(frame)
                        .is_some_and(|(_, row)| row > heading_row)
                {
                    failure = Some("Error validating disk. Disk is unreadable".into());
                    return true;
                }
            }
        }
        if !present(frame) {
            first_seen = None;
            return false;
        }
        frame
            .field
            .saturating_sub(*first_seen.get_or_insert(frame.field))
            >= settled_fields
    })?;
    if let Some(message) = failure {
        return Err(format!(
            "{stage}: Workbench showed a System Request: {message}"
        ));
    }
    Ok(())
}

fn open_shell(desktop: &mut Desktop, topaz: &Topaz) -> Result<(), String> {
    let volume = topaz.pattern("Workbench1.3");
    let (x, y) = desktop
        .frame()
        .and_then(|frame| desktop_icon(&volume, frame))
        .ok_or("Workbench1.3 disk icon was lost after mounting the data disks")?;
    desktop.double_click(x + 45, y - 18)?;

    let label = topaz.pattern("Shell");
    let mut shell_icon = None;
    desktop.wait_for(
        "Shell icon in the Workbench disk window",
        SHELL_TIMEOUT,
        |frame| {
            shell_icon = label.find(frame);
            shell_icon.is_some()
        },
    )?;
    let (x, y) = shell_icon.unwrap();
    desktop.double_click(x + 18, y - 14)?;
    desktop.move_pointer(CLEAR_OF_SHELL.0, CLEAR_OF_SHELL.1)?;

    let shell_title = topaz.pattern("AmigaShell");
    let prompts = Prompt::new(topaz);
    desktop.wait_for(
        "AmigaShell window and command prompt",
        SHELL_TIMEOUT,
        |frame| {
            shell_title
                .find(frame)
                .is_some_and(|(_, title_y)| prompts.present_after(frame, title_y))
        },
    )
}

fn shell_returned(
    frame: &GuestFrame,
    command: &Pattern,
    prompts: &Prompt,
    attempts: usize,
) -> bool {
    let echoes = command.matches(frame, 0);
    echoes.len() >= attempts
        && echoes
            .last()
            .is_some_and(|(_, row)| prompts.present_after(frame, *row))
}

struct Prompt {
    starts: [Pattern; 9],
    end: Pattern,
}

impl Prompt {
    fn new(topaz: &Topaz) -> Self {
        Self {
            starts: std::array::from_fn(|index| topaz.pattern(&format!("{}.", index + 1))),
            end: topaz.pattern(">"),
        }
    }

    fn present_after(&self, frame: &GuestFrame, row: usize) -> bool {
        // The Workbench disk sets the prompt to "%N.%S> ". Find the task number,
        // current directory and delimiter on the same text row.
        self.starts.iter().any(|start| {
            start.matches(frame, row + 1).iter().any(|&(x, y)| {
                (x + 16..(x + 336).min(frame.width - 8))
                    .step_by(8)
                    .any(|x| self.end.at(frame, x, y))
            })
        })
    }
}

struct Topaz(Vec<u8>);

impl Topaz {
    fn read(case: &Case) -> Result<Self, String> {
        fs::read(case.directory.join("kickstart.rom"))
            .map(Self)
            .map_err(|error| {
                format!("Read the validated Kickstart for its resident Topaz font: {error}")
            })
    }

    fn pattern(&self, text: &str) -> Pattern {
        // The manifest-pinned Kickstart 34.5 ROM has eight rows of Topaz glyph
        // bytes with a 192-byte row stride. This reads the font from the input,
        // so the test can recognize visible guest text without OCR dependencies.
        let font_offset = 0x9114;
        let mut foreground = Vec::new();
        let mut background = Vec::new();
        for (index, character) in text.bytes().enumerate() {
            for row in 0..8 {
                let bits = self.0[font_offset + 192 * row + usize::from(character)];
                for column in 0..8 {
                    let points = if bits & (0x80 >> column) != 0 {
                        &mut foreground
                    } else {
                        &mut background
                    };
                    points.push((index * 8 + column, row * 2));
                }
            }
        }
        Pattern {
            width: text.len() * 8,
            foreground,
            background,
        }
    }
}

struct Pattern {
    width: usize,
    foreground: Vec<(usize, usize)>,
    background: Vec<(usize, usize)>,
}

impl Pattern {
    fn at(&self, frame: &GuestFrame, x: usize, y: usize) -> bool {
        let pixel = |&(dx, dy)| frame.pixels[(y + dy) * frame.width + x + dx];
        let foreground = pixel(&self.foreground[0]);
        let background = pixel(&self.background[0]);
        foreground != background
            && self
                .foreground
                .iter()
                .all(|point| pixel(point) == foreground)
            && self
                .background
                .iter()
                .all(|point| pixel(point) == background)
    }

    fn positions<'a>(
        &'a self,
        frame: &'a GuestFrame,
        start_row: usize,
    ) -> impl Iterator<Item = (usize, usize)> + 'a {
        let width = self.width;
        // The PAL Workbench draws 8x8 Topaz glyphs with one texture sample per
        // horizontal pixel and two per non-interlaced vertical raster line.
        (start_row.next_multiple_of(2)..frame.height.saturating_sub(15))
            .step_by(2)
            .flat_map(move |y| (0..frame.width.saturating_sub(width - 1)).map(move |x| (x, y)))
            .filter(|&(x, y)| self.at(frame, x, y))
    }

    fn find(&self, frame: &GuestFrame) -> Option<(usize, usize)> {
        self.positions(frame, 0).next()
    }

    fn matches(&self, frame: &GuestFrame, start_row: usize) -> Vec<(usize, usize)> {
        self.positions(frame, start_row).collect()
    }
}
