//! KDE's wording for a job's numbers, in our own code (docs/plan-notifications.md S6): the sizes as
//! `KFormat::formatByteSize` writes them by default (IEC units, one decimal; bytes without), the speed as JobDetails.qml
//! (`"%1/s"`), the amounts as JobDetails.qml (`"%2 of %1"`, `"%3 of %2 files"`, `"%1 files"`), the time left as
//! HeadingButtons.qml `generateRemainingText` (`"%1 s remaining"`, `"%1 min remaining"`, `"%1 h remaining"`, nothing
//! under half a second or past 5 hours), and the percentage as `"%1%"`.
//!
//! Two simplifications, both only in how numbers look: counts are written without a thousands separator (KDE uses the
//! locale's), and English only (KDE translates).

/// KFormat's IEC units above bytes.
const UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

/// `KFormat::formatByteSize(n)` with its defaults: "512 B", "1.0 KiB", "1.2 GiB".
pub fn byte_size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut value = n as f64;
    let mut unit = 0;
    value /= 1024.0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// JobDetails.qml: `"%1/s"` of the byte size.
pub fn speed(bytes_per_second: u64) -> String {
    format!("{}/s", byte_size(bytes_per_second))
}

/// HeadingButtons.qml `generateRemainingText`: from the bytes still to go and the speed; None when there is no speed,
/// nothing left, under half a second, or 5 hours or more.
pub fn remaining(total_bytes: u64, processed_bytes: u64, speed: u64) -> Option<String> {
    if speed == 0 || total_bytes <= processed_bytes {
        return None;
    }
    let eta = (total_bytes - processed_bytes) as f64 / speed as f64;
    if eta < 0.5 {
        None
    } else if eta < 60.0 {
        Some(format!("{} s remaining", eta.round()))
    } else if eta < 3600.0 {
        Some(format!("{} min remaining", (eta / 60.0).round()))
    } else if eta < 5.0 * 3600.0 {
        Some(format!("{} h remaining", (eta / 3600.0).round()))
    } else {
        None
    }
}

/// The unit of an amount (JobDetails.qml's rows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Bytes,
    Files,
    Dirs,
    Items,
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// JobDetails.qml: one row of "how much": shown when something was processed or more than one is expected; "X of Y"
/// while the processed amount is within the total, else the one number known. None = the row is not shown.
pub fn amount(processed: u64, total: u64, unit: Unit) -> Option<String> {
    if processed == 0 && total <= 1 {
        return None;
    }
    let (one, many) = match unit {
        Unit::Bytes => ("", ""),
        Unit::Files => ("file", "files"),
        Unit::Dirs => ("folder", "folders"),
        Unit::Items => ("item", "items"),
    };
    let both = processed > 0 && total > 0 && processed <= total;
    Some(match (unit, both) {
        (Unit::Bytes, true) => format!("{} of {}", byte_size(processed), byte_size(total)),
        (Unit::Bytes, false) => byte_size(if processed > 0 { processed } else { total }),
        // "%3 of %2 files": plural by the total
        (_, true) => format!("{processed} of {}", plural(total, one, many)),
        (_, false) => plural(if processed > 0 { processed } else { total }, one, many),
    })
}

/// The percentage as KDE writes it.
pub fn percent(p: u32) -> String {
    format!("{p}%")
}

/// The separator of the bar's label parts; the card drops parts from the end when the label does not fit.
pub const SEP: &str = " \u{b7} ";

#[cfg(test)]
mod tests {
    use super::*;

    // KFormat::formatByteSize defaults (IEC, precision 1, bytes without decimals)
    #[test]
    fn sizes_as_kformat_writes_them() {
        assert_eq!(byte_size(0), "0 B");
        assert_eq!(byte_size(1023), "1023 B");
        assert_eq!(byte_size(1024), "1.0 KiB");
        assert_eq!(byte_size(1536), "1.5 KiB");
        assert_eq!(byte_size(1_288_490_189), "1.2 GiB");
        assert_eq!(byte_size(3 * 1024 * 1024 * 1024), "3.0 GiB");
        assert_eq!(byte_size(12 * 1024 * 1024), "12.0 MiB");
        assert_eq!(speed(12 * 1024 * 1024), "12.0 MiB/s");
    }

    // HeadingButtons.qml generateRemainingText
    #[test]
    fn the_time_left() {
        assert_eq!(remaining(100, 0, 0), None, "no speed");
        assert_eq!(remaining(100, 100, 10), None, "nothing left");
        assert_eq!(remaining(100, 96, 10), None, "under half a second");
        assert_eq!(remaining(100, 0, 10).as_deref(), Some("10 s remaining"));
        assert_eq!(remaining(1000, 0, 10).as_deref(), Some("2 min remaining"), "100 s rounds to 2 min");
        assert_eq!(remaining(3 * 3600 * 10, 0, 10).as_deref(), Some("3 h remaining"));
        assert_eq!(remaining(5 * 3600 * 10, 0, 10), None, "5 h or more: not shown");
    }

    // JobDetails.qml's rows
    #[test]
    fn the_amounts() {
        assert_eq!(amount(0, 1, Unit::Files), None, "\"1 of 1 file\" is not worth a row");
        assert_eq!(amount(2, 5, Unit::Files).as_deref(), Some("2 of 5 files"));
        assert_eq!(amount(1, 1, Unit::Files).as_deref(), Some("1 of 1 file"));
        assert_eq!(amount(0, 3, Unit::Dirs).as_deref(), Some("3 folders"));
        assert_eq!(amount(7, 3, Unit::Items).as_deref(), Some("7 items"), "past the total: the processed number");
        assert_eq!(amount(1_288_490_189, 3 * 1024 * 1024 * 1024, Unit::Bytes).as_deref(), Some("1.2 GiB of 3.0 GiB"));
        assert_eq!(amount(0, 2048, Unit::Bytes).as_deref(), Some("2.0 KiB"));
        assert_eq!(percent(40), "40%");
    }
}
