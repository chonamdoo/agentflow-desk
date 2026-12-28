use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Debug, Clone)]
struct TokenBucket {
    tokens: f64,
    last_refill: Instant,
}

impl TokenBucket {
    fn new(burst: f64, now: Instant) -> Self {
        Self {
            tokens: burst,
            last_refill: now,
        }
    }

    fn take(&mut self, cost: f64, burst: f64, refill_per_sec: f64, now: Instant) -> bool {
        let elapsed = now.duration_since(self.last_refill).as_secs_f64();
        if elapsed > 0.0 {
            self.tokens = (self.tokens + elapsed * refill_per_sec).min(burst);
            self.last_refill = now;
        }
        if self.tokens + f64::EPSILON >= cost {
            self.tokens = (self.tokens - cost).max(0.0);
            true
        } else {
            false
        }
    }
}

struct KeyedRateLimiterState<K> {
    buckets: HashMap<K, TokenBucket>,
    order: VecDeque<K>,
    capacity: usize,
    burst: f64,
    refill_per_sec: f64,
}

impl<K: Eq + Hash + Clone> KeyedRateLimiterState<K> {
    fn allow(&mut self, key: K, cost: f64, now: Instant) -> bool {
        if let Some(bucket) = self.buckets.get_mut(&key) {
            return bucket.take(cost, self.burst, self.refill_per_sec, now);
        }
        while self.buckets.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.buckets.remove(&oldest);
            } else {
                break;
            }
        }
        let mut bucket = TokenBucket::new(self.burst, now);
        let allowed = bucket.take(cost, self.burst, self.refill_per_sec, now);
        self.buckets.insert(key.clone(), bucket);
        self.order.push_back(key);
        allowed
    }

    fn remove(&mut self, key: &K) {
        self.buckets.remove(key);
    }
}

pub struct KeyedRateLimiter<K> {
    state: Mutex<KeyedRateLimiterState<K>>,
}

impl<K: Eq + Hash + Clone> KeyedRateLimiter<K> {
    pub fn new(capacity: usize, burst: u64, refill_per_sec: u64) -> Self {
        Self {
            state: Mutex::new(KeyedRateLimiterState {
                buckets: HashMap::new(),
                order: VecDeque::new(),
                capacity: capacity.max(1),
                burst: burst as f64,
                refill_per_sec: refill_per_sec as f64,
            }),
        }
    }

    pub fn allow(&self, key: K, cost: u64) -> bool {
        self.allow_at(key, cost, Instant::now())
    }

    pub fn allow_at(&self, key: K, cost: u64, now: Instant) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.allow(key, cost as f64, now)
    }

    pub fn remove(&self, key: &K) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn rate_limiter_enforces_burst_refill_and_bounded_eviction() {
        let limiter = KeyedRateLimiter::new(2, 2, 1);
        let t0 = Instant::now();
        assert!(limiter.allow_at("ip1", 1, t0));
        assert!(limiter.allow_at("ip1", 1, t0));
        assert!(!limiter.allow_at("ip1", 1, t0));
        assert!(limiter.allow_at("ip1", 1, t0 + Duration::from_secs(1)));

        assert!(limiter.allow_at("ip2", 1, t0));
        assert!(limiter.allow_at("ip3", 1, t0));
        let state = limiter.state.lock().unwrap();
        assert!(state.buckets.len() <= 2);
    }
}
