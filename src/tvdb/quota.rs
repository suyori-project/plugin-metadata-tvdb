//! Shared quota and backoff for both authentication and metadata calls.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{RATE_LIMIT_BUCKET_NAME, TvdbError};
use reqwest::header::HeaderMap;
use suyori_contracts::buffa::MessageField;
use suyori_contracts::buffa_types::google::protobuf::Timestamp;
use suyori_contracts::suyori::plugin::v1::RateLimitBucket;
use tokio::sync::RwLock;

/// Live HTTP rate-limit snapshot parsed from response headers when present.
#[derive(Debug, Clone)]
pub struct RateLimitSnapshot {
    /// Quota per window.
    pub limit: u32,
    /// Remaining requests in current window.
    pub remaining: u32,
    /// Optional window reset timestamp.
    pub reset_at: Option<Timestamp>,
}

impl RateLimitSnapshot {
    /// Convert to Suyori's Protobuf [`RateLimitBucket`].
    pub fn to_proto(&self) -> RateLimitBucket {
        RateLimitBucket {
            bucket_name: RATE_LIMIT_BUCKET_NAME.to_owned(),
            limit: self.limit,
            remaining: self.remaining,
            reset_at: self
                .reset_at
                .clone()
                .map(MessageField::some)
                .unwrap_or_else(MessageField::none),
            ..Default::default()
        }
    }
}

pub(super) type Budget = RwLock<Option<RateLimitSnapshot>>;

fn deadline(snapshot: &RateLimitSnapshot) -> Option<SystemTime> {
    if snapshot.remaining != 0 {
        return None;
    }
    let reset = snapshot.reset_at.as_ref()?;
    let seconds = u64::try_from(reset.seconds).ok()?;
    let nanos = u32::try_from(reset.nanos).ok()?;
    UNIX_EPOCH.checked_add(Duration::new(seconds, nanos))
}

pub(super) async fn check(budget: &Budget) -> Result<(), TvdbError> {
    let state = budget.read().await;
    if let Some(until) = state.as_ref().and_then(deadline)
        && let Ok(wait) = until.duration_since(SystemTime::now())
    {
        let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
        return Err(TvdbError::RateLimited(format!(
            "TVDB quota exhausted, retry after {seconds}s"
        )));
    }
    Ok(())
}

fn as_timestamp(date: SystemTime) -> Option<Timestamp> {
    let delta = date.duration_since(UNIX_EPOCH).ok()?;
    // Protobuf timestamps are limited to years 0001 through 9999.
    if delta.as_secs() > 253_402_300_799 {
        return None;
    }
    Some(Timestamp {
        seconds: i64::try_from(delta.as_secs()).ok()?,
        nanos: i32::try_from(delta.subsec_nanos()).ok()?,
        ..Default::default()
    })
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok().map(str::trim)
}

fn retry_at(raw: &str, now: SystemTime) -> Option<SystemTime> {
    if let Ok(seconds) = raw.parse::<u64>() {
        now.checked_add(Duration::from_secs(seconds))
    } else {
        httpdate::parse_http_date(raw).ok()
    }
}

pub(super) async fn observe(budget: &Budget, headers: &HeaderMap, throttled: bool) {
    let limit = header(headers, "x-ratelimit-limit").and_then(|s| s.parse::<u32>().ok());
    let remaining = header(headers, "x-ratelimit-remaining").and_then(|s| s.parse::<u32>().ok());
    let now = SystemTime::now();
    let reset = header(headers, "x-ratelimit-reset")
        .and_then(|s| s.parse::<u64>().ok())
        .and_then(|secs| UNIX_EPOCH.checked_add(Duration::from_secs(secs)))
        .and_then(as_timestamp);
    let mut guard = budget.write().await;
    let new = if throttled {
        let retry = header(headers, "retry-after")
            .and_then(|value| retry_at(value, now))
            .and_then(as_timestamp);
        RateLimitSnapshot {
            limit: limit
                .or_else(|| guard.as_ref().map(|old| old.limit))
                .unwrap_or_default(),
            remaining: 0,
            reset_at: retry
                .or(reset)
                .or_else(|| as_timestamp(now + Duration::from_secs(1))),
        }
    } else if let (Some(limit), Some(remaining)) = (limit, remaining) {
        RateLimitSnapshot {
            limit,
            remaining,
            reset_at: reset,
        }
    } else {
        if guard
            .as_ref()
            .and_then(deadline)
            .is_some_and(|time| time <= now)
        {
            *guard = None;
        }
        return;
    };
    // A slower, already in-flight success must not cancel a newer throttle.
    if let Some(until) = guard.as_ref().and_then(deadline)
        && until > now
        && deadline(&new).is_none_or(|next| next <= until)
    {
        return;
    }
    *guard = Some(new);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retry_after_dates_work_without_quota_headers_and_survive_late_success() {
        let budget = Budget::default();
        let mut headers = HeaderMap::new();
        let when = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(5));
        headers.insert("retry-after", when.parse().expect("date header"));
        observe(&budget, &headers, true).await;
        headers.clear();
        headers.insert("x-ratelimit-limit", "100".parse().expect("limit header"));
        headers.insert(
            "x-ratelimit-remaining",
            "40".parse().expect("remaining header"),
        );
        observe(&budget, &headers, false).await;
        let snapshot = budget.read().await.clone().expect("rate bucket");
        assert_eq!(deadline(&snapshot), httpdate::parse_http_date(&when).ok());
        assert!(matches!(
            check(&budget).await,
            Err(TvdbError::RateLimited(_))
        ));
    }
}
