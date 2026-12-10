use std::collections::HashMap;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::error::ApiError;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quota {
    pub capacity: f64,
    pub period: Duration,
}

impl Quota {
    pub fn per_minute(limit: u32) -> Self {
        Quota { capacity: f64::from(limit), period: Duration::from_secs(60) }
    }

    pub fn per_second(limit: u32) -> Self {
        Quota { capacity: f64::from(limit), period: Duration::from_secs(1) }
    }

    pub fn refill_per_second(&self) -> f64 {
        if self.period.as_secs_f64() <= 0.0 {
            return self.capacity;
        }
        self.capacity / self.period.as_secs_f64()
    }

    pub fn safe_public() -> Self {
        Quota::per_minute(150)
    }

    pub fn public_endpoint() -> Self {
        Quota::per_minute(180)
    }
}

#[derive(Debug)]
struct Bucket {
    tokens: f64,
    last_refill: Instant,
    quota: Quota,
    consumed_in_window: u64,
}

#[derive(Debug)]
struct Inner {
    buckets: HashMap<String, Bucket>,
}

#[derive(Debug)]
pub struct RateLimiter {
    inner: Mutex<Inner>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimiter {
    pub fn new() -> Self {
        Self { inner: Mutex::new(Inner { buckets: HashMap::new() }) }
    }

    pub async fn acquire(&self, scope: &str, quota: Quota) -> Result<(), ApiError> {
        self.acquire_with_timeout(scope, quota, Duration::from_secs(30)).await
    }

    pub async fn acquire_with_timeout(&self, scope: &str, quota: Quota, timeout: Duration) -> Result<(), ApiError> {
        let deadline = Instant::now() + timeout;
        loop {
            let wait = {
                let mut guard = self.inner.lock().await;
                let bucket = guard.buckets.entry(scope.to_string()).or_insert_with(|| Bucket {
                    tokens: quota.capacity,
                    last_refill: Instant::now(),
                    quota,
                    consumed_in_window: 0,
                });
                if bucket.quota != quota {
                    bucket.quota = quota;
                    bucket.tokens = bucket.tokens.min(quota.capacity);
                }
                let now = Instant::now();
                let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
                bucket.tokens = (bucket.tokens + elapsed * quota.refill_per_second()).min(quota.capacity);
                bucket.last_refill = now;
                if bucket.tokens >= 1.0 {
                    bucket.tokens -= 1.0;
                    bucket.consumed_in_window = bucket.consumed_in_window.saturating_add(1);
                    None
                } else {
                    let deficit = 1.0 - bucket.tokens;
                    let seconds = deficit / quota.refill_per_second();
                    Some(Duration::from_secs_f64(seconds.max(0.001)))
                }
            };
            match wait {
                None => return Ok(()),
                Some(delay) => {
                    if Instant::now() + delay > deadline {
                        return Err(ApiError::RateLimited { scope: scope.to_string() });
                    }
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }

    pub async fn available(&self, scope: &str) -> Option<f64> {
        let guard = self.inner.lock().await;
        guard.buckets.get(scope).map(|bucket| bucket.tokens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn burst_within_capacity_is_allowed() {
        let limiter = RateLimiter::new();
        for _ in 0..5 {
            limiter.acquire("uji", Quota::per_minute(5)).await.expect("izin");
        }
        assert!(limiter.available("uji").await.is_some());
    }

    #[tokio::test]
    async fn over_capacity_times_out() {
        let limiter = RateLimiter::new();
        let quota = Quota { capacity: 1.0, period: Duration::from_secs(3600) };
        limiter.acquire("sempit", quota).await.expect("izin pertama");
        let result = limiter.acquire_with_timeout("sempit", quota, Duration::from_millis(50)).await;
        assert!(matches!(result, Err(ApiError::RateLimited { .. })));
    }

    #[tokio::test]
    async fn separate_scopes_do_not_share_tokens() {
        let limiter = RateLimiter::new();
        let quota = Quota { capacity: 1.0, period: Duration::from_secs(3600) };
        limiter.acquire("a", quota).await.expect("izin a");
        limiter.acquire("b", quota).await.expect("izin b");
    }

    #[test]
    fn refill_rate_matches_period() {
        assert!((Quota::per_minute(180).refill_per_second() - 3.0).abs() < 1e-9);
        assert!((Quota::per_second(20).refill_per_second() - 20.0).abs() < 1e-9);
    }
}
