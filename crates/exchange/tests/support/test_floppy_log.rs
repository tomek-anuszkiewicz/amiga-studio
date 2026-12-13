use super::{append, FloppyLogEntry, StorageFailure};

#[test]
fn floppy_log_appends_clock_warnings_alongside_existing_failures(
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let path = Some(directory.path());
    append(
        path,
        &FloppyLogEntry::Failure(StorageFailure {
            drive: Some(2),
            medium: Some("Original.adf".into()),
            ..StorageFailure::unpublished("Write disk recording", "File changed on disk")
        }),
    )?;
    let message = "This disk has tracks prepared for NTSC. The machine uses PAL. Disk access may behave differently.";
    append(
        path,
        &FloppyLogEntry::ClockWarning {
            drive: 0,
            message: message.into(),
        },
    )?;
    let contents = std::fs::read_to_string(directory.path().join("floppy-errors.log"))?;
    assert_eq!(
        contents.lines().collect::<Vec<_>>(),
        [
            "Write disk recording | DF2 | Original.adf | File changed on disk | The update did not reach storage.",
            &format!("Warning | DF0 | {message}"),
        ]
    );
    Ok(())
}
