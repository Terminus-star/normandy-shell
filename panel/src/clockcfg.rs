//! A panel clock's settings (plan A6, docs/plan-a6-widgets.md): which date format it shows and where the date sits. Pure: the
//! formatter takes the shared clock's `Fields`, so it is tested without a clock or a display.
//!
//! Plasma's digital clock writes its date with Qt's format letters (`d/M/yy` on 359 and 424, `dd/M/yy` on 473), which glib's
//! `%`-formats cannot spell portably (`%-d` is a GNU extension), so the few letters used are formatted here.

use normandy_common::clock::Fields;

/// Where the date goes relative to the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatePos {
    /// on a second line under the time (Plasma's 40 px panels: 359, 424)
    Below,
    /// on the same line, after the time (Plasma's 30 px top bar, 473)
    Beside,
}

/// One clock widget's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockCfg {
    /// Qt-style date letters, e.g. `d/M/yy` (see `format_date`)
    pub date_format: String,
    pub date: DatePos,
}

impl ClockCfg {
    pub fn new(date_format: &str, date: DatePos) -> Self {
        ClockCfg { date_format: date_format.to_string(), date }
    }
}

/// `fields`' date written with Qt's letters: `d` day (1-31), `dd` day with a leading zero, `M` month (1-12), `MM` month with a
/// leading zero, `yy` two-digit year, `yyyy` full year. Every other character is copied as it is.
pub fn format_date(fields: &Fields, qt: &str) -> String {
    let chars: Vec<char> = qt.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        match (c, run) {
            ('d', 1) => out.push_str(&fields.day.to_string()),
            ('d', 2) => out.push_str(&format!("{:02}", fields.day)),
            ('M', 1) => out.push_str(&fields.month.to_string()),
            ('M', 2) => out.push_str(&format!("{:02}", fields.month)),
            ('y', 2) => out.push_str(&format!("{:02}", fields.year.rem_euclid(100))),
            ('y', 4) => out.push_str(&format!("{:04}", fields.year)),
            // any other run (a letter Plasma's clocks here do not use, or punctuation) is copied unchanged
            _ => out.extend(std::iter::repeat_n(c, run)),
        }
        i += run;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(year: i32, month: i32, day: i32) -> Fields {
        Fields { year, month, day, hour: 9, minute: 5, second: 0 }
    }

    #[test]
    fn plasmas_date_formats_come_out_as_plasma_writes_them() {
        let f = fields(2026, 3, 5);
        assert_eq!(format_date(&f, "d/M/yy"), "5/3/26", "359 and 424");
        assert_eq!(format_date(&f, "dd/M/yy"), "05/3/26", "473");
        assert_eq!(format_date(&f, "dd/MM/yyyy"), "05/03/2026");
        let late = fields(2026, 11, 29);
        assert_eq!(format_date(&late, "d/M/yy"), "29/11/26", "two-digit days and months need no padding");
    }

    #[test]
    fn other_characters_and_letters_are_copied() {
        let f = fields(2009, 12, 31);
        assert_eq!(format_date(&f, "d.M.yy"), "31.12.09", "a two-digit year keeps its leading zero");
        assert_eq!(format_date(&f, "yy - ddd"), "09 - ddd", "an unknown run is copied, not half-read");
        assert_eq!(format_date(&f, ""), "");
    }
}
