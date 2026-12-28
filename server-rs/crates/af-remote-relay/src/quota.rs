use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct TokenBucket {
    tokens: f64,
    last_refill: Instant,
}

impl TokenBucket {
    pub fn new(burst: f64, now: Instant) -> Self {
        Self {
            tokens: burst,
            last_refill: now,
        }
    }

    pub fn take(&mut self, cost: f64, burst: f64, refill_per_sec: f64, now: Instant) -> bool {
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

struct BucketEntry {
    bucket: TokenBucket,
    generation: u64,
}

struct KeyedRateLimiterState<K> {
    buckets: HashMap<K, BucketEntry>,
    order: VecDeque<(K, u64)>,
    next_generation: u64,
    capacity: usize,
    burst: f64,
    refill_per_sec: f64,
}

impl<K: Eq + Hash + Clone> KeyedRateLimiterState<K> {
    fn compact_order(&mut self) {
        let buckets = &self.buckets;
        self.order
            .retain(|(k, generation)| buckets.get(k).is_some_and(|e| e.generation == *generation));
    }

    fn maybe_compact(&mut self) {
        let threshold = self.capacity.saturating_mul(4).max(64);
        if self.order.len() > threshold {
            self.compact_order();
        }
    }

    fn allow(&mut self, key: K, cost: f64, now: Instant) -> bool {
        if let Some(entry) = self.buckets.get_mut(&key) {
            return entry
                .bucket
                .take(cost, self.burst, self.refill_per_sec, now);
        }
        while self.buckets.len() >= self.capacity {
            if let Some((oldest_key, oldest_gen)) = self.order.pop_front() {
                if self
                    .buckets
                    .get(&oldest_key)
                    .is_some_and(|e| e.generation == oldest_gen)
                {
                    self.buckets.remove(&oldest_key);
                }
            } else {
                break;
            }
        }
        let generation = self.next_generation;
        self.next_generation = self.next_generation.wrapping_add(1);
        let mut bucket = TokenBucket::new(self.burst, now);
        let allowed = bucket.take(cost, self.burst, self.refill_per_sec, now);
        self.buckets
            .insert(key.clone(), BucketEntry { bucket, generation });
        self.order.push_back((key, generation));
        self.maybe_compact();
        allowed
    }

    fn remove(&mut self, key: &K) {
        self.buckets.remove(key);
        self.maybe_compact();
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
                next_generation: 1,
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

    #[test]
    fn rate_limiter_generation_tags_prevent_zombie_eviction_and_unbounded_queue() {
        let limiter = KeyedRateLimiter::new(2, 1, 1);
        let t0 = Instant::now();
        assert!(limiter.allow_at("a", 1, t0));
        limiter.remove(&"a");
        assert!(limiter.allow_at("b", 1, t0));
        assert!(limiter.allow_at("a", 1, t0));
        assert!(!limiter.allow_at("a", 1, t0));
        assert!(limiter.allow_at("c", 1, t0));
        assert!(!limiter.allow_at("a", 1, t0));
        assert!(limiter.allow_at("b", 1, t0));

        for _ in 0..200 {
            assert!(limiter.allow_at("churn", 1, t0));
            limiter.remove(&"churn");
        }
        let state = limiter.state.lock().unwrap();
        assert!(state.order.len() <= 64);
        assert!(state.buckets.len() <= 2);
    }
}
