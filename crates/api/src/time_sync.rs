use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::Mutex;

use crate::error::ApiError;
use crate::public_rest::PublicClient;

#[derive(Debug)]
pub struct TimeSync {
    offset_ms: AtomicI64,
    last_sync: Mutex<Option<Instant>>,
    last_rtt_ms: AtomicI64,
}

impl Default for TimeSync {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeSync {
    pub fn new() -> Self {
        TimeSync { offset_ms: AtomicI64::new(0), last_sync: Mutex::new(None), last_rtt_ms: AtomicI64::new(0) }
    }

    pub fn local_now_ms() -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as i64).unwrap_or(0)
    }

    pub fn now_ms(&self) -> i64 {
        Self::local_now_ms() + self.offset_ms.load(Ordering::Relaxed)
    }

    pub fn offset_ms(&self) -> i64 {
        self.offset_ms.load(Ordering::Relaxed)
    }

    pub fn last_rtt_ms(&self) -> i64 {
        self.last_rtt_ms.load(Ordering::Relaxed)
    }

    pub async fn synchronize(&self, client: &PublicClient) -> Result<i64, ApiError> {
        let before = Self::local_now_ms();
        let server = client.server_time().await?;
        let after = Self::local_now_ms();
        let rtt = (after - before).max(0);
        let midpoint = before + rtt / 2;
        let offset = server.server_time - midpoint;
        if offset.abs() > 60_000 {
            return Err(ApiError::Config(format!("selisih jam perangkat dengan bursa terlalu besar: {offset} ms")));
        }
        self.offset_ms.store(offset, Ordering::Relaxed);
        self.last_rtt_ms.store(rtt, Ordering::Relaxed);
        *self.last_sync.lock().await = Some(Instant::now());
        Ok(offset)
    }

    pub async fn is_stale(&self, max_age: Duration) -> bool {
        match *self.last_sync.lock().await {
            Some(instant) => instant.elapsed() > max_age,
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_clock_is_in_milliseconds() {
        let now = TimeSync::local_now_ms();
        assert!(now > 1_600_000_000_000);
    }

    #[test]
    fn offset_is_applied_to_now() {
        let sync = TimeSync::new();
        sync.offset_ms.store(1_500, Ordering::Relaxed);
        let delta = sync.now_ms() - TimeSync::local_now_ms();
        assert!(dt::abs(delta - 1_500) <= 5);
    }

    mod dt {
        pub fn abs(value: i64) -> i64 {
            if value < 0 {
                -value
            } else {
                value
            }
        }
    }

    #[tokio::test]
    async fn unsynced_clock_is_stale() {
        let sync = TimeSync::new();
        assert!(sync.is_stale(Duration::from_secs(60)).await);
    }
}
