//! Match saved names and selections authorized on the current browser page.

use super::super::PlayerDisks;
use super::{BoundAdf, DiskChoice, RestoreMedia};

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
    candidates: &RestoreMedia,
    from_ram: bool,
) -> (Option<Locator<'a>>, Option<&'a str>) {
    // A file from this page can refer to the original selection. Across
    // pages, the filename and current drive assignments identify it.
    let saved_selection = saved_id.filter(|id| {
        from_ram
            || (!candidates.browser_selection_prefix.is_empty()
                && id.starts_with(&candidates.browser_selection_prefix))
    });
    (saved_locator.map(Locator), saved_selection)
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
