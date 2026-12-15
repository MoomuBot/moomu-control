//! YouTube uses HTTP 403 for both daily quota and short-term rate limits.
//! https://developers.google.com/youtube/v3/docs/errors
//! https://developers.google.com/youtube/v3/determine_quota_cost

use crate::error::{Error, Result};
use chrono::{DateTime, Datelike, NaiveDate, Weekday};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    /// UTC Unix seconds. The wall clock keeps advancing while the computer sleeps.
    pub until: i64,
    pub daily: bool,
}

impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.daily {
            "YouTube’s daily API quota has been used. Updates resume automatically after midnight Pacific."
        } else {
            "YouTube asked Control to slow down. Updates will resume automatically."
        })
    }
}

#[derive(Default)]
pub(super) struct Limits {
    current: Option<Limit>,
    backoff: i64,
}

impl Limits {
    pub(super) fn check(&self, now: i64) -> Result<()> {
        if let Some(limit) = self.current.filter(|l| l.until > now) {
            return Err(Error::YouTubeLimit(limit));
        }
        Ok(())
    }

    pub(super) fn success(&mut self) {
        *self = Self::default();
    }

    pub(super) fn rejected(
        &mut self,
        now: i64,
        status: u16,
        retry: Option<&str>,
        body: String,
    ) -> Error {
        let normalized = body.to_ascii_lowercase();
        // Newer Google errors can label a daily bucket RATE_LIMIT_EXCEEDED.
        // The limit's unit is more specific than the envelope's reason.
        let details = serde_json::from_str::<Value>(&body).ok();
        let mut per_day = false;
        let mut short = false;
        for d in details
            .as_ref()
            .and_then(|v| v["error"]["details"].as_array())
            .into_iter()
            .flatten()
        {
            let meta = &d["metadata"];
            let name = meta["quota_limit"]
                .as_str()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let unit = meta["quota_unit"].as_str().unwrap_or_default();
            per_day |= name.contains("perday") || unit.split('/').any(|s| matches!(s, "d" | "day"));
            short |= name.contains("perminute")
                || name.contains("persecond")
                || unit
                    .split('/')
                    .any(|s| matches!(s, "s" | "min" | "minute" | "second"));
        }
        let rate = short
            || [
                "ratelimitexceeded",
                "rate_limit_exceeded",
                "rate limit",
                "per minute",
                "per second",
            ]
            .iter()
            .any(|k| normalized.contains(k));
        let daily = per_day
            || (!rate
                && [
                    "quotaexceeded",
                    "quota_exceeded",
                    "dailylimitexceeded",
                    "daily_limit_exceeded",
                    "daily quota",
                ]
                .iter()
                .any(|k| normalized.contains(k)));
        if status != 429 && !rate && !daily && !normalized.contains("resource_exhausted") {
            return Error::Unauthorized {
                status,
                body: body.chars().take(500).collect(),
            };
        }

        // Respect both forms of Retry-After, and Google's google.rpc.RetryInfo.
        let promised = retry.and_then(|s| {
            let s = s.trim();
            s.parse::<u32>()
                .ok()
                .map(|secs| now + i64::from(secs))
                .or_else(|| DateTime::parse_from_rfc2822(s).ok().map(|d| d.timestamp()))
        });
        let delay = details
            .as_ref()
            .and_then(|v| v["error"]["details"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|d| {
                d["retryDelay"]
                    .as_str()?
                    .strip_suffix('s')?
                    .parse::<f64>()
                    .ok()
            })
            .filter(|s| s.is_finite() && (0.0..=u32::MAX as f64).contains(s))
            .map(|s| now + s.ceil() as i64)
            .max();
        self.backoff = (self.backoff * 2).clamp(60, 15 * 60);
        let earliest = if daily {
            next_reset(now)
        } else {
            now + self.backoff
        };
        let limit = Limit {
            until: earliest.max(promised.unwrap_or(0)).max(delay.unwrap_or(0)),
            daily,
        };
        self.current = Some(limit);
        Error::YouTubeLimit(limit)
    }
}

// Quota resets at Pacific midnight. US daylight saving starts at 02:00 on
// the second Sunday in March and ends at 02:00 on the first Sunday in November.
// At midnight on the transition day the previous offset still applies.
fn next_reset(now: i64) -> i64 {
    let today = DateTime::from_timestamp(now, 0)
        .expect("valid system date")
        .date_naive();
    for date in [today, today.succ_opt().unwrap()] {
        let march = NaiveDate::from_weekday_of_month_opt(date.year(), 3, Weekday::Sun, 2).unwrap();
        let november =
            NaiveDate::from_weekday_of_month_opt(date.year(), 11, Weekday::Sun, 1).unwrap();
        let offset = if date > march && date <= november {
            7
        } else {
            8
        };
        let reset = date
            .and_hms_opt(offset, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp();
        if reset > now {
            return reset;
        }
    }
    unreachable!("tomorrow's Pacific midnight is in the future")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::twitch::parse_rfc3339;

    fn stamp(date: &str) -> i64 {
        parse_rfc3339(date).unwrap()
    }

    #[test]
    fn uses_the_specific_google_quota_bucket() {
        let daily = r#"{"error":{"details":[{"reason":"RATE_LIMIT_EXCEEDED","metadata":{"quota_limit":"QueriesPerDayPerProject"}}]}}"#;
        let brief = r#"{"error":{"errors":[{"reason":"quotaExceeded"}],"details":[{"metadata":{"quota_unit":"1/min/{project}"}}]}}"#;
        assert!(matches!(
            Limits::default().rejected(0, 429, None, daily.into()),
            Error::YouTubeLimit(Limit { daily: true, .. })
        ));
        assert!(matches!(
            Limits::default().rejected(0, 403, None, brief.into()),
            Error::YouTubeLimit(Limit { daily: false, .. })
        ));
    }

    #[test]
    fn daily_limit_expires_at_the_next_pacific_midnight_even_over_dst() {
        for (date, reset) in [
            ("2026-03-08T07:59:59Z", "2026-03-08T08:00:00Z"),
            ("2026-03-08T08:00:00Z", "2026-03-09T07:00:00Z"),
            ("2026-11-01T07:00:00Z", "2026-11-02T08:00:00Z"),
            ("2026-12-31T17:00:00Z", "2027-01-01T08:00:00Z"),
        ] {
            let mut gate = Limits::default();
            let err = gate.rejected(
                stamp(date),
                403,
                None,
                r#"{"error":{"errors":[{"reason":"quotaExceeded"}]}}"#.into(),
            );
            assert!(
                matches!(err, Error::YouTubeLimit(Limit { daily: true, until }) if until == stamp(reset))
            );
            assert!(gate.check(stamp(reset) - 1).is_err());
            assert!(gate.check(stamp(reset)).is_ok());
        }
    }

    #[test]
    fn rate_limits_distinguish_permissions_and_obey_retry_hints() {
        let mut gate = Limits::default();
        let denied = gate.rejected(
            0,
            403,
            None,
            r#"{"error":{"errors":[{"reason":"forbidden"}]}}"#.into(),
        );
        assert!(denied.is_unauthorized());
        assert!(gate.check(0).is_ok());
        for (now, status, header, reason, expected) in [
            (0, 403, Some("90"), "userRateLimitExceeded", 90),
            (90, 429, None, "RESOURCE_EXHAUSTED", 210),
            (210, 403, None, "RATE_LIMIT_EXCEEDED", 450),
            (450, 429, Some("Thu, 01 Jan 1970 00:30:00 GMT"), "", 1800),
        ] {
            let err = gate.rejected(now, status, header, reason.into());
            assert!(
                matches!(err, Error::YouTubeLimit(Limit { daily:false,until }) if until == expected)
            );
        }
        gate.success();
        let retry =
            r#"{"error":{"details":[{"reason":"RATE_LIMIT_EXCEEDED"},{"retryDelay":"88.1s"}]}}"#;
        let err = gate.rejected(1800, 403, None, retry.into());
        assert!(matches!(
            err,
            Error::YouTubeLimit(Limit {
                daily: false,
                until: 1889
            })
        ));
    }
}
