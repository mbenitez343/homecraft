//! Version ordering for webOS app versions. They are meant to be `x.y.z`, but
//! repositories also carry things like `0.8.4-1`, `2.9.0b` or `1.0.0-rc1`, so
//! versions are compared run by run: digits as numbers, letters as text.
//!
//! `1.0-rc1` < `1.0` = `1` = `1.0.0+5` < `1.0b` < `1.0-1` < `1.1`: the usual
//! words for a pre-release come before the release, any other suffix after it.

use std::cmp::Ordering;

/// One run of a version, in ascending order.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    PreRelease(String),
    /// Zero and "nothing more" are the same: `1` equals `1.0.0`.
    Zero,
    Text(String),
    Number(u64),
}

const PRE_RELEASE: [&str; 8] = [
    "alpha", "beta", "dev", "nightly", "pre", "preview", "rc", "snapshot",
];

pub fn compare(a: &str, b: &str) -> Ordering {
    let (mut xs, mut ys) = (parts(a).into_iter(), parts(b).into_iter());
    loop {
        let (x, y) = (xs.next(), ys.next());
        if x.is_none() && y.is_none() {
            return Ordering::Equal;
        }
        match x.unwrap_or(Part::Zero).cmp(&y.unwrap_or(Part::Zero)) {
            Ordering::Equal => {}
            other => return other,
        }
    }
}

pub fn is_newer(candidate: &str, installed: &str) -> bool {
    compare(candidate, installed) == Ordering::Greater
}

fn parts(v: &str) -> Vec<Part> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    // Semver's build metadata says nothing about which is newer.
    let v = v.split('+').next().unwrap_or(v).to_ascii_lowercase();
    let mut out = Vec::new();
    for piece in v.split(['.', '-', '_']) {
        let mut rest = piece;
        while let Some(c) = rest.chars().next() {
            let digits = c.is_ascii_digit();
            let end = rest
                .find(|c: char| c.is_ascii_digit() != digits)
                .unwrap_or(rest.len());
            let (run, tail) = rest.split_at(end);
            rest = tail;
            out.push(match run.parse::<u64>() {
                Ok(0) => Part::Zero,
                Ok(n) => Part::Number(n),
                Err(_) if digits => Part::Number(u64::MAX),
                Err(_) if PRE_RELEASE.contains(&run) => Part::PreRelease(run.to_owned()),
                Err(_) => Part::Text(run.to_owned()),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering() {
        assert!(is_newer("2.9.0", "2.8.5"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.2.1", "1.2"));
        assert!(!is_newer("1.2.0", "1.2"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(is_newer("1.0.0-2", "1.0.0-1"));
        // a numeric part outranks a text one, so 1.0.1 > 1.0.beta
        assert!(is_newer("1.0.1", "1.0.beta"));
    }

    #[test]
    fn suffixes_sort_the_same_way_whichever_two_are_compared() {
        let ascending: [&[&str]; 9] = [
            &["1.9"],
            &["1.10-beta"],
            &["1.10-rc9"],
            &["1.10-rc10"],
            &["1.10", "1.10.0", "v1.10", "1.10.0+5"],
            &["1.10b"],
            &["1.10-1"],
            &["1.10-2"],
            &["1.11"],
        ];
        for (i, xs) in ascending.iter().enumerate() {
            for (j, ys) in ascending.iter().enumerate() {
                for x in *xs {
                    for y in *ys {
                        assert_eq!(compare(x, y), i.cmp(&j), "{x} and {y}");
                    }
                }
            }
        }
    }
}
