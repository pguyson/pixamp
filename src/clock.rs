//! The **Clock**: local time and date in the Omarchy language, plus extra zones.

use chrono::{DateTime, Datelike, TimeZone, Timelike, Utc};

/// The clock for one time zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockText {
    /// 24-hour time, for example `14:05`.
    pub time: String,
    /// Weekday, day and month in the language, for example `Wed 24 Dec` or
    /// `พุธ 24 ธันวาคม`.
    pub date: String,
}

const EN_WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const EN_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const TH_WEEKDAYS: [&str; 7] = ["จันทร์", "อังคาร", "พุธ", "พฤหัสบดี", "ศุกร์", "เสาร์", "อาทิตย์"];
const TH_MONTHS: [&str; 12] = [
    "มกราคม",
    "กุมภาพันธ์",
    "มีนาคม",
    "เมษายน",
    "พฤษภาคม",
    "มิถุนายน",
    "กรกฎาคม",
    "สิงหาคม",
    "กันยายน",
    "ตุลาคม",
    "พฤศจิกายน",
    "ธันวาคม",
];

/// Format `datetime` in `lang`. Only `en` and `th` are translated; every other
/// language falls back to English.
pub fn format<Tz: TimeZone>(datetime: DateTime<Tz>, lang: &str) -> ClockText {
    let weekday = datetime.weekday().num_days_from_monday() as usize;
    let month = datetime.month0() as usize;
    let (wd, mo) = if lang == "th" {
        (TH_WEEKDAYS[weekday], TH_MONTHS[month])
    } else {
        (EN_WEEKDAYS[weekday], EN_MONTHS[month])
    };
    ClockText {
        time: format!("{:02}:{:02}", datetime.hour(), datetime.minute()),
        date: format!("{} {} {}", wd, datetime.day(), mo),
    }
}

/// The clocks to show: local time first, then each IANA name in `zones` (for
/// example `Asia/Bangkok`). An unknown zone name is skipped.
pub fn now(lang: &str, zones: &[String]) -> Vec<ClockText> {
    let mut clocks = vec![format(chrono::Local::now(), lang)];
    for name in zones {
        if let Ok(tz) = name.parse::<chrono_tz::Tz>() {
            clocks.push(format(Utc::now().with_timezone(&tz), lang));
        }
    }
    clocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DateTime<Utc> {
        // 2026-12-24 is a Thursday (UTC+7 puts Bangkok at 21:05).
        Utc.with_ymd_and_hms(2026, 12, 24, 14, 5, 0).unwrap()
    }

    #[test]
    fn english() {
        let c = format(sample(), "en");
        assert_eq!(c.date, "Thu 24 Dec");
        assert_eq!(c.time, "14:05");
    }

    #[test]
    fn thai() {
        let c = format(sample(), "th");
        assert_eq!(c.date, "พฤหัสบดี 24 ธันวาคม");
        assert_eq!(c.time, "14:05");
    }

    #[test]
    fn unknown_lang_falls_back_to_english() {
        let c = format(sample(), "xx");
        assert_eq!(c.date, "Thu 24 Dec");
    }

    #[test]
    fn extra_zone() {
        let bangkok = "Asia/Bangkok".parse::<chrono_tz::Tz>().unwrap();
        let c = format(sample().with_timezone(&bangkok), "en");
        assert_eq!(c.time, "21:05");
        assert_eq!(c.date, "Thu 24 Dec");
    }

    #[test]
    fn unknown_zone_is_skipped() {
        let zones = vec!["Nope/Nowhere".to_string(), "Asia/Bangkok".to_string()];
        let c = now("en", &zones);
        assert_eq!(c.len(), 2);
    }
}
