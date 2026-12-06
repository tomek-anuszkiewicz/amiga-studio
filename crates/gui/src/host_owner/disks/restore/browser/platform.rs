//! Match saved names and selections authorized on the current browser page.

use super::super::PlayerDisks;
use super::{BoundAdf, DiskChoice};

pub(super) struct Locator<'a>(&'a str);

impl Locator<'_> {
    pub(super) fn is_exact_path(&self) -> bool {
        false
    }

    pub(super) fn matches(&self, disk: &DiskChoice<'_>) -> bool {
        let filename_to_match = self.0.rsplit(['/', '\\']).next().unwrap_or(self.0);
        filename(disk) == Some(filename_to_match)
    }
}

pub(super) fn interpret_locator<'a>(
    saved_locator: Option<&'a str>,
    saved_id: Option<&'a str>,
    _from_ram: bool,
) -> (Option<Locator<'a>>, Option<&'a str>) {
    (saved_locator.map(Locator), saved_id)
}

pub(super) fn additional_authorized_files(_disks: &PlayerDisks) -> &[(String, BoundAdf)] {
    &[]
}

pub(super) fn filename<'a>(disk: &DiskChoice<'a>) -> Option<&'a str> {
    disk.image?.name.as_deref()
}

pub(super) fn file_label(disk: &DiskChoice<'_>) -> Option<String> {
    disk.file?;
    Some(filename(disk).unwrap_or("ADF").to_owned())
}
