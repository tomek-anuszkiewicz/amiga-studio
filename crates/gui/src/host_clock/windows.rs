use windows::core::HSTRING;
use windows::Foundation::{DateTime, TimeSpan};
use windows::Globalization::DateTimeFormatting::DateTimeFormatter;

pub(super) fn local_save_times(timestamps: &[u64]) -> Vec<Option<String>> {
    let formatters = DateTimeFormatter::ShortDate().and_then(|date| {
        let time = DateTimeFormatter::LongTime()?;
        Ok((date, time))
    });
    timestamps
        .iter()
        .map(|&seconds| {
            let (date, time) = formatters.as_ref().ok()?;
            format_save_time(seconds, date, time, None)
        })
        .collect()
}

pub fn format_save_time(
    seconds: u64,
    date: &DateTimeFormatter,
    time: &DateTimeFormatter,
    zone: Option<&HSTRING>,
) -> Option<String> {
    let ticks = i64::try_from(seconds)
        .ok()?
        .checked_mul(DateTime::TICKS_PER_SECOND)?;
    let instant = DateTime::UNIX_EPOCH.checked_add(TimeSpan::from_ticks(ticks))?;
    let format = |formatter: &DateTimeFormatter| match zone {
        Some(zone) => formatter.FormatUsingTimeZone(instant, zone).ok(),
        None => formatter.Format(instant).ok(),
    };
    let date = format(date)?.to_string_lossy();
    let time = format(time)?.to_string_lossy();
    let label = format!("{date} {time}");
    let label = label.trim();
    (!label.is_empty()).then(|| label.to_owned())
}
