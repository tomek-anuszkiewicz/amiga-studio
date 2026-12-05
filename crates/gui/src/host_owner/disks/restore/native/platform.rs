//! Match saved paths and previously authorized sources on native hosts.

use super::super::PlayerDisks;
use super::{BoundAdf, DiskChoice, DiskFile, RestoreMedia};
use std::path::{self, Path};

pub(super) enum Locator<'a> {
    ExactPath(&'a Path),
    Filename(&'a str),
}

impl Locator<'_> {
    pub(super) fn is_exact_path(&self) -> bool {
        matches!(self, Self::ExactPath(_))
    }

    pub(super) fn matches(&self, disk: &DiskChoice<'_>) -> bool {
        match self {
            Self::ExactPath(saved) => disk.file.is_some_and(|DiskFile::Native(selected)| {
                path::absolute(selected).is_ok_and(|absolute| absolute == *saved)
            }),
            Self::Filename(saved) => filename(disk) == Some(*saved),
        }
    }
}

pub(super) fn interpret_locator<'a>(
    saved_locator: Option<&'a str>,
    saved_id: Option<&'a str>,
    _candidates: &RestoreMedia,
    from_ram: bool,
) -> (Option<Locator<'a>>, Option<&'a str>) {
    let locator = saved_locator.map(|locator| {
        if locator.contains(['/', '\\', ':']) {
            Locator::ExactPath(Path::new(locator))
        } else {
            Locator::Filename(locator)
        }
    });
    let saved_selection =
        saved_id.filter(|_| from_ram && !locator.as_ref().is_some_and(Locator::is_exact_path));
    (locator, saved_selection)
}

pub(super) fn additional_authorized_files(disks: &PlayerDisks) -> &[(String, BoundAdf)] {
    &disks.authorized
}

pub(super) fn filename<'a>(disk: &DiskChoice<'a>) -> Option<&'a str> {
    if let Some(DiskFile::Native(path)) = disk.file {
        return path.file_name()?.to_str();
    }
    disk.image?.name.as_deref()
}

pub(super) fn file_label(disk: &DiskChoice<'_>) -> Option<String> {
    let DiskFile::Native(path) = disk.file?;
    Some(path.display().to_string())
}
