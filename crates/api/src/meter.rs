use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Default)]
pub struct MeterSnapshot {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub requests: u64,
    pub requests_last_minute: u64,
    pub latency_ms_avg: u64,
    pub latency_ms_last: u64,
}

#[derive(Debug)]
pub struct Meter {
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    requests: AtomicU64,
    latency_sum_ms: AtomicU64,
    latency_last_ms: AtomicU64,
    minute_window: AtomicU64,
    minute_bucket: AtomicI64,
    minute_count: AtomicU64,
    minute_previous: AtomicU64,
    started: Instant,
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

impl Meter {
    pub fn new() -> Self {
        Self {
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            requests: AtomicU64::new(0),
            latency_sum_ms: AtomicU64::new(0),
            latency_last_ms: AtomicU64::new(0),
            minute_window: AtomicU64::new(0),
            minute_bucket: AtomicI64::new(0),
            minute_count: AtomicU64::new(0),
            minute_previous: AtomicU64::new(0),
            started: Instant::now(),
        }
    }

    fn current_minute(&self) -> i64 {
        let elapsed = self.started.elapsed().as_secs();
        (elapsed / 60) as i64
    }

    pub fn record_request(&self, bytes_in: u64, bytes_out: u64, latency: Duration) {
        self.bytes_in.fetch_add(bytes_in, Ordering::Relaxed);
        self.bytes_out.fetch_add(bytes_out, Ordering::Relaxed);
        self.requests.fetch_add(1, Ordering::Relaxed);
        let latency_ms = latency.as_millis() as u64;
        self.latency_sum_ms.fetch_add(latency_ms, Ordering::Relaxed);
        self.latency_last_ms.store(latency_ms, Ordering::Relaxed);

        let minute = self.current_minute();
        let previous = self.minute_bucket.load(Ordering::Relaxed);
        if previous != minute {
            let count = self.minute_count.swap(0, Ordering::Relaxed);
            self.minute_previous.store(count, Ordering::Relaxed);
            self.minute_bucket.store(minute, Ordering::Relaxed);
            self.minute_window.store(minute as u64, Ordering::Relaxed);
        }
        self.minute_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_websocket_frame(&self, bytes_in: u64, bytes_out: u64) {
        self.bytes_in.fetch_add(bytes_in, Ordering::Relaxed);
        self.bytes_out.fetch_add(bytes_out, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> MeterSnapshot {
        let requests = self.requests.load(Ordering::Relaxed);
        let latency_sum = self.latency_sum_ms.load(Ordering::Relaxed);
        let mut minute_count = self.minute_count.load(Ordering::Relaxed);
        if self.current_minute() != self.minute_bucket.load(Ordering::Relaxed) {
            minute_count = 0;
        }
        MeterSnapshot {
            bytes_in: self.bytes_in.load(Ordering::Relaxed),
            bytes_out: self.bytes_out.load(Ordering::Relaxed),
            requests,
            requests_last_minute: minute_count,
            latency_ms_avg: if requests == 0 { 0 } else { latency_sum / requests },
            latency_ms_last: self.latency_last_ms.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accumulates_bytes_and_requests() {
        let meter = Meter::new();
        meter.record_request(100, 20, Duration::from_millis(30));
        meter.record_request(50, 10, Duration::from_millis(10));
        meter.record_websocket_frame(7, 3);
        let snapshot = meter.snapshot();
        assert_eq!(snapshot.bytes_in, 157);
        assert_eq!(snapshot.bytes_out, 33);
        assert_eq!(snapshot.requests, 2);
        assert_eq!(snapshot.latency_ms_avg, 20);
        assert_eq!(snapshot.latency_ms_last, 10);
        assert_eq!(snapshot.requests_last_minute, 2);
    }

    #[test]
    fn empty_meter_reports_zero_latency() {
        let meter = Meter::new();
        assert_eq!(meter.snapshot().latency_ms_avg, 0);
    }
}
