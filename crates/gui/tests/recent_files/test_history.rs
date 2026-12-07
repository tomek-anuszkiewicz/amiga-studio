use super::fixture;
use gui::file_actions::FileHistory;

#[test]
fn rom_picker_uses_nearest_existing_parent_without_changing_the_disk_directory() {
    let path = fixture(
        "picker-directory/removed/nested/firmware.rom",
        &[0x4e, 0x71],
    );
    let directory = path.parent().unwrap();
    let parent = directory.parent().unwrap();
    let existing = parent.parent().unwrap();
    let mut history = FileHistory {
        rom_directory: Some(directory.to_owned()),
        disk_directory: Some(existing.to_owned()),
        ..FileHistory::default()
    };
    assert_eq!(history.rom_picker_directory(), Some(directory));
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(directory).unwrap();
    assert_eq!(history.rom_picker_directory(), Some(parent));
    std::fs::remove_dir(parent).unwrap();
    assert_eq!(history.rom_picker_directory(), Some(existing));
    assert_eq!(history.disk_picker_directory(), Some(existing));
    // An ancestor replaced by a file must also be skipped.
    std::fs::write(parent, []).unwrap();
    assert_eq!(history.rom_picker_directory(), Some(existing));
    std::fs::remove_file(parent).unwrap();
    history.rom_directory = None;
    assert_eq!(history.rom_picker_directory(), None);
    assert_eq!(history.disk_picker_directory(), Some(existing));
}
