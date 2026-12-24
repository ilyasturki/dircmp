use jiff::Timestamp;
use jiff::tz::TimeZone;

const DATE_PATTERNS: &str = include_str!("date-patterns.tsv");
const DEFAULT_DATE: &str = "%m/%d/%y, %H:%M";
const PRECISE_DATE: &str = "%m/%d/%y, %H:%M:%S.%3f";

pub fn size(bytes: u64) -> String {
    let mut unit = 1u128;
    let mut names = ["B", "KB", "MB", "GB", "TB"].into_iter();
    let mut name = names.next().unwrap_or_default();
    let bytes = u128::from(bytes);
    while bytes >= unit * 1024 {
        let Some(next) = names.next() else { break };
        name = next;
        unit *= 1024;
    }
    if unit > 1 && bytes < 10 * unit {
        let tenths = (bytes * 20 / unit).div_ceil(2);
        format!("{}.{} {name}", tenths / 10, tenths % 10)
    } else {
        format!("{} {name}", (bytes * 2 / unit).div_ceil(2))
    }
}

pub fn duration(elapsed: std::time::Duration) -> String {
    if elapsed.as_millis() < 1000 {
        format!("{}ms", elapsed.as_millis())
    } else {
        format!("{:.1}s", elapsed.as_secs_f64())
    }
}

#[derive(Clone, Debug)]
pub struct DateFormat {
    pattern: &'static str,
    zone: TimeZone,
}

impl DateFormat {
    pub fn new(locale: Option<&str>) -> Self {
        Self {
            pattern: locale.map_or(DEFAULT_DATE, date_pattern),
            zone: TimeZone::system(),
        }
    }

    pub fn precise() -> Self {
        Self {
            pattern: PRECISE_DATE,
            ..Self::new(None)
        }
    }

    pub fn format(&self, milliseconds: i64) -> String {
        Timestamp::from_millisecond(milliseconds)
            .map(|time| {
                time.to_zoned_datetime(self.zone.clone())
                    .strftime(self.pattern)
                    .to_string()
            })
            .unwrap_or_default()
    }
}

fn date_pattern(locale: &str) -> &'static str {
    let mut tag = locale;
    loop {
        let known = DATE_PATTERNS.lines().find_map(|line| {
            let (pattern, tags) = line.split_once('\t')?;
            tags.split(' ')
                .any(|known| known.eq_ignore_ascii_case(tag))
                .then_some(pattern)
        });
        match (known, tag.rsplit_once('-')) {
            (Some(pattern), _) => return pattern,
            (None, Some((parent, _))) => tag = parent,
            (None, None) => return DEFAULT_DATE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_round_half_up() {
        for (bytes, expected) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.0 KB"),
            (1280, "1.3 KB"),
            (10_188, "9.9 KB"),
            (10_200, "10.0 KB"),
            (10_240, "10 KB"),
            (10_752, "11 KB"),
            (1 << 20, "1.0 MB"),
            (5 << 50, "5120 TB"),
        ] {
            assert_eq!(size(bytes), expected);
        }
    }

    #[test]
    fn dates_follow_the_chosen_locale() {
        let format = |locale| {
            DateFormat {
                zone: TimeZone::UTC,
                ..DateFormat::new(locale)
            }
            .format(1_577_934_240_000)
        };
        assert_eq!(format(None), "01/02/20, 03:04");
        assert_eq!(format(Some("fr-FR")), "02/01/20 03:04");
        assert_eq!(format(Some("en-gb")), "02/01/20, 03:04");
        assert_eq!(format(Some("ja-JP")), "20/01/02 03:04");
        assert_eq!(format(Some("nowhere")), "01/02/20, 03:04");
    }
}
