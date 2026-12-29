//! Just enough calendar to say which day was some days ago.

/// The day `days` after 1970-01-01, as `YYYY-MM-DD`.
pub fn ymd(days: u64) -> String {
    let (mut year, mut left) = (1970, days);
    let leap = |y: u64| y.is_multiple_of(4) && !y.is_multiple_of(100) || y.is_multiple_of(400);
    while left >= 365 + u64::from(leap(year)) {
        left -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if left < length {
            break;
        }
        left -= length;
        month += 1;
    }
    format!("{year}-{month:02}-{:02}", left + 1)
}

#[cfg(test)]
mod tests {
    use super::ymd;

    #[test]
    fn days_since_1970() {
        let days = [0, 58, 59, 364, 365, 11_016, 11_017, 19_782, 19_783, 20_816];
        let dates = [
            "1970-01-01",
            "1970-02-28",
            "1970-03-01",
            "1970-12-31",
            "1971-01-01",
            "2000-02-29",
            "2000-03-01",
            "2024-02-29",
            "2024-03-01",
            "2026-12-29",
        ];
        assert_eq!(days.map(ymd), dates);
    }
}
