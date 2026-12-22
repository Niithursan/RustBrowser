//! Whether a busy server is asked once more.

use crate::Answer;
use std::time::Duration;

/// The longest wait a server may ask for and still be asked once more by itself.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

/// The wait a busy server asks for, if it is a short one. Only a number of seconds
/// counts: a date would be judged by two clocks that need not agree.
pub fn short_wait(answer: &Answer) -> Option<Duration> {
    if !matches!(answer.status, 429 | 503) {
        return None;
    }
    let mut named = answer.values("retry-after");
    let (Some(seconds), None) = (named.next(), named.next()) else {
        return None;
    };
    let seconds = str::from_utf8(seconds.trim_ascii()).ok()?;
    // `parse` would take a sign too.
    if !seconds.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let wait = Duration::from_secs(seconds.parse().ok()?);
    (wait <= LONGEST_WAIT).then_some(wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_short_wait_in_seconds_counts() {
        let wait = |status, values: &[&str]| {
            let named = |value: &&str| ("retry-after".to_owned(), value.as_bytes().to_vec());
            let headers = values.iter().map(named).collect();
            short_wait(&Answer { status, headers }).map(|wait| wait.as_secs())
        };
        assert_eq!(wait(429, &[" 10 "]), Some(10));
        assert_eq!(wait(503, &["007"]), Some(7));
        for values in [
            &[][..],
            &["11"],
            &["+5"],
            &["-1"],
            &["1.5"],
            &["5, 5"],
            &["\u{665}"],
            &[""],
            &["Tue, 22 Dec 2026 12:00:00 GMT"],
            &["5", "5"],
        ] {
            assert_eq!(wait(429, values), None, "{values:?}");
        }
        for status in [200, 302, 404, 500, 502] {
            assert_eq!(wait(status, &["5"]), None, "{status}");
        }
    }
}
