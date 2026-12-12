use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Longest wait `reserve` returns. Far beyond any real wait, yet safe to add to an `Instant`.
const MAX_WAIT: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// Token-bucket rate limiter (bytes/second). A rate of 0 means unlimited.
/// Callers may go into "debt" and then sleep it off, so arbitrarily large chunks work.
pub struct RateLimiter {
    rate: AtomicU64,
    state: Mutex<(f64, Instant)>,
    /// Signalled on every rate change: a wait computed at the old rate is void.
    changed: watch::Sender<()>,
}

impl RateLimiter {
    pub fn new(rate: u64) -> Self {
        RateLimiter {
            rate: AtomicU64::new(rate),
            state: Mutex::new((0.0, Instant::now())),
            changed: watch::channel(()).0,
        }
    }
    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }
    /// Takes effect at once: old debt is forgotten and everyone waiting in `acquire` starts over
    /// at the new rate.
    pub fn set_rate(&self, rate: u64) {
        {
            let mut st = self.state.lock().unwrap();
            if self.rate.swap(rate, Ordering::Relaxed) == rate {
                return;
            }
            *st = (0.0, Instant::now());
        }
        self.changed.send_replace(());
    }
    /// Reserve `n` bytes and return how long the caller must wait. A caller that only sleeps that
    /// long does not notice a rate change; prefer `acquire`.
    pub fn reserve(&self, n: u64) -> Duration {
        if self.rate() == 0 {
            return Duration::ZERO;
        }
        let mut st = self.state.lock().unwrap();
        // Read again under the lock, so that rate and debt belong together.
        let rate = self.rate() as f64;
        if rate <= 0.0 {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let burst = (rate / 8.0).max(16384.0);
        st.0 = (st.0 + now.duration_since(st.1).as_secs_f64() * rate).min(burst);
        st.1 = now;
        st.0 -= n as f64;
        if st.0 < 0.0 {
            Duration::try_from_secs_f64(-st.0 / rate).map_or(MAX_WAIT, |d| d.min(MAX_WAIT))
        } else {
            Duration::ZERO
        }
    }
    /// Wait until `n` bytes may pass. Drop the future to cancel.
    pub async fn acquire(&self, n: u64) {
        while self.rate() != 0 {
            // Subscribed before reserving: a change from here on ends the sleep.
            let mut changed = self.changed.subscribe();
            let wait = self.reserve(n);
            if wait.is_zero() {
                return;
            }
            tokio::select! {
                _ = tokio::time::sleep(wait) => return,
                _ = changed.changed() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn limits_rate() {
        let l = RateLimiter::new(200_000);
        let t = Instant::now();
        for _ in 0..20 {
            l.acquire(20_000).await; // 400 KB total at 200 KB/s ~= 2s minus burst
        }
        let s = t.elapsed().as_secs_f64();
        assert!(s > 1.6 && s < 4.0, "took {s}");
    }
    #[test]
    fn unlimited() {
        assert!(RateLimiter::new(0).reserve(1 << 30).is_zero());
    }
    #[tokio::test]
    async fn a_rate_change_restarts_the_wait_at_the_new_rate() {
        let l = std::sync::Arc::new(RateLimiter::new(1));
        let waiting: Vec<_> = (0..4)
            .map(|_| {
                let l = l.clone();
                tokio::spawn(async move { l.acquire(50_000).await })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(100)).await;
        // Setting the same rate again changes nothing.
        l.set_rate(1);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(waiting.iter().all(|w| !w.is_finished()));
        // 200 KB at 200 KB/s: released soon, but still paced.
        let t = Instant::now();
        l.set_rate(200_000);
        for w in waiting {
            tokio::time::timeout(Duration::from_secs(5), w)
                .await
                .expect("still asleep at the old rate")
                .unwrap();
        }
        let s = t.elapsed().as_secs_f64();
        assert!(s > 0.6, "not paced at the new rate: {s}");
    }
    #[tokio::test]
    async fn removing_the_limit_releases_a_waiter_and_lowering_it_holds_one() {
        let l = RateLimiter::new(1);
        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(l.acquire(1 << 30), async { l.set_rate(0) })
        })
        .await
        .expect("still asleep at the old rate");
        l.set_rate(1 << 20);
        let held = tokio::time::timeout(Duration::from_millis(600), async {
            tokio::join!(l.acquire(300 << 10), async { l.set_rate(1) })
        });
        assert!(held.await.is_err(), "the lower limit was ignored");
    }
    #[test]
    fn huge_waits_saturate() {
        let l = RateLimiter::new(1);
        for _ in 0..3 {
            let wait = l.reserve(u64::MAX);
            assert_eq!(wait, MAX_WAIT);
            // Callers turn the wait into a deadline.
            assert!(Instant::now().checked_add(wait).is_some());
        }
    }
}
